use crate::agent::runtime::DirectorEditPlan;
use crate::models::{
    CaptionCue, ClipItem, MediaAsset, MediaType, MotionTransform, PositionKeyframe,
    ReferenceAnalysis, ScalarKeyframe, TimelineIR, TimelineMarker, Track, TransitionItem,
    TransitionKind, VideoProbe,
};
use crate::pipeline::originality::{OriginalityGuard, OriginalityViolation};
use std::collections::HashMap;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AssembleOptions {
    pub sequence_name: String,
    pub snap_to_beats: bool,
    pub beat_tolerance_sec: f64,
    pub add_motion_keyframes: bool,
    pub add_transitions: bool,
    /// Use the reference video's audio as the soundtrack. On by default, because the edit follows the
    /// reference's music. The reference footage itself is never placed on a video track.
    pub allow_reference_audio: bool,
}

impl Default for AssembleOptions {
    fn default() -> Self {
        Self {
            sequence_name: "CutCraft_Reel_Recreate".to_string(),
            snap_to_beats: true,
            beat_tolerance_sec: 0.10,
            add_motion_keyframes: true,
            add_transitions: true,
            allow_reference_audio: true,
        }
    }
}

/// Asset id used only when the user opted in to the reference audio.
const REFERENCE_AUDIO_ASSET_ID: &str = "asset-ref-audio";

