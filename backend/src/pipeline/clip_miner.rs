use crate::models::{
    AudioAnalysis, ClipItem, MediaAsset, MediaType, MotionTransform, ScalarKeyframe, TimelineIR,
    TimelineMarker, Track, TransitionItem, TransitionKind, VideoProbe,
};
use crate::pipeline::assembler::normalize_fps;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;
use tokio::process::Command;
use uuid::Uuid;

const MINER_FPS: f64 = 4.0;
const MINER_LONG_EDGE: usize = 96;
const MINER_SHORT_EDGE: usize = 54;
const MINER_AUDIO_SR: usize = 8_000;

const MIN_WINDOW_SEC: f64 = 1.2;
const MAX_WINDOW_SEC: f64 = 3.5;
const TARGET_WINDOW_SEC: f64 = 2.4;

const SEQ_WIDTH: u32 = 1080;
const SEQ_HEIGHT: u32 = 1920;
const SEQ_FPS: f64 = 60.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeroCandidate {
    pub asset_index: usize,
    pub filename: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub drama_score: f64,
    pub motion_score: f64,
    pub contrast_score: f64,
    pub avg_luma: f64,
    pub mood: String,
    pub framing: String,
    pub is_peak_action: bool,
    pub has_flash: bool,
    #[serde(default)]
    pub face_h: f32,
    #[serde(default)]
    pub person_area: f32,
    #[serde(default)]
    pub subject_cx: f32,
    #[serde(default)]
    pub char_ids: Vec<u8>,
    #[serde(default)]
    pub slop_prob: f32,
    #[serde(default)]
    pub gate: String,
    /// 64-bit dHash (hex) of the window's middle frame, from `hero_gate.py`.
    #[serde(default)]
    pub dhash: String,
    /// `[source time, dHash hex]` at 25/50/75 % of the window (real sub-shots vs repeats).
    #[serde(default)]
    pub dhash_q: Vec<(f64, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipSheet {
    pub total_source_sec: f64,
    pub source_count: usize,
    pub candidates: Vec<HeroCandidate>,
}

#[derive(Debug, Clone)]
struct FrameMetrics {
    mean_luma: f64,
    contrast: f64,
    center_salience: f64,
    motion_delta: f64,
    cut_score: f64,
    is_flash: bool,
    audio_rms: f64,
}

#[derive(Debug, Clone, Copy)]
struct StyleProfile {
    canonical_name: &'static str,
    sequence_prefix: &'static str,
    drop_ratio: f64,
    buildup_min_sec: f64,
    buildup_max_sec: f64,
    drop_min_sec: f64,
    drop_max_sec: f64,
    outro_sec: f64,
    zoom_creep: f64,
    punch_scale: f64,
    use_speed_ramps: bool,
    use_dissolves_in_buildup: bool,
    dip_before_drop: bool,
    ae_fx_tag: &'static str,
}

/// Pure-Rust, zero-LLM-token hero moment & scene indexer for raw long source clips.
/// Streams downscaled 96x54 (or 54x96 vertical) RGB24 frames at 4 fps + optional 8kHz mono audio RMS
/// via piped ffmpeg, scores every clean 1.2s–3.5s window, enforces timeline diversity, and returns
/// the top `max_candidates` highest-drama moments.
pub async fn mine_hero_clips(probes: &[VideoProbe], max_candidates: usize) -> Result<ClipSheet> {
    let total_source_sec: f64 = probes.iter().map(|p| p.duration_sec.max(0.0)).sum();
    let limit = max_candidates.clamp(1, 256);

    if probes.is_empty() {
        return Ok(ClipSheet {
            total_source_sec: 0.0,
            source_count: 0,
            candidates: Vec::new(),
        });
    }

    let mut all_pool: Vec<HeroCandidate> = Vec::new();

    for (asset_index, probe) in probes.iter().enumerate() {
        let mined = mine_single_probe(asset_index, probe).await?;
        all_pool.extend(mined);
    }

    let selected = select_diverse_top_candidates(all_pool, probes, limit);

    Ok(ClipSheet {
        total_source_sec: round2(total_source_sec),
        source_count: probes.len(),
        candidates: selected,
    })
}

async fn mine_single_probe(asset_index: usize, probe: &VideoProbe) -> Result<Vec<HeroCandidate>> {
    let is_vertical = probe.height > probe.width;
    let (w, h) = if is_vertical {
        (MINER_SHORT_EDGE, MINER_LONG_EDGE)
    } else {
        (MINER_LONG_EDGE, MINER_SHORT_EDGE)
    };
    let scale_arg = format!("fps={},scale={}:{}", MINER_FPS, w, h);

    let video_fut = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &probe.path,
            "-vf",
            &scale_arg,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ])
        .output();

    let audio_fut = async {
        if !probe.has_audio {
            return None;
        }
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-i",
                &probe.path,
                "-vn",
                "-ac",
                "1",
                "-ar",
                &MINER_AUDIO_SR.to_string(),
                "-f",
                "f32le",
                "pipe:1",
            ])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success() && o.stdout.len() >= 16)
            .map(|o| o.stdout)
    };

    let (video_res, audio_raw_opt) = tokio::join!(video_fut, audio_fut);
    let video_output = video_res.with_context(|| {
        format!(
            "Failed to spawn ffmpeg frame miner for {}",
            probe.filename
        )
    })?;

    let default_framing = if is_vertical {
        "full_9x16".to_string()
    } else {
        "full_16x9".to_string()
    };

    let frame_bytes = w * h * 3;
    if !video_output.status.success() || video_output.stdout.len() < frame_bytes * 2 {
        let dur = probe.duration_sec.clamp(0.5, MAX_WINDOW_SEC);
        return Ok(vec![HeroCandidate {
            asset_index,
            filename: probe.filename.clone(),
            start_sec: 0.0,
            end_sec: round2(dur),
            duration_sec: round2(dur),
            drama_score: 0.50,
            motion_score: 0.25,
            contrast_score: 0.35,
            avg_luma: 96.0,
            mood: "neutral".to_string(),
            framing: default_framing,
            is_peak_action: false,
            has_flash: false,
            face_h: 0.0,
            person_area: 0.0,
            subject_cx: 0.5,
            char_ids: Vec::new(),
            slop_prob: 0.0,
            gate: String::new(),
            dhash: String::new(),
            dhash_q: vec![],
        }]);
    }

    let raw_video = video_output.stdout;
    let filename = probe.filename.clone();
    let duration_sec = probe.duration_sec.max(0.5);

    let candidates = tokio::task::spawn_blocking(move || {
        extract_candidates_from_streams(
            asset_index,
            &filename,
            &raw_video,
            audio_raw_opt.as_deref(),
            w,
            h,
            MINER_FPS,
            duration_sec,
            is_vertical,
            &default_framing,
        )
    })
    .await?;

    Ok(candidates)
}