/// Compiles a ReferenceAnalysis (shots + beats + captions) and the user's own source clips
/// into a strict multi-track TimelineIR ready for Premiere Pro XML, OTIO, ExtendScript, and UXP.
///
/// The reference supplies timing only. Its footage never reaches a video track: with no source
/// clips this returns `NoSourceClips` instead of falling back to the reference, a source clip
/// that is the reference is rejected, and the finished timeline passes the originality guard.
pub fn assemble_reel_recreate(
    analysis: &ReferenceAnalysis,
    replacement_clips: &[VideoProbe],
    opts: &AssembleOptions,
) -> Result<TimelineIR, OriginalityViolation> {
    let ref_probe = &analysis.probe;
    let fps = normalize_fps(ref_probe.fps);
    let ntsc = is_ntsc(fps);

    let use_reference_audio = opts.allow_reference_audio && ref_probe.has_audio;
    let guard = OriginalityGuard::new()
        .with_reference_path(&ref_probe.path)
        .allow_reference_audio(use_reference_audio);
    if replacement_clips.is_empty() {
        return Err(OriginalityViolation::NoSourceClips);
    }
    for (i, clip) in replacement_clips.iter().enumerate() {
        guard.check_source_path(&format!("source clip {}", i + 1), Path::new(&clip.path))?;
    }

    let mut assets = Vec::new();
    for (i, clip) in replacement_clips.iter().enumerate() {
        assets.push(probe_to_asset(&format!("asset-user-{}", i + 1), clip));
    }
    if use_reference_audio {
        assets.push(probe_to_asset(REFERENCE_AUDIO_ASSET_ID, ref_probe));
    }

    // Build beat-snapped shot boundaries
    let mut boundaries: Vec<f64> = Vec::new();
    boundaries.push(0.0);
    for shot in analysis.shots.iter().skip(1) {
        let mut t = shot.start_sec;
        if opts.snap_to_beats && !analysis.audio.beats_sec.is_empty() {
            if let Some(nearest) = find_nearest_beat(t, &analysis.audio.beats_sec, opts.beat_tolerance_sec) {
                t = nearest;
            }
        }
        let prev = *boundaries.last().unwrap_or(&0.0);
        if t - prev >= 0.20 && t < ref_probe.duration_sec - 0.15 {
            boundaries.push((t * 1000.0).round() / 1000.0);
        }
    }
    boundaries.push(ref_probe.duration_sec);

    let mut v1_clips = Vec::new();
    let mut v2_clips = Vec::new();
    let mut v1_transitions = Vec::new();
    let mut markers = Vec::new();

    for i in 0..boundaries.len().saturating_sub(1) {
        let start_sec = boundaries[i];
        let end_sec = boundaries[i + 1];
        let dur = (end_sec - start_sec).max(0.08);
        let shot_meta = analysis.shots.get(i);
        let motion_type = shot_meta
            .map(|s| s.motion_type.as_str())
            .unwrap_or("static");
        let framing = shot_meta
            .map(|s| s.framing.as_str())
            .unwrap_or("full_9x16");

        // Every slot is filled from the user's own clips, round robin.
        let pick = i % replacement_clips.len();
        let user_clip = &replacement_clips[pick];
        let max_start = (user_clip.duration_sec - dur).max(0.0);
        let offset = if max_start > 0.5 {
            ((i as f64 * 1.1) % max_start).min(max_start)
        } else {
            0.0
        };
        let src_in = offset;
        let src_out = (src_in + dur).min(user_clip.duration_sec);
        let asset_id = format!("asset-user-{}", pick + 1);
        let clip_name = format!("Slot_{:02}_{}", i + 1, user_clip.filename);

        let motion = if opts.add_motion_keyframes {
            Some(build_motion_for_shot(motion_type, framing, dur))
        } else {
            None
        };

        v1_clips.push(ClipItem {
            id: format!("v1-clip-{}", i + 1),
            name: clip_name,
            asset_id,
            start_sec,
            end_sec,
            source_in_sec: src_in,
            source_out_sec: src_out,
            speed: 1.0,
            motion,
            opacity: Some(100.0),
            volume_db: None,
            label: Some(if i % 2 == 0 { "Mango" } else { "Caribbean" }.to_string()),
            notes: Some(format!("motion={} framing={}", motion_type, framing)),
            linked_clip_id: None,
        });

        // If user provided >= 2 clips and this is a high-energy beat shot, add a picture-in-picture / split accent on V2
        if replacement_clips.len() >= 2 && motion_type == "high_energy" && dur >= 0.45 {
            let alt_idx = (i + 1) % replacement_clips.len();
            let alt = &replacement_clips[alt_idx];
            let pip_dur = (dur * 0.65).min(alt.duration_sec);
            v2_clips.push(ClipItem {
                id: format!("v2-accent-{}", i + 1),
                name: format!("Accent_{:02}_{}", i + 1, alt.filename),
                asset_id: format!("asset-user-{}", alt_idx + 1),
                start_sec,
                end_sec: start_sec + pip_dur,
                source_in_sec: 0.0,
                source_out_sec: pip_dur,
                speed: 1.0,
                motion: Some(MotionTransform {
                    scale: 55.0,
                    center_x: 0.0,
                    center_y: -0.12,
                    rotation: 0.0,
                    scale_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: 48.0,
                        },
                        ScalarKeyframe {
                            time_sec: (pip_dur * 0.25).max(0.08),
                            value: 56.0,
                        },
                    ],
                    position_keyframes: Vec::new(),
                }),
                opacity: Some(100.0),
                volume_db: None,
                label: Some("Violet".to_string()),
                notes: Some("High-energy PiP accent layer".to_string()),
                linked_clip_id: None,
            });
        }

        // Add subtle Cross Dissolve between longer smooth shots
        if opts.add_transitions && i > 0 && dur > 1.2 && motion_type == "static" {
            let half = 0.12;
            v1_transitions.push(TransitionItem {
                kind: TransitionKind::CrossDissolve,
                start_sec: (start_sec - half).max(0.0),
                end_sec: (start_sec + half).min(ref_probe.duration_sec),
                alignment: "center".to_string(),
            });
        }

        markers.push(TimelineMarker {
            name: format!("Shot {:02}", i + 1),
            comment: format!("{} ({:.2}s)", motion_type, dur),
            time_sec: start_sec,
            color: "green".to_string(),
        });
    }

    // Add strong audio beat markers (capped so Premiere stays uncluttered)
    for (idx, &beat_t) in analysis.audio.strong_onsets_sec.iter().take(48).enumerate() {
        markers.push(TimelineMarker {
            name: format!("Beat {}", idx + 1),
            comment: format!("Onset @ {:.2}s (BPM {:.1})", beat_t, analysis.audio.bpm),
            time_sec: beat_t,
            color: "magenta".to_string(),
        });
    }

    // Audio track A1: the reference audio, only when the user chose to keep it
    let mut audio_tracks = Vec::new();
    if use_reference_audio {
        audio_tracks.push(Track {
            index: 1,
            name: "A1 - Music / Reference Audio".to_string(),
            clips: vec![ClipItem {
                id: "a1-music-1".to_string(),
                name: format!("Audio_{}", ref_probe.filename),
                asset_id: REFERENCE_AUDIO_ASSET_ID.to_string(),
                start_sec: 0.0,
                end_sec: ref_probe.duration_sec,
                source_in_sec: 0.0,
                source_out_sec: ref_probe.duration_sec,
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(0.0),
                label: Some("Iris".to_string()),
                notes: Some(format!("Detected tempo: {:.1} BPM", analysis.audio.bpm)),
                linked_clip_id: None,
            }],
            transitions: Vec::new(),
        });
    }

    let mut video_tracks = vec![Track {
        index: 1,
        name: "V1 - Main Beat-Synced Edit".to_string(),
        clips: v1_clips,
        transitions: v1_transitions,
    }];
    if !v2_clips.is_empty() {
        video_tracks.push(Track {
            index: 2,
            name: "V2 - Accents & Overlays".to_string(),
            clips: v2_clips,
            transitions: Vec::new(),
        });
    }

    let mut metadata = HashMap::new();
    metadata.insert("bpm".to_string(), serde_json::json!(analysis.audio.bpm));
    metadata.insert("shot_count".to_string(), serde_json::json!(analysis.shots.len()));
    metadata.insert(
        "replacement_clip_count".to_string(),
        serde_json::json!(replacement_clips.len()),
    );

    let timeline = TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: opts.sequence_name.clone(),
        width: ref_probe.width,
        height: ref_probe.height,
        fps,
        ntsc,
        sample_rate: ref_probe.sample_rate.max(48000),
        duration_sec: ref_probe.duration_sec,
        assets,
        video_tracks,
        audio_tracks,
        captions: analysis.captions.clone(),
        markers,
        metadata,
    };
    guard.check_timeline(&timeline)?;
    Ok(timeline)
}