#[allow(clippy::too_many_arguments)]
fn extract_candidates_from_streams(
    asset_index: usize,
    filename: &str,
    raw_rgb: &[u8],
    raw_audio_f32le: Option<&[u8]>,
    w: usize,
    h: usize,
    fps: f64,
    duration_sec: f64,
    is_vertical: bool,
    default_framing: &str,
) -> Vec<HeroCandidate> {
    let frame_bytes = w * h * 3;
    let num_frames = raw_rgb.len() / frame_bytes;
    if num_frames < 2 {
        return Vec::new();
    }

    let audio_rms_per_frame = compute_audio_rms_series(raw_audio_f32le, num_frames, fps);
    let has_audio_energy = audio_rms_per_frame.iter().any(|&v| v > 0.01);

    let mut metrics: Vec<FrameMetrics> = Vec::with_capacity(num_frames);
    let mut prev_hist = compute_rgb_hist(&raw_rgb[0..frame_bytes]);
    let mut prev_luma = 0.0f64;

    for f in 0..num_frames {
        let cur = &raw_rgb[f * frame_bytes..(f + 1) * frame_bytes];
        let (mean_luma, std_luma, center_salience) = compute_frame_visual_features(cur, w, h);
        let contrast = (std_luma / 82.0).clamp(0.0, 1.0);

        let (motion_delta, cut_score, is_flash) = if f == 0 {
            prev_luma = mean_luma;
            (0.0, 0.0, false)
        } else {
            let prev = &raw_rgb[(f - 1) * frame_bytes..f * frame_bytes];
            let hist = compute_rgb_hist(cur);
            let mut hist_diff = 0.0f64;
            for i in 0..hist.len() {
                hist_diff += (hist[i] - prev_hist[i]).abs();
            }
            let mad = compute_frame_mad(cur, prev);
            let cut = hist_diff * 0.60 + mad * 2.10;
            let luma_jump = mean_luma - prev_luma;
            let flash = (luma_jump > 36.0 && mean_luma > 105.0)
                || (luma_jump.abs() > 48.0 && mean_luma.max(prev_luma) > 135.0);

            prev_hist = hist;
            prev_luma = mean_luma;
            ((mad / 0.16).clamp(0.0, 1.0), cut, flash)
        };

        metrics.push(FrameMetrics {
            mean_luma,
            contrast,
            center_salience,
            motion_delta,
            cut_score,
            is_flash,
            audio_rms: audio_rms_per_frame[f],
        });
    }

    // Detect internal hard editorial cuts so candidate windows avoid mid-cut glitches.
    let mut cut_frames = vec![0usize];
    let local_win = 6usize;
    let min_shot_gap = (0.5 * fps).round().max(2.0) as usize;

    for f in 2..num_frames.saturating_sub(2) {
        let lo = f.saturating_sub(local_win);
        let hi = (f + local_win + 1).min(num_frames);
        let local_avg = metrics[lo..hi].iter().map(|m| m.cut_score).sum::<f64>()
            / ((hi - lo).max(1) as f64);
        let is_peak = metrics[f].cut_score > metrics[f - 1].cut_score
            && metrics[f].cut_score >= metrics[f + 1].cut_score;
        let last_cut = *cut_frames.last().unwrap_or(&0);

        if is_peak
            && metrics[f].cut_score > 0.42
            && metrics[f].cut_score > local_avg * 1.85
            && (f - last_cut) >= min_shot_gap
        {
            cut_frames.push(f);
        }
    }
    cut_frames.push(num_frames);

    let min_frames = (MIN_WINDOW_SEC * fps).round().max(3.0) as usize;
    let max_frames = (MAX_WINDOW_SEC * fps).round().max(min_frames as f64 + 1.0) as usize;
    let target_frames = (TARGET_WINDOW_SEC * fps).round() as usize;
    // Skip opening studio logos (HBO/Max/Netflix/Marvel/Apple TV+) on full episodes (>= 2 min)
    let intro_floor_f = if duration_sec >= 120.0 {
        (18.0 * fps).round() as usize
    } else {
        0usize
    };

    let mut candidates: Vec<HeroCandidate> = Vec::new();

    for seg in cut_frames.windows(2) {
        let raw_start = seg[0].max(intro_floor_f);
        let raw_end = seg[1];
        if raw_end <= raw_start {
            continue;
        }

        // Inset by 1 frame on cut edges if the shot has room, avoiding splice/fade glitches.
        let seg_len = raw_end - raw_start;
        let (clean_start, clean_end) = if seg_len >= min_frames + 2 {
            let s = if raw_start > 0 { raw_start + 1 } else { raw_start };
            let e = if raw_end < num_frames { raw_end - 1 } else { raw_end };
            (s, e)
        } else {
            (raw_start, raw_end)
        };

        let clean_len = clean_end.saturating_sub(clean_start);
        if clean_len < min_frames {
            continue;
        }

        if clean_len <= max_frames {
            if let Some(cand) = score_window(
                asset_index,
                filename,
                raw_rgb,
                &metrics,
                clean_start,
                clean_end,
                w,
                h,
                fps,
                duration_sec,
                is_vertical,
                default_framing,
                has_audio_energy,
            ) {
                candidates.push(cand);
            }
        } else {
            // Long continuous shot: evaluate sliding windows and greedily pick non-overlapping peaks.
            let win_len = target_frames.clamp(min_frames, max_frames);
            let mut scored_starts: Vec<(usize, f64)> = Vec::new();
            for s in clean_start..=(clean_end - win_len) {
                let sc = quick_window_drama(&metrics[s..s + win_len], has_audio_energy);
                scored_starts.push((s, sc));
            }
            scored_starts.sort_by(|a, b| {
                b.1.partial_cmp(&a.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.cmp(&b.0))
            });

            let mut taken_ranges: Vec<(usize, usize)> = Vec::new();
            for (s, _) in scored_starts {
                let e = (s + win_len).min(clean_end);
                let overlaps = taken_ranges
                    .iter()
                    .any(|&(ts, te)| s < te && e > ts);
                if overlaps {
                    continue;
                }
                if let Some(cand) = score_window(
                    asset_index,
                    filename,
                    raw_rgb,
                    &metrics,
                    s,
                    e,
                    w,
                    h,
                    fps,
                    duration_sec,
                    is_vertical,
                    default_framing,
                    has_audio_energy,
                ) {
                    taken_ranges.push((s, e));
                    candidates.push(cand);
                }
            }
        }
    }

    // Fallback if source consists solely of sub-1.2s hyper-cuts
    if candidates.is_empty() && num_frames >= 2 {
        let win_end = num_frames.min(target_frames.max(2));
        if let Some(cand) = score_window(
            asset_index,
            filename,
            raw_rgb,
            &metrics,
            0,
            win_end,
            w,
            h,
            fps,
            duration_sec,
            is_vertical,
            default_framing,
            has_audio_energy,
        ) {
            candidates.push(cand);
        }
    }

    candidates
}

#[allow(clippy::too_many_arguments)]
fn score_window(
    asset_index: usize,
    filename: &str,
    raw_rgb: &[u8],
    metrics: &[FrameMetrics],
    start_f: usize,
    end_f: usize,
    w: usize,
    h: usize,
    fps: f64,
    duration_sec: f64,
    is_vertical: bool,
    default_framing: &str,
    has_audio_energy: bool,
) -> Option<HeroCandidate> {
    if end_f <= start_f || end_f > metrics.len() {
        return None;
    }

    let slice = &metrics[start_f..end_f];
    let n = slice.len() as f64;

    let avg_luma = slice.iter().map(|m| m.mean_luma).sum::<f64>() / n;
    let contrast_score = slice.iter().map(|m| m.contrast).sum::<f64>() / n;
    let center_salience = slice.iter().map(|m| m.center_salience).sum::<f64>() / n;

    // Ignore the first frame's delta if start_f is right on a cut boundary
    let motion_slice = if slice.len() > 1 { &slice[1..] } else { slice };
    let avg_motion = motion_slice.iter().map(|m| m.motion_delta).sum::<f64>()
        / (motion_slice.len().max(1) as f64);
    let peak_motion = motion_slice
        .iter()
        .map(|m| m.motion_delta)
        .fold(0.0f64, f64::max);
    let motion_score = (avg_motion * 0.65 + peak_motion * 0.35).clamp(0.0, 1.0);

    let has_flash = slice.iter().skip(1).any(|m| m.is_flash);
    let audio_peak = slice
        .iter()
        .map(|m| m.audio_rms)
        .fold(0.0f64, f64::max);
    let audio_mean = slice.iter().map(|m| m.audio_rms).sum::<f64>() / n;
    let audio_score = (audio_mean * 0.5 + audio_peak * 0.5).clamp(0.0, 1.0);

    // Reject solid black / solid white dead frames or fade-to-black windows
    let dead_count = slice
        .iter()
        .filter(|m| (m.mean_luma < 10.0 && m.contrast < 0.14) || (m.mean_luma > 246.0 && m.contrast < 0.10))
        .count();
    let is_dead_frame =
        (avg_luma < 12.0 && contrast_score < 0.15)
            || (avg_luma > 245.0 && contrast_score < 0.10)
            || dead_count * 3 > slice.len().max(1);
    if is_dead_frame {
        return None;
    }

    let mut drama = if has_audio_energy {
        contrast_score * 0.24
            + center_salience * 0.24
            + motion_score * 0.24
            + audio_score * 0.18
    } else {
        contrast_score * 0.30 + center_salience * 0.30 + motion_score * 0.30
    };

    if has_flash {
        drama += 0.09;
    }

    let mid_f = ((start_f + end_f) / 2).min(metrics.len() - 1);
    let frame_bytes = w * h * 3;
    let mid_frame = &raw_rgb[mid_f * frame_bytes..(mid_f + 1) * frame_bytes];
    // Boost human portrait / face close-ups in upper-center zone (YCbCr skin-tone cluster)
    let skin_ratio = estimate_upper_center_skin_ratio(mid_frame, w, h);
    if (0.04..=0.58).contains(&skin_ratio) {
        drama += (skin_ratio * 0.42).min(0.16);
    } else if skin_ratio < 0.008 && contrast_score > 0.45 && motion_score < 0.12 {
        // Likely static graphic title card / studio logo / credit card
        drama -= 0.18;
    }
    drama = drama.clamp(0.0, 1.0);

    let mood = classify_mood(avg_luma, contrast_score, motion_score, has_flash);
    let framing = detect_candidate_framing(mid_frame, w, h, is_vertical, default_framing);

    let start_sec = round2((start_f as f64 / fps).clamp(0.0, duration_sec));
    let end_sec = round2((end_f as f64 / fps).clamp(start_sec + 0.1, duration_sec));
    let dur = round2((end_sec - start_sec).max(0.1));

    let is_peak_action =
        motion_score >= 0.42 || has_flash || (drama >= 0.70 && motion_score >= 0.28);

    Some(HeroCandidate {
        asset_index,
        filename: filename.to_string(),
        start_sec,
        end_sec,
        duration_sec: dur,
        drama_score: round2(drama),
        motion_score: round2(motion_score),
        contrast_score: round2(contrast_score),
        avg_luma: round1(avg_luma),
        mood: mood.to_string(),
        framing,
        is_peak_action,
        has_flash,
        face_h: 0.0,
        person_area: 0.0,
        subject_cx: 0.5,
        char_ids: Vec::new(),
        slop_prob: 0.0,
        gate: String::new(),
        dhash: String::new(),
        dhash_q: vec![],
    })
}