/// Builds a silence-removed jump-cut timeline (Smart Clean).
pub fn assemble_smart_clean(probe: &VideoProbe, speech_intervals: &[crate::models::TimeInterval]) -> TimelineIR {
    let fps = normalize_fps(probe.fps);
    let ntsc = is_ntsc(fps);
    let asset_id = "asset-clean-0".to_string();
    let asset = probe_to_asset(&asset_id, probe);

    let mut v_clips = Vec::new();
    let mut a_clips = Vec::new();
    let mut markers = Vec::new();
    let mut cursor = 0.0f64;

    for (idx, seg) in speech_intervals.iter().enumerate() {
        let dur = (seg.end_sec - seg.start_sec).max(0.10);
        let t0 = cursor;
        let t1 = cursor + dur;

        let v_id = format!("v1-clean-{}", idx + 1);
        let a_id = format!("a1-clean-{}", idx + 1);

        // Subtle alternating punch-in (100% -> 108%) on jump cuts to hide edits cleanly
        let scale = if idx % 2 == 1 { 107.0 } else { 100.0 };
        v_clips.push(ClipItem {
            id: v_id.clone(),
            name: format!("Clean_{:02}", idx + 1),
            asset_id: asset_id.clone(),
            start_sec: t0,
            end_sec: t1,
            source_in_sec: seg.start_sec,
            source_out_sec: seg.end_sec,
            speed: 1.0,
            motion: Some(MotionTransform {
                scale,
                center_x: 0.0,
                center_y: 0.0,
                rotation: 0.0,
                scale_keyframes: Vec::new(),
                position_keyframes: Vec::new(),
            }),
            opacity: Some(100.0),
            volume_db: None,
            label: Some("Caribbean".to_string()),
            notes: Some(format!("Speech segment {:.2}s-{:.2}s", seg.start_sec, seg.end_sec)),
            linked_clip_id: Some(a_id.clone()),
        });

        if probe.has_audio {
            a_clips.push(ClipItem {
                id: a_id,
                name: format!("CleanAudio_{:02}", idx + 1),
                asset_id: asset_id.clone(),
                start_sec: t0,
                end_sec: t1,
                source_in_sec: seg.start_sec,
                source_out_sec: seg.end_sec,
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(0.0),
                label: Some("Caribbean".to_string()),
                notes: None,
                linked_clip_id: Some(v_id),
            });
        }

        markers.push(TimelineMarker {
            name: format!("Cut {:02}", idx + 1),
            comment: "Silence removed".to_string(),
            time_sec: t0,
            color: "cyan".to_string(),
        });

        cursor = t1;
    }

    let mut metadata = HashMap::new();
    metadata.insert("original_duration_sec".to_string(), serde_json::json!(probe.duration_sec));
    metadata.insert("cleaned_duration_sec".to_string(), serde_json::json!(cursor));
    metadata.insert(
        "time_saved_sec".to_string(),
        serde_json::json!((probe.duration_sec - cursor).max(0.0)),
    );

    TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: "CutCraft_Smart_Clean".to_string(),
        width: probe.width,
        height: probe.height,
        fps,
        ntsc,
        sample_rate: probe.sample_rate.max(48000),
        duration_sec: cursor.max(0.1),
        assets: vec![asset],
        video_tracks: vec![Track {
            index: 1,
            name: "V1 - Smart Clean".to_string(),
            clips: v_clips,
            transitions: Vec::new(),
        }],
        audio_tracks: if a_clips.is_empty() {
            Vec::new()
        } else {
            vec![Track {
                index: 1,
                name: "A1 - Clean Speech".to_string(),
                clips: a_clips,
                transitions: Vec::new(),
            }]
        },
        captions: Vec::new(),
        markers,
        metadata,
    }
}