/// Purges mined hero candidates that fall inside studio bumper intros or opening credit sequences,
/// keeping at least 6 candidates as a safety net if an entire source clip is silent.
pub fn filter_excluded_windows(sheet: &mut ClipSheet, excluded: &[(f64, f64)]) {
    if excluded.is_empty() || sheet.candidates.len() <= 6 {
        return;
    }
    let filtered: Vec<HeroCandidate> = sheet
        .candidates
        .iter()
        .filter(|c| {
            !excluded
                .iter()
                .any(|&(es, ee)| c.end_sec > es && c.start_sec < ee)
        })
        .cloned()
        .collect();
    if filtered.len() >= 6 {
        sheet.candidates = filtered;
    }
}

fn estimate_upper_center_skin_ratio(rgb: &[u8], w: usize, h: usize) -> f64 {
    if w < 4 || h < 4 || rgb.len() < w * h * 3 {
        return 0.0;
    }
    let x0 = w / 5;
    let x1 = (w * 4) / 5;
    let y0 = h / 8;
    let y1 = (h * 7) / 10;
    let mut total = 0u32;
    let mut skin = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y * w + x) * 3;
            let r = rgb[idx] as f64;
            let g = rgb[idx + 1] as f64;
            let b = rgb[idx + 2] as f64;
            let y_l = 0.299 * r + 0.587 * g + 0.114 * b;
            let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
            let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
            if y_l > 35.0 && y_l < 235.0 && (77.0..=127.0).contains(&cb) && (133.0..=175.0).contains(&cr) {
                skin += 1;
            }
            total += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        skin as f64 / total as f64
    }
}

fn quick_window_drama(slice: &[FrameMetrics], has_audio_energy: bool) -> f64 {
    if slice.is_empty() {
        return 0.0;
    }
    let n = slice.len() as f64;
    let avg_luma = slice.iter().map(|m| m.mean_luma).sum::<f64>() / n;
    let contrast = slice.iter().map(|m| m.contrast).sum::<f64>() / n;
    if (avg_luma < 7.0 && contrast < 0.08) || (avg_luma > 247.0 && contrast < 0.08) {
        return 0.0;
    }
    let salience = slice.iter().map(|m| m.center_salience).sum::<f64>() / n;
    let motion = slice.iter().map(|m| m.motion_delta).sum::<f64>() / n;
    let flash_bonus = if slice.iter().skip(1).any(|m| m.is_flash) {
        0.09
    } else {
        0.0
    };
    let audio = if has_audio_energy {
        slice.iter().map(|m| m.audio_rms).sum::<f64>() / n
    } else {
        0.0
    };

    if has_audio_energy {
        contrast * 0.25 + salience * 0.25 + motion * 0.25 + audio * 0.16 + flash_bonus
    } else {
        contrast * 0.30 + salience * 0.30 + motion * 0.30 + flash_bonus
    }
}

fn classify_mood(avg_luma: f64, contrast: f64, motion: f64, has_flash: bool) -> &'static str {
    if avg_luma < 42.0 && contrast >= 0.25 {
        "horror_shadow"
    } else if avg_luma < 88.0 && contrast >= 0.34 {
        "dark_cinematic"
    } else if contrast >= 0.46 && avg_luma < 148.0 {
        "moody_contrast"
    } else if avg_luma >= 118.0 && (motion >= 0.32 || has_flash) {
        "bright_action"
    } else {
        "neutral"
    }
}