fn build_motion_for_shot(motion_type: &str, framing: &str, dur: f64) -> MotionTransform {
    let base_scale = if framing == "letterbox_16x9" {
        100.0
    } else {
        100.0
    };

    match motion_type {
        "zoom_in" => MotionTransform {
            scale: base_scale,
            center_x: 0.0,
            center_y: 0.0,
            rotation: 0.0,
            scale_keyframes: vec![
                ScalarKeyframe {
                    time_sec: 0.0,
                    value: base_scale,
                },
                ScalarKeyframe {
                    time_sec: dur,
                    value: base_scale + 10.0,
                },
            ],
            position_keyframes: Vec::new(),
        },
        "high_energy" => MotionTransform {
            scale: base_scale + 4.0,
            center_x: 0.0,
            center_y: 0.0,
            rotation: 0.0,
            scale_keyframes: vec![
                ScalarKeyframe {
                    time_sec: 0.0,
                    value: base_scale + 12.0,
                },
                ScalarKeyframe {
                    time_sec: (dur * 0.25).min(0.18),
                    value: base_scale + 2.0,
                },
            ],
            position_keyframes: Vec::new(),
        },
        _ => MotionTransform {
            scale: base_scale,
            center_x: 0.0,
            center_y: 0.0,
            rotation: 0.0,
            scale_keyframes: Vec::new(),
            position_keyframes: Vec::new(),
        },
    }
}