fn select_diverse_top_candidates(
    mut pool: Vec<HeroCandidate>,
    probes: &[VideoProbe],
    limit: usize,
) -> Vec<HeroCandidate> {
    if pool.is_empty() {
        return Vec::new();
    }

    pool.sort_by(|a, b| {
        b.drama_score
            .partial_cmp(&a.drama_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.asset_index.cmp(&b.asset_index))
            .then_with(|| {
                a.start_sec
                    .partial_cmp(&b.start_sec)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let source_count = probes.len().max(1);
    let per_source_target = ((limit as f64) / (source_count as f64)).ceil().max(2.0);
    let mut selected: Vec<HeroCandidate> = Vec::with_capacity(limit);
    let mut picked_flags = vec![false; pool.len()];

    // Pass 1: Enforce generous timeline spacing per source so a 10-minute clip is sampled across its full arc.
    for (idx, cand) in pool.iter().enumerate() {
        if selected.len() >= limit {
            break;
        }
        let src_dur = probes
            .get(cand.asset_index)
            .map(|p| p.duration_sec)
            .unwrap_or(30.0);
        let min_gap = (src_dur / (per_source_target * 1.35)).clamp(3.0, 24.0);

        let too_close = selected.iter().any(|s| {
            s.asset_index == cand.asset_index && (s.start_sec - cand.start_sec).abs() < min_gap
        });
        if !too_close {
            selected.push(cand.clone());
            picked_flags[idx] = true;
        }
    }

    // Pass 2: Relax spacing to 1.6s if we still have open slots (e.g., shorter source clips).
    if selected.len() < limit {
        for (idx, cand) in pool.iter().enumerate() {
            if selected.len() >= limit {
                break;
            }
            if picked_flags[idx] {
                continue;
            }
            let overlaps = selected.iter().any(|s| {
                s.asset_index == cand.asset_index
                    && (s.start_sec - cand.start_sec).abs() < 1.6
            });
            if !overlaps {
                selected.push(cand.clone());
                picked_flags[idx] = true;
            }
        }
    }

    // Final rank: highest drama_score first
    selected.sort_by(|a, b| {
        b.drama_score
            .partial_cmp(&a.drama_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.asset_index.cmp(&b.asset_index))
            .then_with(|| {
                a.start_sec
                    .partial_cmp(&b.start_sec)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    selected
}

/// Formats a `ClipSheet` into an ultra-compact pipe-delimited table (~250–350 tokens total)
/// so small/local LLMs or frontier directors can select exact cut indices, speed-ramps, and
/// filter transitions without spending tokens scanning raw footage.
pub fn compact_shot_sheet_prompt(sheet: &ClipSheet) -> String {
    let mut out = String::with_capacity(sheet.candidates.len() * 56 + 128);
    let _ = writeln!(
        out,
        "CLIP_SHEET srcs={} total={:.1}s n={}",
        sheet.source_count,
        sheet.total_source_sec,
        sheet.candidates.len()
    );
    out.push_str("#idx|file|in-out|drama|motion|mood|action\n");

    for (idx, c) in sheet.candidates.iter().enumerate() {
        let short_file = abbreviate_filename(&c.filename, 16);
        let action = match (c.is_peak_action, c.has_flash) {
            (true, true) => "PEAK+FLASH",
            (true, false) => "PEAK",
            (false, true) => "FLASH",
            (false, false) => "-",
        };
        let _ = writeln!(
            out,
            "{}|{}|{:.1}-{:.1}|{:.2}|{:.2}|{}|{}",
            idx,
            short_file,
            c.start_sec,
            c.end_sec,
            c.drama_score,
            c.motion_score,
            c.mood,
            action
        );
    }

    out
}

/// Builds a true vertical 9:16 (1080x1920 @ 60fps) human-paced Premiere/AE `TimelineIR`
/// directly from mined hero candidates:
/// - Auto cover-scales 16:9 / 2.39:1 footage to fill 9:16 cleanly (178% on 1080p 16:9)
/// - 3-act viral pacing: tension buildup (1.4s–2.2s creeping zoom) -> Beat Drop ->
///   rapid 0.45s–0.9s punch-in / velocity `speed_ramp` hits -> clean hero outro
/// - Beat/drop markers, Cross Dissolve / Dip to Black / WhipFlash transitions, and A1 audio.
pub fn assemble_human_edit_from_sheet(
    sheet: &ClipSheet,
    probes: &[VideoProbe],
    audio_probe: Option<&VideoProbe>,
    audio_analysis: Option<&AudioAnalysis>,
    style_preset: &str,
    selected_indices: Option<&[usize]>,
    target_duration_sec: f64,
) -> TimelineIR {
    let profile = resolve_style_profile(style_preset);

    let default_dur = audio_probe
        .map(|a| a.duration_sec.clamp(12.0, 32.0))
        .or_else(|| audio_analysis.map(|a| a.duration_sec.clamp(12.0, 32.0)))
        .unwrap_or(18.0);
    let total_dur = if target_duration_sec > 1.0 {
        target_duration_sec.clamp(6.0, 90.0)
    } else {
        default_dur
    };

    // Register media assets
    let mut assets: Vec<MediaAsset> = Vec::new();
    for (idx, p) in probes.iter().enumerate() {
        assets.push(MediaAsset {
            id: format!("asset-src-{}", idx),
            name: p.filename.clone(),
            path: p.path.clone(),
            media_type: MediaType::Video,
            duration_sec: p.duration_sec.max(0.1),
            fps: normalize_fps(p.fps),
            width: p.width.max(16),
            height: p.height.max(16),
            has_audio: p.has_audio,
            sample_rate: p.sample_rate.max(48_000),
            audio_channels: p.audio_channels.max(2),
        });
    }

    let audio_asset_id = audio_probe.map(|ap| {
        let id = "asset-audio-main".to_string();
        let mtype = if ap.width == 0 || ap.height == 0 {
            MediaType::Audio
        } else {
            MediaType::Video
        };
        assets.push(MediaAsset {
            id: id.clone(),
            name: ap.filename.clone(),
            path: ap.path.clone(),
            media_type: mtype,
            duration_sec: ap.duration_sec.max(0.1),
            fps: if ap.fps > 0.0 {
                normalize_fps(ap.fps)
            } else {
                SEQ_FPS
            },
            width: ap.width,
            height: ap.height,
            has_audio: true,
            sample_rate: ap.sample_rate.max(48_000),
            audio_channels: ap.audio_channels.max(2),
        });
        id
    });

    // Build curated pool of hero candidates
    let mut pool = build_candidate_pool(sheet, probes, selected_indices);
    if pool.is_empty() {
        // Guaranteed safe fallback if both sheet and probes are empty
        return TimelineIR {
            id: Uuid::new_v4().to_string(),
            name: format!("{}_9x16", profile.sequence_prefix),
            width: SEQ_WIDTH,
            height: SEQ_HEIGHT,
            fps: SEQ_FPS,
            ntsc: false,
            sample_rate: 48_000,
            duration_sec: total_dur,
            assets,
            video_tracks: vec![Track {
                index: 1,
                name: "V1 - Hero Edit".to_string(),
                clips: Vec::new(),
                transitions: Vec::new(),
            }],
            audio_tracks: Vec::new(),
            captions: Vec::new(),
            markers: Vec::new(),
            metadata: HashMap::new(),
        };
    }

    // Separate pool into atmospheric buildup shots, peak action drop shots, and hero outro
    let preserve_order = selected_indices.map(|s| !s.is_empty()).unwrap_or(false);
    if !preserve_order {
        prioritize_pool_for_style(&mut pool, profile.canonical_name);
    }

    // Determine beat drop and outro anchor points
    let drop_sec = detect_beat_drop_sec(total_dur, profile.drop_ratio, audio_analysis);
    let outro_start = (total_dur - profile.outro_sec).max(drop_sec + 2.0).min(total_dur - 1.0);

    // Build 3-act cut schedule (start_sec, end_sec, act_phase)
    let slots = build_three_act_slots(total_dur, drop_sec, outro_start, &profile, audio_analysis);

    // Assign candidates to acts intelligently
    let (buildup_pool, drop_pool, outro_candidate) = partition_candidates_by_act(&pool, preserve_order);

    let mut v1_clips: Vec<ClipItem> = Vec::with_capacity(slots.len());
    let mut v1_transitions: Vec<TransitionItem> = Vec::new();
    let mut markers: Vec<TimelineMarker> = Vec::new();
    let mut buildup_cursor = 0usize;
    let mut drop_cursor = 0usize;
    let mut speed_ramp_count = 0usize;

    markers.push(TimelineMarker {
        name: "Buildup Start".to_string(),
        comment: format!("Preset: {} | Tension buildup", profile.canonical_name),
        time_sec: 0.0,
        color: "cyan".to_string(),
    });
    markers.push(TimelineMarker {
        name: "BEAT DROP".to_string(),
        comment: "Main beat drop -> velocity / rapid punch-in hits".to_string(),
        time_sec: round3(drop_sec),
        color: "red".to_string(),
    });
    markers.push(TimelineMarker {
        name: "Hero Outro".to_string(),
        comment: "Clean hero hold & outro".to_string(),
        time_sec: round3(outro_start),
        color: "yellow".to_string(),
    });

    for (slot_idx, &(t0, t1, phase)) in slots.iter().enumerate() {
        let dur = (t1 - t0).max(0.20);

        let cand: &HeroCandidate = if preserve_order {
            &pool[slot_idx % pool.len()]
        } else {
            match phase {
                ActPhase::Buildup => {
                    let c = &buildup_pool[buildup_cursor % buildup_pool.len()];
                    buildup_cursor += 1;
                    c
                }
                ActPhase::Drop => {
                    let c = &drop_pool[drop_cursor % drop_pool.len()];
                    drop_cursor += 1;
                    c
                }
                ActPhase::Outro => outro_candidate,
            }
        };

        let asset_idx = cand.asset_index.min(probes.len().saturating_sub(1));
        let probe = &probes[asset_idx];
        let cover_scale = compute_vertical_cover_scale(probe, &cand.framing);

        let is_speed_ramp = profile.use_speed_ramps
            && phase == ActPhase::Drop
            && (cand.is_peak_action || cand.has_flash || slot_idx % 2 == 0);

        let (speed, motion, label, phase_tag) = match phase {
            ActPhase::Buildup => {
                // Slow tension creep zoom-in
                let m = MotionTransform {
                    scale: cover_scale,
                    center_x: 0.0,
                    center_y: 0.0,
                    rotation: 0.0,
                    scale_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: round2(cover_scale),
                        },
                        ScalarKeyframe {
                            time_sec: round3(dur),
                            value: round2(cover_scale * (1.0 + profile.zoom_creep)),
                        },
                    ],
                    position_keyframes: Vec::new(),
                };
                (1.0, m, "Caribbean", "buildup")
            }
            ActPhase::Drop => {
                // High-energy beat-drop punch-in + optional speed ramp hit
                let punch = round2(cover_scale * (1.0 + profile.punch_scale));
                let settle = round2(cover_scale * 1.02);
                let hit_speed = if is_speed_ramp {
                    speed_ramp_count += 1;
                    if cand.has_flash { 1.15 } else { 0.85 }
                } else {
                    1.0
                };
                let m = MotionTransform {
                    scale: settle,
                    center_x: 0.0,
                    center_y: 0.0,
                    rotation: 0.0,
                    scale_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: punch,
                        },
                        ScalarKeyframe {
                            time_sec: round3((dur * 0.28).clamp(0.08, 0.20)),
                            value: settle,
                        },
                        ScalarKeyframe {
                            time_sec: round3(dur),
                            value: round2(cover_scale * 1.05),
                        },
                    ],
                    position_keyframes: Vec::new(),
                };
                let lbl = if is_speed_ramp { "Magenta" } else { "Mango" };
                (hit_speed, m, lbl, "drop")
            }
            ActPhase::Outro => {
                // Clean lingering hero settle
                let m = MotionTransform {
                    scale: round2(cover_scale * 1.08),
                    center_x: 0.0,
                    center_y: 0.0,
                    rotation: 0.0,
                    scale_keyframes: vec![
                        ScalarKeyframe {
                            time_sec: 0.0,
                            value: round2(cover_scale * 1.08),
                        },
                        ScalarKeyframe {
                            time_sec: round3(dur),
                            value: round2(cover_scale),
                        },
                    ],
                    position_keyframes: Vec::new(),
                };
                (1.0, m, "Violet", "outro")
            }
        };

        // Compute clean source in/out centered on the hero candidate window and clamped to source duration
        let needed_src = (dur * speed).max(0.15);
        let cand_mid = (cand.start_sec + cand.end_sec) * 0.5;
        let max_in = (probe.duration_sec - needed_src).max(0.0);
        let src_in = (cand_mid - needed_src * 0.5).clamp(0.0, max_in);
        let src_out = (src_in + needed_src).min(probe.duration_sec.max(src_in + 0.1));

        let ramp_note = if is_speed_ramp {
            format!("speed_ramp=bezier_velocity ae_fx={}", profile.ae_fx_tag)
        } else {
            format!("ae_fx={}", profile.ae_fx_tag)
        };
        let notes = format!(
            "{} phase={} drama={:.2} motion={:.2} mood={} framing={}",
            ramp_note, phase_tag, cand.drama_score, cand.motion_score, cand.mood, cand.framing
        );

        let clip_name = if is_speed_ramp {
            format!("Hit_{:02}_SpeedRamp_{}", slot_idx + 1, abbreviate_filename(&cand.filename, 14))
        } else {
            format!("Shot_{:02}_{}_{}", slot_idx + 1, phase_tag, abbreviate_filename(&cand.filename, 14))
        };

        v1_clips.push(ClipItem {
            id: format!("v1-hero-{}", slot_idx + 1),
            name: clip_name,
            asset_id: format!("asset-src-{}", asset_idx),
            start_sec: round3(t0),
            end_sec: round3(t1),
            source_in_sec: round3(src_in),
            source_out_sec: round3(src_out),
            speed,
            motion: Some(motion),
            opacity: Some(100.0),
            volume_db: None,
            label: Some(label.to_string()),
            notes: Some(notes),
            linked_clip_id: None,
        });

        // Transitions: Cross Dissolve for smooth buildup/POV, Dip to Black right into Beat Drop & Outro
        if slot_idx > 0 {
            let prev_phase = slots[slot_idx - 1].2;
            if prev_phase == ActPhase::Buildup && phase == ActPhase::Drop && profile.dip_before_drop {
                let half = 0.10;
                v1_transitions.push(TransitionItem {
                    kind: TransitionKind::DipToBlack,
                    start_sec: round3((t0 - half).max(0.0)),
                    end_sec: round3((t0 + half).min(total_dur)),
                    alignment: "center".to_string(),
                });
            } else if phase == ActPhase::Buildup && profile.use_dissolves_in_buildup {
                let half = if profile.canonical_name == "ai-pov-story" {
                    0.22
                } else {
                    0.14
                };
                v1_transitions.push(TransitionItem {
                    kind: TransitionKind::CrossDissolve,
                    start_sec: round3((t0 - half).max(0.0)),
                    end_sec: round3((t0 + half).min(total_dur)),
                    alignment: "center".to_string(),
                });
            } else if phase == ActPhase::Drop && cand.has_flash {
                let half = 0.06;
                v1_transitions.push(TransitionItem {
                    kind: TransitionKind::WhipFlash,
                    start_sec: round3((t0 - half).max(0.0)),
                    end_sec: round3((t0 + half).min(total_dur)),
                    alignment: "center".to_string(),
                });
            } else if phase == ActPhase::Outro {
                let half = 0.16;
                v1_transitions.push(TransitionItem {
                    kind: if profile.canonical_name == "horror-edit" {
                        TransitionKind::DipToBlack
                    } else {
                        TransitionKind::CrossDissolve
                    },
                    start_sec: round3((t0 - half).max(0.0)),
                    end_sec: round3((t0 + half).min(total_dur)),
                    alignment: "center".to_string(),
                });
            }
        }

        markers.push(TimelineMarker {
            name: if is_speed_ramp {
                format!("Hit {:02} [SPEED RAMP]", slot_idx + 1)
            } else {
                format!("Shot {:02}", slot_idx + 1)
            },
            comment: format!(
                "{} | drama {:.2} | {} ({:.2}s)",
                phase_tag, cand.drama_score, cand.mood, dur
            ),
            time_sec: round3(t0),
            color: if is_speed_ramp { "magenta" } else { "green" }.to_string(),
        });
    }

    // Add strong audio beat markers within edit duration
    if let Some(audio) = audio_analysis {
        for (i, &bt) in audio
            .strong_onsets_sec
            .iter()
            .filter(|&&t| t <= total_dur)
            .take(48)
            .enumerate()
        {
            markers.push(TimelineMarker {
                name: format!("Beat {}", i + 1),
                comment: format!("Onset @ {:.2}s (BPM {:.1})", bt, audio.bpm),
                time_sec: round3(bt),
                color: "magenta".to_string(),
            });
        }
    }

    // Audio track A1: dedicated music/trending audio if provided, else matched source audio
    let mut audio_tracks: Vec<Track> = Vec::new();
    if let (Some(ap), Some(a_asset_id)) = (audio_probe, audio_asset_id) {
        let a_dur = total_dur.min(ap.duration_sec.max(0.1));
        audio_tracks.push(Track {
            index: 1,
            name: "A1 - Music / Trending Audio".to_string(),
            clips: vec![ClipItem {
                id: "a1-music-main".to_string(),
                name: format!("Audio_{}", ap.filename),
                asset_id: a_asset_id,
                start_sec: 0.0,
                end_sec: round3(a_dur),
                source_in_sec: 0.0,
                source_out_sec: round3(a_dur),
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(0.0),
                label: Some("Iris".to_string()),
                notes: Some(format!(
                    "Master music track | BPM {:.1}",
                    audio_analysis.map(|a| a.bpm).unwrap_or(120.0)
                )),
                linked_clip_id: None,
            }],
            transitions: Vec::new(),
        });
    } else if probes.iter().any(|p| p.has_audio) {
        let mut a_clips = Vec::new();
        for (idx, vc) in v1_clips.iter().enumerate() {
            let asset_idx = vc
                .asset_id
                .strip_prefix("asset-src-")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            if probes.get(asset_idx).map(|p| p.has_audio).unwrap_or(false) {
                a_clips.push(ClipItem {
                    id: format!("a1-src-{}", idx + 1),
                    name: format!("SrcAudio_{:02}", idx + 1),
                    asset_id: vc.asset_id.clone(),
                    start_sec: vc.start_sec,
                    end_sec: vc.end_sec,
                    source_in_sec: vc.source_in_sec,
                    source_out_sec: vc.source_out_sec,
                    speed: vc.speed,
                    motion: None,
                    opacity: None,
                    volume_db: Some(-3.0),
                    label: Some("Iris".to_string()),
                    notes: Some("Matched source audio".to_string()),
                    linked_clip_id: Some(vc.id.clone()),
                });
            }
        }
        if !a_clips.is_empty() {
            audio_tracks.push(Track {
                index: 1,
                name: "A1 - Source Dialogue & Ambience".to_string(),
                clips: a_clips,
                transitions: Vec::new(),
            });
        }
    }

    let mut metadata = HashMap::new();
    metadata.insert("style_preset".to_string(), serde_json::json!(profile.canonical_name));
    metadata.insert("drop_sec".to_string(), serde_json::json!(round3(drop_sec)));
    metadata.insert("outro_start_sec".to_string(), serde_json::json!(round3(outro_start)));
    metadata.insert("hero_candidates_total".to_string(), serde_json::json!(sheet.candidates.len()));
    metadata.insert("selected_clips".to_string(), serde_json::json!(v1_clips.len()));
    metadata.insert("ae_speed_ramp_clips".to_string(), serde_json::json!(speed_ramp_count));
    metadata.insert("cover_scale_enabled".to_string(), serde_json::json!(true));
    if let Some(audio) = audio_analysis {
        metadata.insert("bpm".to_string(), serde_json::json!(audio.bpm));
    }

    let sample_rate = audio_probe
        .map(|a| a.sample_rate.max(48_000))
        .unwrap_or(48_000);

    TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: format!("{}_9x16_60fps", profile.sequence_prefix),
        width: SEQ_WIDTH,
        height: SEQ_HEIGHT,
        fps: SEQ_FPS,
        ntsc: false,
        sample_rate,
        duration_sec: round3(total_dur),
        assets,
        video_tracks: vec![Track {
            index: 1,
            name: "V1 - Hero Vertical Edit (9:16)".to_string(),
            clips: v1_clips,
            transitions: v1_transitions,
        }],
        audio_tracks,
        captions: Vec::new(),
        markers,
        metadata,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActPhase {
    Buildup,
    Drop,
    Outro,
}

fn resolve_style_profile(style_preset: &str) -> StyleProfile {
    let key = style_preset.trim().to_lowercase();
    if key.contains("horror") {
        StyleProfile {
            canonical_name: "horror-edit",
            sequence_prefix: "CutCraft_Horror_Edit",
            drop_ratio: 0.44,
            buildup_min_sec: 1.6,
            buildup_max_sec: 2.3,
            drop_min_sec: 0.45,
            drop_max_sec: 0.85,
            outro_sec: 2.0,
            zoom_creep: 0.08,
            punch_scale: 0.16,
            use_speed_ramps: true,
            use_dissolves_in_buildup: false,
            dip_before_drop: true,
            ae_fx_tag: "shake,grain,flash,vignette",
        }
    } else if key.contains("psych") || key.contains("stoic") || key.contains("lore") {
        StyleProfile {
            canonical_name: "dark-psychology",
            sequence_prefix: "CutCraft_Dark_Psychology",
            drop_ratio: 0.36,
            buildup_min_sec: 1.6,
            buildup_max_sec: 2.0,
            drop_min_sec: 0.85,
            drop_max_sec: 1.50,
            outro_sec: 2.2,
            zoom_creep: 0.10,
            punch_scale: 0.10,
            use_speed_ramps: false,
            use_dissolves_in_buildup: true,
            dip_before_drop: true,
            ae_fx_tag: "vignette,contrast,film_grain",
        }
    } else if key.contains("pov") || key.contains("story") || key.contains("myth") {
        StyleProfile {
            canonical_name: "ai-pov-story",
            sequence_prefix: "CutCraft_AI_POV_Story",
            drop_ratio: 0.40,
            buildup_min_sec: 1.9,
            buildup_max_sec: 2.6,
            drop_min_sec: 1.35,
            drop_max_sec: 2.10,
            outro_sec: 2.6,
            zoom_creep: 0.09,
            punch_scale: 0.06,
            use_speed_ramps: false,
            use_dissolves_in_buildup: true,
            dip_before_drop: false,
            ae_fx_tag: "atmospheric_glow,push_in",
        }
    } else {
        StyleProfile {
            canonical_name: "movie-edit",
            sequence_prefix: "CutCraft_Movie_Edit",
            drop_ratio: 0.38,
            buildup_min_sec: 1.4,
            buildup_max_sec: 2.1,
            drop_min_sec: 0.45,
            drop_max_sec: 0.90,
            outro_sec: 2.2,
            zoom_creep: 0.09,
            punch_scale: 0.14,
            use_speed_ramps: true,
            use_dissolves_in_buildup: false,
            dip_before_drop: true,
            ae_fx_tag: "bezier_ramp,flash,chroma_glow",
        }
    }
}

fn build_candidate_pool(
    sheet: &ClipSheet,
    probes: &[VideoProbe],
    selected_indices: Option<&[usize]>,
) -> Vec<HeroCandidate> {
    if let Some(indices) = selected_indices {
        let picked: Vec<HeroCandidate> = indices
            .iter()
            .filter_map(|&i| sheet.candidates.get(i).cloned())
            .collect();
        if !picked.is_empty() {
            return picked;
        }
    }

    if !sheet.candidates.is_empty() {
        return sheet.candidates.clone();
    }

    // Fallback: slice probes uniformly if ClipSheet was empty
    let mut fallback = Vec::new();
    for (idx, p) in probes.iter().enumerate() {
        let step = (p.duration_sec / 4.0).max(1.5);
        let mut t = 0.0;
        while t + 0.5 < p.duration_sec && fallback.len() < 12 {
            let end = (t + 2.2).min(p.duration_sec);
            fallback.push(HeroCandidate {
                asset_index: idx,
                filename: p.filename.clone(),
                start_sec: round2(t),
                end_sec: round2(end),
                duration_sec: round2(end - t),
                drama_score: 0.55,
                motion_score: 0.30,
                contrast_score: 0.40,
                avg_luma: 80.0,
                mood: "dark_cinematic".to_string(),
                framing: if p.height > p.width {
                    "full_9x16".to_string()
                } else {
                    "full_16x9".to_string()
                },
                is_peak_action: false,
                has_flash: false,
                ..Default::default()
            });
            t += step;
        }
    }
    fallback
}

fn prioritize_pool_for_style(pool: &mut [HeroCandidate], style: &str) {
    let bonus = |c: &HeroCandidate| -> f64 {
        match style {
            "horror-edit" => {
                let mood_b = match c.mood.as_str() {
                    "horror_shadow" => 0.20,
                    "dark_cinematic" => 0.12,
                    "moody_contrast" => 0.06,
                    _ => 0.0,
                };
                mood_b + if c.has_flash { 0.08 } else { 0.0 }
            }
            "dark-psychology" => match c.mood.as_str() {
                "moody_contrast" => 0.16,
                "dark_cinematic" => 0.14,
                "horror_shadow" => 0.08,
                _ => 0.0,
            },
            "ai-pov-story" => {
                let mood_b = match c.mood.as_str() {
                    "dark_cinematic" | "moody_contrast" => 0.10,
                    _ => 0.04,
                };
                // Prefer smoother atmospheric shots over chaotic shaky motion
                mood_b + (1.0 - c.motion_score) * 0.08
            }
            _ => {
                // movie-edit: love dark_cinematic + high action + flashes
                let mood_b = match c.mood.as_str() {
                    "dark_cinematic" => 0.10,
                    "moody_contrast" | "bright_action" => 0.07,
                    _ => 0.0,
                };
                mood_b + if c.is_peak_action { 0.08 } else { 0.0 }
            }
        }
    };

    pool.sort_by(|a, b| {
        let sa = a.drama_score + bonus(a);
        let sb = b.drama_score + bonus(b);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
}

fn partition_candidates_by_act(
    pool: &[HeroCandidate],
    preserve_order: bool,
) -> (Vec<HeroCandidate>, Vec<HeroCandidate>, &HeroCandidate) {
    if preserve_order || pool.len() <= 2 {
        return (pool.to_vec(), pool.to_vec(), &pool[0]);
    }

    // Outro: highest drama hero hold (first candidate)
    let outro = &pool[0];

    // Drop: peak action / flash / high-motion shots
    let mut drop_shots: Vec<HeroCandidate> = pool
        .iter()
        .filter(|c| c.is_peak_action || c.has_flash || c.motion_score >= 0.32)
        .cloned()
        .collect();
    if drop_shots.is_empty() {
        drop_shots = pool.to_vec();
    }

    // Buildup: atmospheric / lower-motion establishing shots for tension
    let mut buildup_shots: Vec<HeroCandidate> = pool
        .iter()
        .filter(|c| !c.is_peak_action && c.motion_score < 0.45)
        .cloned()
        .collect();
    if buildup_shots.is_empty() {
        buildup_shots = pool.iter().rev().cloned().collect();
    }

    (buildup_shots, drop_shots, outro)
}

fn detect_beat_drop_sec(
    total_dur: f64,
    default_ratio: f64,
    audio_analysis: Option<&AudioAnalysis>,
) -> f64 {
    let target = (total_dur * default_ratio).clamp(2.4, (total_dur - 3.0).max(2.4));
    let Some(audio) = audio_analysis else {
        return round3(target);
    };

    let lo = (total_dur * 0.25).max(2.0);
    let hi = (total_dur * 0.56).min(total_dur - 2.5);
    if hi <= lo {
        return round3(target);
    }

    // Find the onset in [lo, hi] with highest following onset density (characteristic of a beat drop)
    let onsets = if !audio.strong_onsets_sec.is_empty() {
        &audio.strong_onsets_sec
    } else {
        &audio.beats_sec
    };

    let mut best_t: Option<f64> = None;
    let mut best_score = -1.0f64;

    for &t in onsets {
        if t < lo || t > hi {
            continue;
        }
        let after_density = onsets
            .iter()
            .filter(|&&o| o > t && o <= t + 3.0)
            .count() as f64;
        let proximity = 1.0 - ((t - target).abs() / (hi - lo).max(0.5)).clamp(0.0, 1.0);
        let score = after_density * 0.65 + proximity * 1.4;
        if score > best_score {
            best_score = score;
            best_t = Some(t);
        }
    }

    round3(best_t.unwrap_or(target))
}

fn build_three_act_slots(
    total_dur: f64,
    drop_sec: f64,
    outro_start: f64,
    profile: &StyleProfile,
    audio_analysis: Option<&AudioAnalysis>,
) -> Vec<(f64, f64, ActPhase)> {
    let beats: &[f64] = audio_analysis
        .map(|a| {
            if !a.beats_sec.is_empty() {
                a.beats_sec.as_slice()
            } else {
                a.strong_onsets_sec.as_slice()
            }
        })
        .unwrap_or(&[]);

    let mut slots: Vec<(f64, f64, ActPhase)> = Vec::new();

    // Act 1: Buildup (0.0 -> drop_sec)
    let mut cur = 0.0;
    let mut step_idx = 0usize;
    while cur < drop_sec - 0.35 {
        let span = profile.buildup_max_sec
            - (profile.buildup_max_sec - profile.buildup_min_sec)
                * ((step_idx as f64) * 0.35).min(1.0);
        let raw_next = (cur + span).min(drop_sec);
        let next = if drop_sec - raw_next < profile.buildup_min_sec * 0.75 {
            drop_sec
        } else {
            snap_to_beat(raw_next, beats, 0.16)
                .clamp(cur + 0.85, drop_sec)
        };
        slots.push((round3(cur), round3(next), ActPhase::Buildup));
        cur = next;
        step_idx += 1;
    }
    if cur < drop_sec {
        if let Some(last) = slots.last_mut() {
            last.1 = round3(drop_sec);
        }
    }

    // Act 2: Beat Drop & Velocity Hits (drop_sec -> outro_start)
    cur = drop_sec;
    let mut hit_idx = 0usize;
    while cur < outro_start - 0.25 {
        // Alternate slightly between crisp rapid hits and slightly breathing hero beats
        let base_len = if hit_idx % 3 == 0 {
            profile.drop_min_sec
        } else if hit_idx % 3 == 1 {
            (profile.drop_min_sec + profile.drop_max_sec) * 0.5
        } else {
            profile.drop_max_sec
        };
        let raw_next = (cur + base_len).min(outro_start);
        let next = if outro_start - raw_next < profile.drop_min_sec * 0.75 {
            outro_start
        } else {
            snap_to_beat(raw_next, beats, 0.12)
                .clamp(cur + 0.35, outro_start)
        };
        slots.push((round3(cur), round3(next), ActPhase::Drop));
        cur = next;
        hit_idx += 1;
    }
    if cur < outro_start {
        if let Some(last) = slots.last_mut() {
            last.1 = round3(outro_start);
        }
    }

    // Act 3: Hero Outro (outro_start -> total_dur)
    if total_dur - outro_start >= 0.4 {
        slots.push((round3(outro_start), round3(total_dur), ActPhase::Outro));
    } else if let Some(last) = slots.last_mut() {
        last.1 = round3(total_dur);
    }

    slots
}

fn snap_to_beat(t: f64, beats: &[f64], tolerance: f64) -> f64 {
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
        .unwrap_or(t)
}

/// Computes exact Premiere scale (%) to fill 1080x1920 vertical 9:16 with zero black bars.
/// For standard 1920x1080 horizontal footage -> 177.8% (~178%).
/// For 2.39:1 cinemascope footage with baked letterbox bars -> crops bars cleanly.
fn compute_vertical_cover_scale(probe: &VideoProbe, framing: &str) -> f64 {
    let src_w = probe.width.max(16) as f64;
    let src_h = probe.height.max(16) as f64;

    let scale_w = (SEQ_WIDTH as f64) / src_w;
    let scale_h = (SEQ_HEIGHT as f64) / src_h;
    let mut cover = scale_w.max(scale_h) * 100.0;

    if framing == "cinema_239" || framing == "letterbox_16x9" {
        cover *= 1.24;
    }

    round2(cover.clamp(50.0, 420.0))
}

fn compute_frame_visual_features(frame: &[u8], w: usize, h: usize) -> (f64, f64, f64) {
    let total_px = (w * h).max(1) as f64;
    let x0 = w / 3;
    let x1 = (2 * w) / 3;
    let y0 = h / 3;
    let y1 = (2 * h) / 3;

    let mut luma_sum = 0.0f64;
    let mut luma_sq_sum = 0.0f64;

    let mut c_luma_sum = 0.0f64;
    let mut c_luma_sq_sum = 0.0f64;
    let mut c_sat_sum = 0.0f64;
    let mut c_cnt = 0usize;

    let mut o_luma_sum = 0.0f64;
    let mut o_cnt = 0usize;

    for y in 0..h {
        let in_y = y >= y0 && y < y1;
        for x in 0..w {
            let idx = (y * w + x) * 3;
            let r = frame[idx] as f64;
            let g = frame[idx + 1] as f64;
            let b = frame[idx + 2] as f64;
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;

            luma_sum += luma;
            luma_sq_sum += luma * luma;

            if in_y && x >= x0 && x < x1 {
                c_luma_sum += luma;
                c_luma_sq_sum += luma * luma;
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let sat = if max_c > 1.0 {
                    (max_c - min_c) / max_c
                } else {
                    0.0
                };
                c_sat_sum += sat;
                c_cnt += 1;
            } else {
                o_luma_sum += luma;
                o_cnt += 1;
            }
        }
    }

    let mean_luma = luma_sum / total_px;
    let var = (luma_sq_sum / total_px - mean_luma * mean_luma).max(0.0);
    let std_luma = var.sqrt();

    let cf = c_cnt.max(1) as f64;
    let c_mean = c_luma_sum / cf;
    let c_std = (c_luma_sq_sum / cf - c_mean * c_mean).max(0.0).sqrt();
    let c_sat = c_sat_sum / cf;
    let o_mean = o_luma_sum / (o_cnt.max(1) as f64);

    // Center-third salience: local detail + subject/glow brightness pop + chromatic energy
    let center_pop = ((c_mean - o_mean).abs() / 90.0).clamp(0.0, 1.0);
    let center_detail = (c_std / 75.0).clamp(0.0, 1.0);
    let center_salience = (center_detail * 0.48 + center_pop * 0.30 + c_sat * 0.22).clamp(0.0, 1.0);

    (mean_luma, std_luma, center_salience)
}

fn compute_frame_mad(cur: &[u8], prev: &[u8]) -> f64 {
    let n = cur.len().min(prev.len());
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0u64;
    for i in 0..n {
        sum += (cur[i] as i32 - prev[i] as i32).unsigned_abs() as u64;
    }
    (sum as f64) / ((n as f64) * 255.0)
}

fn compute_rgb_hist(frame: &[u8]) -> [f64; 48] {
    let mut hist = [0.0f64; 48];
    let pixels = (frame.len() / 3).max(1) as f64;
    for px in frame.chunks_exact(3) {
        hist[(px[0] >> 4) as usize] += 1.0;
        hist[16 + (px[1] >> 4) as usize] += 1.0;
        hist[32 + (px[2] >> 4) as usize] += 1.0;
    }
    for v in &mut hist {
        *v /= pixels * 3.0;
    }
    hist
}

fn detect_candidate_framing(
    frame: &[u8],
    w: usize,
    h: usize,
    is_vertical: bool,
    default_framing: &str,
) -> String {
    let band = (h / 6).max(2);
    let band_luma = |y0: usize, y1: usize| -> f64 {
        let mut sum = 0.0f64;
        let mut cnt = 0usize;
        for y in y0..y1.min(h) {
            for x in 0..w {
                let i = (y * w + x) * 3;
                sum += 0.299 * frame[i] as f64
                    + 0.587 * frame[i + 1] as f64
                    + 0.114 * frame[i + 2] as f64;
                cnt += 1;
            }
        }
        sum / cnt.max(1) as f64
    };

    let top = band_luma(0, band);
    let bottom = band_luma(h.saturating_sub(band), h);
    let mid = band_luma(h / 3, (2 * h) / 3);

    if top < 16.0 && bottom < 16.0 && mid > 30.0 {
        if is_vertical {
            "letterbox_16x9".to_string()
        } else {
            "cinema_239".to_string()
        }
    } else {
        default_framing.to_string()
    }
}

fn compute_audio_rms_series(
    raw_f32le: Option<&[u8]>,
    num_frames: usize,
    fps: f64,
) -> Vec<f64> {
    let mut out = vec![0.0f64; num_frames];
    let Some(bytes) = raw_f32le else {
        return out;
    };
    let sample_count = bytes.len() / 4;
    if sample_count < 8 {
        return out;
    }

    let samples_per_frame = ((MINER_AUDIO_SR as f64) / fps).round().max(1.0) as usize;
    for f in 0..num_frames {
        let s0 = f * samples_per_frame;
        if s0 >= sample_count {
            break;
        }
        let s1 = ((f + 1) * samples_per_frame).min(sample_count);
        let mut sq = 0.0f64;
        for s in s0..s1 {
            let b = &bytes[s * 4..(s + 1) * 4];
            let val = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64;
            sq += val * val;
        }
        out[f] = (sq / ((s1 - s0).max(1) as f64)).sqrt();
    }

    // Normalize relative to 95th percentile so quiet and loud masters score comparably
    let mut sorted = out.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = sorted[((sorted.len() as f64 * 0.95) as usize).min(sorted.len().saturating_sub(1))];
    if p95 > 1e-5 {
        for v in &mut out {
            *v = (*v / p95).clamp(0.0, 1.0);
        }
    }
    out
}

fn abbreviate_filename(name: &str, max_len: usize) -> String {
    let clean = name.replace('|', "_");
    if clean.chars().count() <= max_len {
        return clean;
    }
    let stem = clean.rsplit_once('.').map(|(s, _)| s).unwrap_or(&clean);
    let take_n = max_len.saturating_sub(1).max(4);
    let truncated: String = stem.chars().take(take_n).collect();
    format!("{}~", truncated)
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_probe(name: &str, w: u32, h: u32, dur: f64) -> VideoProbe {
        VideoProbe {
            path: format!("C:/media/{}", name),
            filename: name.to_string(),
            width: w,
            height: h,
            fps: 23.976,
            duration_sec: dur,
            has_audio: true,
            sample_rate: 48_000,
            audio_channels: 2,
            codec: "h264".to_string(),
        }
    }

    fn sample_sheet() -> ClipSheet {
        ClipSheet {
            total_source_sec: 420.0,
            source_count: 1,
            candidates: vec![
                HeroCandidate {
                    asset_index: 0,
                    filename: "lanterns_ep01_4k.mp4".to_string(),
                    start_sec: 112.4,
                    end_sec: 114.8,
                    duration_sec: 2.4,
                    drama_score: 0.91,
                    motion_score: 0.68,
                    contrast_score: 0.72,
                    avg_luma: 52.0,
                    mood: "dark_cinematic".to_string(),
                    framing: "full_16x9".to_string(),
                    is_peak_action: true,
                    has_flash: true,
                    ..Default::default()
                },
                HeroCandidate {
                    asset_index: 0,
                    filename: "lanterns_ep01_4k.mp4".to_string(),
                    start_sec: 24.0,
                    end_sec: 26.5,
                    duration_sec: 2.5,
                    drama_score: 0.78,
                    motion_score: 0.18,
                    contrast_score: 0.65,
                    avg_luma: 38.0,
                    mood: "horror_shadow".to_string(),
                    framing: "full_16x9".to_string(),
                    is_peak_action: false,
                    has_flash: false,
                    ..Default::default()
                },
                HeroCandidate {
                    asset_index: 0,
                    filename: "lanterns_ep01_4k.mp4".to_string(),
                    start_sec: 280.2,
                    end_sec: 282.6,
                    duration_sec: 2.4,
                    drama_score: 0.85,
                    motion_score: 0.54,
                    contrast_score: 0.60,
                    avg_luma: 70.0,
                    mood: "dark_cinematic".to_string(),
                    framing: "full_16x9".to_string(),
                    is_peak_action: true,
                    has_flash: false,
                    ..Default::default()
                },
            ],
        }
    }

    #[test]
    fn compact_prompt_is_ultra_small_and_pipe_delimited() {
        let sheet = sample_sheet();
        let prompt = compact_shot_sheet_prompt(&sheet);
        assert!(prompt.contains("#idx|file|in-out|drama|motion|mood|action"));
        assert!(prompt.contains("PEAK+FLASH"));
        assert!(prompt.len() < 600);
    }

    #[test]
    fn cover_scale_fills_9x16_for_1080p_horizontal() {
        let probe = sample_probe("movie.mp4", 1920, 1080, 120.0);
        let scale = compute_vertical_cover_scale(&probe, "full_16x9");
        assert!((scale - 177.78).abs() < 0.1);
    }

    #[test]
    fn assembles_vertical_60fps_edit_with_speed_ramps_and_audio() {
        let probes = vec![sample_probe("lanterns_ep01_4k.mp4", 1920, 1080, 420.0)];
        let audio_probe = VideoProbe {
            path: "C:/media/trending_track.mp3".to_string(),
            filename: "trending_track.mp3".to_string(),
            width: 0,
            height: 0,
            fps: 0.0,
            duration_sec: 24.0,
            has_audio: true,
            sample_rate: 48_000,
            audio_channels: 2,
            codec: "mp3".to_string(),
        };
        let audio = AudioAnalysis {
            bpm: 128.0,
            beats_sec: (0..40).map(|i| i as f64 * 0.46875).collect(),
            strong_onsets_sec: vec![1.87, 3.75, 6.56, 7.50, 8.43, 9.37, 11.25, 13.12],
            speech_segments: Vec::new(),
            silence_segments: Vec::new(),
            duration_sec: 24.0,
        };

        let tl = assemble_human_edit_from_sheet(
            &sample_sheet(),
            &probes,
            Some(&audio_probe),
            Some(&audio),
            "movie-edit",
            None,
            18.0,
        );

        assert_eq!(tl.width, 1080);
        assert_eq!(tl.height, 1920);
        assert_eq!(tl.fps, 60.0);
        assert!(!tl.video_tracks[0].clips.is_empty());
        assert_eq!(tl.audio_tracks.len(), 1);
        assert!(
            tl.video_tracks[0]
                .clips
                .iter()
                .any(|c| c.notes.as_deref().unwrap_or("").contains("speed_ramp"))
        );
        assert!(tl.markers.iter().any(|m| m.name == "BEAT DROP"));
    }

    #[test]
    fn diversity_filter_spreads_candidates_across_timeline() {
        let probes = vec![sample_probe("long.mp4", 1920, 1080, 300.0)];
        let mut pool = Vec::new();
        // 10 clustered clips inside 5 seconds + 3 spread clips across timeline
        for i in 0..10 {
            pool.push(HeroCandidate {
                asset_index: 0,
                filename: "long.mp4".to_string(),
                start_sec: 10.0 + i as f64 * 0.4,
                end_sec: 12.0 + i as f64 * 0.4,
                duration_sec: 2.0,
                drama_score: 0.90 - i as f64 * 0.01,
                motion_score: 0.5,
                contrast_score: 0.6,
                avg_luma: 60.0,
                mood: "dark_cinematic".to_string(),
                framing: "full_16x9".to_string(),
                is_peak_action: true,
                has_flash: false,
                ..Default::default()
            });
        }
        for &t in &[80.0, 160.0, 240.0] {
            pool.push(HeroCandidate {
                asset_index: 0,
                filename: "long.mp4".to_string(),
                start_sec: t,
                end_sec: t + 2.2,
                duration_sec: 2.2,
                drama_score: 0.75,
                motion_score: 0.4,
                contrast_score: 0.5,
                avg_luma: 55.0,
                mood: "dark_cinematic".to_string(),
                framing: "full_16x9".to_string(),
                is_peak_action: false,
                has_flash: false,
                ..Default::default()
            });
        }

        let selected = select_diverse_top_candidates(pool, &probes, 4);
        assert_eq!(selected.len(), 4);
        let clustered_count = selected.iter().filter(|c| c.start_sec < 20.0).count();
        assert_eq!(clustered_count, 1);
    }
}