fn find_nearest_beat(t: f64, beats: &[f64], tolerance: f64) -> Option<f64> {
    beats
        .iter()
        .copied()
        .min_by(|a, b| {
            (a - t)
                .abs()
                .partial_cmp(&(b - t).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .filter(|&b| (b - t).abs() <= tolerance)
}

pub fn probe_to_asset(id: &str, p: &VideoProbe) -> MediaAsset {
    MediaAsset {
        id: id.to_string(),
        name: p.filename.clone(),
        path: p.path.clone(),
        media_type: MediaType::Video,
        duration_sec: p.duration_sec,
        fps: normalize_fps(p.fps),
        width: p.width,
        height: p.height,
        has_audio: p.has_audio,
        sample_rate: p.sample_rate.max(48000),
        audio_channels: p.audio_channels.max(2),
    }
}

pub fn normalize_fps(fps: f64) -> f64 {
    if (fps - 23.976).abs() < 0.05 {
        23.976
    } else if (fps - 29.97).abs() < 0.05 {
        29.97
    } else if (fps - 59.94).abs() < 0.05 {
        59.94
    } else if fps <= 0.0 || fps > 240.0 {
        30.0
    } else {
        fps.round()
    }
}

pub fn is_ntsc(fps: f64) -> bool {
    (fps - 23.976).abs() < 0.05 || (fps - 29.97).abs() < 0.05 || (fps - 59.94).abs() < 0.05
}

/// Applies creative edits from a frontier LLM `DirectorEditPlan` onto a compiled `TimelineIR`
/// while preserving frame-accurate boundaries and Premiere XML validity.
pub fn apply_director_plan(tl: &mut TimelineIR, plan: &DirectorEditPlan) {
    if let Some(name) = &plan.sequence_name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            tl.name = trimmed.to_string();
        }
    }

    if let Some(notes) = &plan.director_notes {
        tl.metadata
            .insert("director_notes".to_string(), serde_json::json!(notes));
    }

    if !plan.shot_breakdowns.is_empty() {
        tl.metadata
            .insert("shot_breakdowns".to_string(), serde_json::to_value(&plan.shot_breakdowns).unwrap_or_default());
    }

    if let Some(v1) = tl.video_tracks.first_mut() {
        for ov in &plan.shot_overrides {
            if let Some(clip) = v1.clips.get_mut(ov.shot_index) {
                if let Some(label) = &ov.clip_label {
                    if !label.trim().is_empty() {
                        clip.name = label.trim().to_string();
                    }
                }
                if let Some(comment) = &ov.comment {
                    clip.notes = Some(comment.clone());
                }

                let dur = (clip.end_sec - clip.start_sec).max(0.1);
                let s0 = ov.start_scale.unwrap_or(100.0).clamp(50.0, 250.0);
                let s1 = ov.end_scale.unwrap_or(108.0).clamp(50.0, 250.0);

                if let Some(preset) = ov.motion_preset.as_deref() {
                    clip.motion = Some(match preset {
                        "zoom_in" => MotionTransform {
                            scale: s0,
                            center_x: 0.0,
                            center_y: 0.0,
                            rotation: 0.0,
                            scale_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: s0 },
                                ScalarKeyframe { time_sec: dur, value: s1.max(s0 + 6.0) },
                            ],
                            position_keyframes: Vec::new(),
                        },
                        "zoom_out" => MotionTransform {
                            scale: s0.max(110.0),
                            center_x: 0.0,
                            center_y: 0.0,
                            rotation: 0.0,
                            scale_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: s0.max(110.0) },
                                ScalarKeyframe { time_sec: dur, value: 100.0 },
                            ],
                            position_keyframes: Vec::new(),
                        },
                        "punch_in" => MotionTransform {
                            scale: 104.0,
                            center_x: 0.0,
                            center_y: 0.0,
                            rotation: 0.0,
                            scale_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: 114.0 },
                                ScalarKeyframe { time_sec: (dur * 0.22).min(0.18), value: 102.0 },
                            ],
                            position_keyframes: Vec::new(),
                        },
                        "pan_left" | "pan_right" => {
                            let dir = if preset == "pan_left" { -0.04 } else { 0.04 };
                            MotionTransform {
                                scale: 108.0,
                                center_x: -dir,
                                center_y: 0.0,
                                rotation: 0.0,
                                scale_keyframes: Vec::new(),
                                position_keyframes: vec![
                                    PositionKeyframe { time_sec: 0.0, x: -dir, y: 0.0 },
                                    PositionKeyframe { time_sec: dur, x: dir, y: 0.0 },
                                ],
                            }
                        }
                        _ => MotionTransform {
                            scale: s0,
                            center_x: 0.0,
                            center_y: 0.0,
                            rotation: 0.0,
                            scale_keyframes: Vec::new(),
                            position_keyframes: Vec::new(),
                        },
                    });
                }

                if let Some(tr) = ov.transition.as_deref() {
                    let kind = match tr {
                        "cross_dissolve" => Some(TransitionKind::CrossDissolve),
                        "dip_to_black" => Some(TransitionKind::DipToBlack),
                        _ => None,
                    };
                    if let Some(k) = kind {
                        let half = 0.14;
                        v1.transitions.push(TransitionItem {
                            kind: k,
                            start_sec: (clip.start_sec - half).max(0.0),
                            end_sec: (clip.start_sec + half).min(tl.duration_sec),
                            alignment: "center".to_string(),
                        });
                    }
                }
            }
        }
    }

    if !plan.refined_captions.is_empty() {
        tl.captions = plan
            .refined_captions
            .iter()
            .enumerate()
            .map(|(i, c)| CaptionCue {
                index: i + 1,
                start_sec: c.start_sec.max(0.0),
                end_sec: c.end_sec.max(c.start_sec + 0.15),
                text: c.text.clone(),
                style: Some("reel_bold_center".to_string()),
            })
            .collect();
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AudioAnalysis, ShotSegment};
    use crate::pipeline::originality::tests::scratch_dir;
    use std::path::PathBuf;

    fn write_file(dir: &Path, name: &str, seed: u8) -> PathBuf {
        let path = dir.join(name);
        let data: Vec<u8> = (0..4096usize).map(|i| ((i * 13 + seed as usize) % 251) as u8).collect();
        std::fs::write(&path, data).unwrap();
        path
    }

    fn probe_for(path: &Path, has_audio: bool) -> VideoProbe {
        VideoProbe {
            path: path.to_string_lossy().to_string(),
            filename: path.file_name().unwrap().to_string_lossy().to_string(),
            width: 1080,
            height: 1920,
            fps: 30.0,
            duration_sec: 12.0,
            has_audio,
            sample_rate: 48000,
            audio_channels: 2,
            codec: "h264".into(),
        }
    }

    fn analysis_for(reference: &Path) -> ReferenceAnalysis {
        let shots = (0..4)
            .map(|i| ShotSegment {
                index: i,
                start_sec: i as f64 * 1.5,
                end_sec: (i + 1) as f64 * 1.5,
                duration_sec: 1.5,
                motion_type: if i % 2 == 0 { "static" } else { "high_energy" }.to_string(),
                avg_motion: 0.2,
                framing: "full_9x16".to_string(),
                keyframe_path: None,
                description: None,
            })
            .collect();
        ReferenceAnalysis {
            probe: probe_for(reference, true),
            shots,
            audio: AudioAnalysis {
                bpm: 120.0,
                beats_sec: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5],
                strong_onsets_sec: vec![1.5, 3.0],
                speech_segments: vec![],
                silence_segments: vec![],
                duration_sec: 12.0,
            },
            captions: vec![],
        }
    }

    #[test]
    fn no_source_clips_never_falls_back_to_the_reference() {
        let dir = scratch_dir("asm-none");
        let reference = write_file(&dir, "ref.mp4", 1);
        let result = assemble_reel_recreate(&analysis_for(&reference), &[], &AssembleOptions::default());
        assert_eq!(result.unwrap_err(), OriginalityViolation::NoSourceClips);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_source_clip_that_is_the_reference_is_rejected() {
        let dir = scratch_dir("asm-self");
        let reference = write_file(&dir, "ref.mp4", 2);
        let copy = dir.join("renamed_copy.mp4");
        std::fs::copy(&reference, &copy).unwrap();
        for bad in [probe_for(&reference, true), probe_for(&copy, true)] {
            let result = assemble_reel_recreate(&analysis_for(&reference), &[bad], &AssembleOptions::default());
            assert!(matches!(result, Err(OriginalityViolation::ReferenceMedia { .. })));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn slots_are_filled_only_from_the_users_clips() {
        let dir = scratch_dir("asm-ok");
        let reference = write_file(&dir, "ref.mp4", 3);
        let mine_a = write_file(&dir, "mine_a.mp4", 4);
        let mine_b = write_file(&dir, "mine_b.mp4", 5);
        let clips = [probe_for(&mine_a, true), probe_for(&mine_b, true)];
        let tl = assemble_reel_recreate(&analysis_for(&reference), &clips, &AssembleOptions::default()).unwrap();

        // The reference may appear as the soundtrack asset and nowhere else.
        assert!(tl.assets.iter().all(|a| a.id.starts_with("asset-user-") || a.id == REFERENCE_AUDIO_ASSET_ID));
        assert!(tl.assets.iter().filter(|a| Path::new(&a.path) == reference).all(|a| a.id == REFERENCE_AUDIO_ASSET_ID));
        let strict = AssembleOptions { allow_reference_audio: false, ..Default::default() };
        let tl_strict = assemble_reel_recreate(&analysis_for(&reference), &clips, &strict).unwrap();
        assert!(tl_strict.audio_tracks.is_empty(), "no reference audio when the user turns it off");
        assert!(tl_strict.assets.iter().all(|a| Path::new(&a.path) != reference));
        assert!(!tl.video_tracks[0].clips.is_empty());
        assert!(
            tl.video_tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .all(|c| c.asset_id.starts_with("asset-user-"))
        );
        assert!(!serde_json::to_string(&tl).unwrap().contains("asset-ref-0"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reference_audio_is_used_by_default_and_stays_off_the_video_tracks() {
        let dir = scratch_dir("asm-audio");
        let reference = write_file(&dir, "ref.mp4", 6);
        let mine = write_file(&dir, "mine.mp4", 7);
        assert!(AssembleOptions::default().allow_reference_audio);
        let opts = AssembleOptions::default();
        let tl = assemble_reel_recreate(&analysis_for(&reference), &[probe_for(&mine, true)], &opts).unwrap();

        assert_eq!(tl.audio_tracks.len(), 1);
        assert_eq!(tl.audio_tracks[0].clips[0].asset_id, REFERENCE_AUDIO_ASSET_ID);
        assert!(
            tl.video_tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .all(|c| c.asset_id != REFERENCE_AUDIO_ASSET_ID)
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
