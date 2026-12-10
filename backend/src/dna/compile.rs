//! The deterministic compiler: Edit DNA + casting + brief into a TimelineIR v2.
//!
//! The same inputs always give the same output. There is no model call and no randomness, so a render can be
//! repeated and a change in the output always traces back to a change in an input.
//!
//! What the reference decides, the compiler copies as measured:
//!   * the cut grid, to the frame, and each dissolve length
//!   * every effect with its fitted parameters, at its measured time
//!   * the colour grade
//!   * the text style and timing of each text layer
//! What the user decides:
//!   * the footage, through the casting result
//!   * the words, from the brief
//!   * the watermark, from `brand.json` or the chat
//!   * the music, through the audio plan that was mixed into one soundtrack file
//! What is dropped on purpose: the reference creator's own mark and handles. They are never compiled, and a
//! user line or brand text that repeats one stops the compile.

use super::brand::BrandFile;
use super::ir::{FxBrand, FxClip, FxCut, FxEvent, FxGrade, FxKind, FxSection, FxSpec, FxText, IR_VERSION};
use super::soundtrack::SoundtrackFile;
use super::{EditDna, Effect, Shot, Transition};
use crate::brief::{BrandBrief, Brief, TextMode};
use crate::cast::{Assignment, CastResult, ClipWindow};
use crate::models::{ClipItem, MediaAsset, MediaType, MotionTransform, ScalarKeyframe, TimelineIR, TimelineMarker, Track};
use crate::pipeline::edit_grammar::knots_mean;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

const SAMPLE_RATE: u32 = 48_000;
/// Drift under these (widths per second, log zoom per second) is camera noise, not a move.
const DRIFT_MIN: f64 = 0.012;
const ZOOM_MIN: f64 = 0.002;
/// A speed curve whose fastest part is this much faster than its slowest is a ramp.
const RAMP_RATIO: f64 = 1.15;

/// A file the casting pool draws from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceFile {
    pub id: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub has_audio: bool,
}

pub struct CompileInput<'a> {
    pub dna: &'a EditDna,
    pub cast: &'a CastResult,
    pub pool: &'a [ClipWindow],
    pub sources: &'a [SourceFile],
    pub brief: &'a Brief,
    /// Used when the brief asks for the brand file.
    pub brand_file: Option<&'a BrandFile>,
    /// The mixed soundtrack, when the audio plan had sound to play.
    pub soundtrack: Option<&'a SoundtrackFile>,
    pub name: &'a str,
    /// Shorten the edit to about this many seconds, ending on a cut of the reference.
    pub target_sec: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CompileReport {
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub clips: usize,
    /// Shots of the reference that took no clip, so the previous clip runs through them.
    pub held_shots: Vec<usize>,
    pub events: BTreeMap<String, usize>,
    pub events_dropped: usize,
    pub text_layers: usize,
    pub text_layers_unfilled: usize,
    /// Reference branding items that were left out.
    pub branding_stripped: usize,
    pub brand: bool,
    pub notes: Vec<String>,
}

pub struct Compiled {
    pub timeline: TimelineIR,
    pub fx: FxSpec,
    pub report: CompileReport,
}

fn r5(x: f64) -> f64 {
    (x * 100_000.0).round() / 100_000.0
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn fnv(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// One stretch of the edit that plays one clip. It starts at a filled shot and runs through any shots that
/// took no clip.
struct Segment<'a> {
    shot: &'a Shot,
    start: f64,
    end: f64,
    assignment: &'a Assignment,
    window: &'a ClipWindow,
}

fn reference_handles(dna: &EditDna) -> Vec<String> {
    dna.branding_handles()
}

fn repeats_a_handle(text: &str, handles: &[String]) -> Option<String> {
    let low = text.to_lowercase();
    handles.iter().find(|h| low.contains(h.as_str())).cloned()
}

fn canvas(dna: &EditDna) -> (u32, u32) {
    if dna.source.height >= dna.source.width { (1080, 1920) } else { (1920, 1080) }
}

fn drift_for(shot: &Shot) -> &'static str {
    let m = &shot.motion;
    if m.zoom_per_sec > ZOOM_MIN && m.zoom_per_sec.abs() >= m.drift_x_per_sec.abs() * 0.2 {
        "push_in"
    } else if m.zoom_per_sec < -ZOOM_MIN && m.zoom_per_sec.abs() >= m.drift_x_per_sec.abs() * 0.2 {
        "pull_out"
    } else if m.drift_x_per_sec > DRIFT_MIN {
        "pan_right"
    } else if m.drift_x_per_sec < -DRIFT_MIN {
        "pan_left"
    } else {
        "none"
    }
}

/// The reference's speed curve for a shot, scaled so its mean is the speed the casting chose. `None` when the
/// shot ran at one speed.
fn ramp_for(shot: &Shot, speed: f64) -> Option<Vec<(f64, f64)>> {
    let raw = shot.speed.get("knots")?.as_array()?;
    let knots: Vec<(f64, f64)> = raw.iter().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect();
    if knots.len() < 2 {
        return None;
    }
    let (lo, hi) = knots.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), k| (lo.min(k.1), hi.max(k.1)));
    if lo <= 0.0 || hi / lo < RAMP_RATIO {
        return None;
    }
    let ratio = speed / knots_mean(&knots);
    Some(knots.into_iter().map(|(u, v)| (r3(u), r3(v * ratio))).collect())
}

fn effect_to_fx(e: &Effect, fps_out: f64, total: f64) -> FxKind {
    match e {
        Effect::ZoomPunch { scale, decay } => FxKind::ZoomPunch { scale: *scale, decay: *decay },
        Effect::Shake { amp, hz, decay, rot_deg } => FxKind::Shake { amp: *amp, hz: *hz, decay: *decay, rot_deg: *rot_deg },
        Effect::Flash { color, dur, alpha } => FxKind::Flash { color: color.clone(), dur: *dur, alpha: *alpha },
        Effect::RgbSplit { frac, decay } => FxKind::RgbSplit { px: *frac, decay: *decay },
        // The renderer shows an impact frame while `x < dur`. A quarter frame short of N frames keeps it to N
        // frames at the output rate whatever rounding the sample times pick up.
        Effect::ImpactFrame { frames } => FxKind::ImpactFrame { dur: r5((frames.round().max(1.0) - 0.25) / fps_out) },
        Effect::Flicker { hz, alpha, dur } => FxKind::Flicker { hz: *hz, alpha: *alpha, dur: *dur },
        Effect::Letterbox { frac, in_sec, until } => FxKind::Letterbox { frac: *frac, in_sec: *in_sec, until: until.min(total) },
        Effect::BlurIn { dur, radius } => FxKind::BlurIn { dur: *dur, radius: *radius },
        Effect::Glow { amount, decay } => FxKind::Glow { amount: *amount, decay: *decay },
        Effect::FilmBurn { dur, alpha } => FxKind::FilmBurn { dur: *dur, alpha: *alpha },
        Effect::ShapeLayerBurst { dur, count, color, alpha } => FxKind::ShapeLayerBurst { dur: *dur, count: *count, color: color.clone(), alpha: *alpha },
        Effect::TextBehindSubject { text, dur, color, size_frac, y_frac } => FxKind::TextBehindSubject { text: text.clone(), dur: *dur, color: color.clone(), size_frac: *size_frac, y_frac: *y_frac },
        Effect::SubtitleCaptions { text, dur, color, bg_alpha, y_frac } => FxKind::SubtitleCaptions { text: text.clone(), dur: *dur, color: color.clone(), bg_alpha: *bg_alpha, y_frac: *y_frac },
        Effect::ShatterParticleBurst { dur, count, color, alpha } => FxKind::ShatterParticleBurst { dur: *dur, count: *count, color: color.clone(), alpha: *alpha },
        Effect::FlashZoomBlur { dur, strength, flash_alpha } => FxKind::FlashZoomBlur { dur: *dur, strength: *strength, flash_alpha: *flash_alpha },
        Effect::DuotoneGrade { dur, shadow_color, highlight_color, mix } => FxKind::DuotoneGrade { dur: *dur, shadow_color: shadow_color.clone(), highlight_color: highlight_color.clone(), mix: *mix },
        Effect::Text3dExtruded { text, dur, color, extrude_color, depth, behind_subject } => FxKind::Text3dExtruded { text: text.clone(), dur: *dur, color: color.clone(), extrude_color: extrude_color.clone(), depth: *depth, behind_subject: *behind_subject },
        Effect::GraffitiStickerOverlay { text, dur, color, x_frac, y_frac, rot_deg } => FxKind::GraffitiStickerOverlay { text: text.clone(), dur: *dur, color: color.clone(), x_frac: *x_frac, y_frac: *y_frac, rot_deg: *rot_deg },
        Effect::DirectionalBlurWhip { dur, angle_deg, strength } => FxKind::DirectionalBlurWhip { dur: *dur, angle_deg: *angle_deg, strength: *strength },
        Effect::Camera3dFlythrough { text, dur, tilt_deg, zoom_end, color } => FxKind::Camera3dFlythrough { text: text.clone(), dur: *dur, tilt_deg: *tilt_deg, zoom_end: *zoom_end, color: color.clone() },
        Effect::LightStreakFlare { dur, color, angle_deg, alpha } => FxKind::LightStreakFlare { dur: *dur, color: color.clone(), angle_deg: *angle_deg, alpha: *alpha },
        Effect::ZoomBlurPush { dur, strength, flash_alpha } => FxKind::ZoomBlurPush { dur: *dur, strength: *strength, flash_alpha: *flash_alpha },
        Effect::NeonWriteOnStroke { dur, color, thickness, pattern } => FxKind::NeonWriteOnStroke { dur: *dur, color: color.clone(), thickness: *thickness, pattern: pattern.clone() },
        Effect::MaskedTextGlowStroke { text, dur, color, size_frac, y_frac } => FxKind::MaskedTextGlowStroke { text: text.clone(), dur: *dur, color: color.clone(), size_frac: *size_frac, y_frac: *y_frac },
        Effect::MotionTrackedDoodle { dur, color, style, alpha } => FxKind::MotionTrackedDoodle { dur: *dur, color: color.clone(), style: style.clone(), alpha: *alpha },
        Effect::LumaMatteFlash { dur, bg_color, fg_color, alpha } => FxKind::LumaMatteFlash { dur: *dur, bg_color: bg_color.clone(), fg_color: fg_color.clone(), alpha: *alpha },
        Effect::RotoscopeCutout { dur, bg_color, outline_color, outline_px } => FxKind::RotoscopeCutout { dur: *dur, bg_color: bg_color.clone(), outline_color: outline_color.clone(), outline_px: *outline_px },
        Effect::Text3dPlaneBurst { text, dur, color, burst_color, tilt_deg } => FxKind::Text3dPlaneBurst { text: text.clone(), dur: *dur, color: color.clone(), burst_color: burst_color.clone(), tilt_deg: *tilt_deg },
    }
}

pub fn compile(inp: &CompileInput) -> Result<Compiled, String> {
    let dna = inp.dna;
    let problems = dna.validate();
    if !problems.is_empty() {
        return Err(format!("The Edit DNA is not valid: {}", problems.join("; ")));
    }
    let fps_ref = dna.source.fps;
    let fps_out = fps_ref.clamp(24.0, 60.0);
    let (width, height) = canvas(dna);
    let mut notes: Vec<String> = Vec::new();

    // ---- segments: which clip plays when --------------------------------------------------------------
    let by_slot: HashMap<usize, &Assignment> = inp.cast.assignments.iter().map(|a| (a.slot, a)).collect();
    let limit = inp.target_sec.filter(|t| *t > 0.5);
    let mut segs: Vec<Segment> = Vec::new();
    let mut held: Vec<usize> = Vec::new();
    for shot in &dna.shots {
        let start = shot.start_frame as f64 / fps_ref;
        let end = shot.end_frame as f64 / fps_ref;
        if let Some(t) = limit {
            if !segs.is_empty() && start >= t - 0.25 {
                break;
            }
        }
        let fill = (!shot.reject).then(|| by_slot.get(&shot.index).copied()).flatten().and_then(|a| a.window.map(|w| (a, w)));
        match fill {
            Some((a, w)) => {
                let window = inp.pool.get(w).ok_or_else(|| format!("slot {} names pool window {w}, which does not exist", shot.index))?;
                segs.push(Segment { shot, start: if segs.is_empty() { 0.0 } else { start }, end, assignment: a, window });
            }
            None => {
                held.push(shot.index);
                if let Some(last) = segs.last_mut() {
                    last.end = end;
                }
            }
        }
    }
    let Some(last) = segs.last() else {
        return Err("No slot of the reference has a clip. Add footage and cast again.".into());
    };
    let total = r5(last.end);
    if !held.is_empty() {
        let rejected = held.iter().filter(|i| dna.shots[**i].reject).count();
        let empty = held.len() - rejected;
        if empty > 0 {
            notes.push(format!("{empty} shot(s) had no clip that fit. The clip before each one runs through it."));
        }
        if rejected > 0 {
            notes.push(format!("{rejected} blank or impact shot(s) of the reference stay on the previous clip, and their effects play over it."));
        }
    }
    // a shot that took no clip but starts the reel is covered by the first segment, which starts at 0
    if segs[0].shot.index > 0 {
        notes.push("The reel's first shot took no clip, so the first clip starts at 0.".into());
    }

    // ---- assets and clips ------------------------------------------------------------------------------
    let source_by_id: HashMap<&str, &SourceFile> = inp.sources.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut assets: Vec<MediaAsset> = Vec::new();
    let mut clips: Vec<ClipItem> = Vec::new();
    let mut clip_fx: BTreeMap<String, FxClip> = BTreeMap::new();
    let mut cuts: Vec<FxCut> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        let src = source_by_id.get(s.window.source_id.as_str()).ok_or_else(|| format!("the pool window {} comes from {}, which is not in the sources", s.window.id, s.window.source_id))?;
        if !assets.iter().any(|a| a.id == src.id) {
            assets.push(MediaAsset {
                id: src.id.clone(),
                name: std::path::Path::new(&src.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| src.id.clone()),
                path: src.path.clone(),
                media_type: MediaType::Video,
                duration_sec: r3(src.duration_sec),
                fps: src.fps,
                width: src.width,
                height: src.height,
                has_audio: src.has_audio,
                sample_rate: SAMPLE_RATE,
                audio_channels: 2,
            });
        }
        let dur = s.end - s.start;
        let knots = ramp_for(s.shot, s.assignment.speed);
        let speed = knots.as_deref().map(knots_mean).unwrap_or(s.assignment.speed).clamp(0.1, 4.0);
        let span = dur * speed;
        let mut src_in = s.assignment.source_in_sec.max(0.0);
        let mut src_out = src_in + span;
        if src.duration_sec > 0.2 && src_out > src.duration_sec {
            src_in = (src.duration_sec - span).max(0.0);
            src_out = (src_in + span).min(src.duration_sec);
        }
        let id = format!("v1-{:02}", i + 1);
        let cover = (width as f64 / src.width.max(1) as f64).max(height as f64 / src.height.max(1) as f64) * 100.0;
        clips.push(ClipItem {
            id: id.clone(),
            name: format!("Shot {:02}", s.shot.index + 1),
            asset_id: src.id.clone(),
            start_sec: r5(s.start),
            end_sec: r5(s.end),
            source_in_sec: r5(src_in),
            source_out_sec: r5(src_out.max(src_in + 0.05)),
            speed: r5(speed),
            motion: Some(MotionTransform { scale: cover, center_x: 0.0, center_y: 0.0, rotation: 0.0, scale_keyframes: vec![ScalarKeyframe { time_sec: 0.0, value: r3(cover) }], position_keyframes: vec![] }),
            opacity: Some(100.0),
            volume_db: Some(-60.0),
            label: Some(format!("{} {} {}", s.window.subject, s.window.action, s.window.origin).trim().to_string()),
            notes: Some(format!("slot {} from {} at {:.2}, score {:.2}{}", s.shot.index, s.window.id, s.assignment.source_in_sec, s.assignment.score, if s.assignment.note.is_empty() { String::new() } else { format!(", {}", s.assignment.note) })),
            linked_clip_id: None,
        });
        clip_fx.insert(
            id,
            FxClip {
                ramp: knots.is_some(),
                ramp_knots: knots.map(|k| k.into_iter().map(|(u, v)| [u, v]).collect()),
                drift: drift_for(s.shot).into(),
            },
        );
        if i > 0 {
            let (transition, duration_sec) = match s.shot.transition_in {
                Transition::Dissolve => ("dissolve", r5(s.shot.dissolve_frames.map(|f| f as f64 / fps_ref).unwrap_or(0.3))),
                _ => ("cut", 0.0),
            };
            cuts.push(FxCut { time_sec: r5(s.start), transition: transition.into(), duration_sec });
        }
    }

    // ---- effects ---------------------------------------------------------------------------------------
    let mut events: Vec<FxEvent> = Vec::new();
    let mut dropped = 0usize;
    for e in &dna.events {
        if e.t >= total - 0.01 {
            dropped += 1;
            continue;
        }
        let kind = effect_to_fx(&e.effect, fps_out, total);
        events.push(FxEvent { t: r5(e.t.max(0.0)), name: kind.name().into(), kind });
    }
    if let Some(bars) = dna.letterbox.static_bars.as_ref().filter(|b| b.frac > 0.0) {
        events.push(FxEvent { t: 0.0, name: "letterbox".into(), kind: FxKind::Letterbox { frac: bars.frac.min(0.45), in_sec: 0.02, until: total } });
        notes.push(format!("The reference has fixed bars of {:.0}% of the frame height. They are kept.", bars.frac * 100.0));
    }
    events.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in &events {
        *counts.entry(e.name.clone()).or_default() += 1;
    }
    if dropped > 0 {
        notes.push(format!("{dropped} effect(s) fall after the end of the shortened edit and were left out."));
    }
    if fps_ref > 60.0 + 1e-6 || fps_ref < 24.0 - 1e-6 {
        notes.push(format!("The reference runs at {fps_ref:.3} fps. The renderer supports 24 to 60, so the edit renders at {fps_out:.0} fps and effect times are kept in seconds."));
    }

    // ---- grade -----------------------------------------------------------------------------------------
    let mut sections: Vec<FxSection> = Vec::new();
    if dna.grade.graded {
        let g = &dna.grade.params;
        sections.push(FxSection {
            name: "main".into(),
            start: 0.0,
            end: total,
            grade: FxGrade { contrast: g.contrast, crush: g.crush, lift: g.lift, saturation: g.saturation, shadow_tint: g.shadow_tint, highlight_tint: g.highlight_tint },
        });
    }

    // ---- text ------------------------------------------------------------------------------------------
    let handles = reference_handles(dna);
    let mut layers: Vec<&super::TextLayer> = dna.text_layers.iter().filter(|l| !l.branding && l.start_sec < total).collect();
    layers.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut text_layers: Vec<FxText> = Vec::new();
    let mut unfilled = 0usize;
    if inp.brief.text.mode == TextMode::Own {
        for (k, l) in layers.iter().enumerate() {
            let Some(line) = inp.brief.text.lines.get(k).map(|s| s.trim()).filter(|s| !s.is_empty()) else {
                unfilled += 1;
                continue;
            };
            if let Some(h) = repeats_a_handle(line, &handles) {
                return Err(format!("The text {line:?} repeats the reference creator's handle {h:?}. Change the line."));
            }
            text_layers.push(FxText {
                text: line.to_string(),
                start_sec: r5(l.start_sec),
                end_sec: r5(l.end_sec.min(total)),
                box_: l.box_,
                anchor: if l.anchor.is_empty() { "center".into() } else { l.anchor.clone() },
                size_frac: if l.size_frac > 0.0 { l.size_frac } else { 0.05 },
                font_class: l.font_class.clone(),
                animation: l.animation.clone(),
            });
        }
        if unfilled > 0 {
            notes.push(format!("The reference has {} text layer(s) and you gave {} line(s). The last {unfilled} layer(s) are left out.", layers.len(), inp.brief.text.lines.len()));
        }
        let spare = inp.brief.text.lines.len().saturating_sub(layers.len());
        if spare > 0 {
            notes.push(format!("{spare} of your text line(s) have no layer to sit in. The reference had only {}.", layers.len()));
        }
    } else if !layers.is_empty() {
        notes.push(format!("You asked for no text, so the reference's {} text layer(s) are left out.", layers.len()));
    }

    // ---- brand -----------------------------------------------------------------------------------------
    let reference_anchor = dna.branding.first().map(|b| b.anchor.as_str()).filter(|a| !a.is_empty());
    let from_chat;
    let brand_src: Option<&BrandFile> = match &inp.brief.brand {
        BrandBrief::None => None,
        BrandBrief::BrandFile => Some(inp.brand_file.ok_or("The brief asks for the watermark from data/brand.json, but no brand file was given.")?),
        BrandBrief::Handle { handle } => {
            from_chat = BrandFile::from_handle(handle);
            Some(&from_chat)
        }
    };
    let brand: Option<FxBrand> = match brand_src {
        Some(b) => {
            b.check()?;
            if let Some(text) = b.visible_text() {
                if let Some(h) = repeats_a_handle(text, &handles) {
                    return Err(format!("The watermark text {text:?} repeats the reference creator's handle {h:?}. It would credit someone else's work to you."));
                }
            }
            Some(b.layer(reference_anchor))
        }
        None => None,
    };
    let stripped = dna.branding.len();
    if stripped > 0 {
        notes.push(format!("The reference's own watermark ({} item(s)) is not copied.", stripped));
    }

    // ---- sections of the spec --------------------------------------------------------------------------
    let drop_sec = dna.audio.get("drop_sec").and_then(|v| v.as_f64()).filter(|d| *d > 0.0 && *d < total).map(r5);
    let beats: Vec<f64> = dna.audio.get("beats_sec").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_f64()).filter(|t| *t >= 0.0 && *t < total).map(r5).collect()).unwrap_or_default();
    let fx = FxSpec {
        mode: "channel".into(),
        style: "channel".into(),
        framing: "fill".into(),
        animation_level: "hyper".into(),
        drop_sec,
        beats_sec: beats,
        cuts,
        clips: clip_fx,
        overlays: vec![],
        events,
        sections,
        text_layers,
        brand,
    };

    // ---- audio -----------------------------------------------------------------------------------------
    let mut audio_tracks: Vec<Track> = Vec::new();
    if let Some(s) = inp.soundtrack {
        assets.push(MediaAsset {
            id: "asset-soundtrack".into(),
            name: std::path::Path::new(&s.path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "soundtrack.wav".into()),
            path: s.path.clone(),
            media_type: MediaType::Audio,
            duration_sec: r3(s.duration_sec),
            fps: fps_out,
            width: 0,
            height: 0,
            has_audio: true,
            sample_rate: SAMPLE_RATE,
            audio_channels: 2,
        });
        audio_tracks.push(Track {
            index: 1,
            name: "A1 - Soundtrack".into(),
            clips: vec![ClipItem {
                id: "a1-soundtrack".into(),
                name: "Soundtrack".into(),
                asset_id: "asset-soundtrack".into(),
                start_sec: 0.0,
                end_sec: total,
                source_in_sec: 0.0,
                source_out_sec: total,
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(0.0),
                label: Some("Music bed".into()),
                notes: Some("music and sound effects mixed from the audio plan".into()),
                linked_clip_id: None,
            }],
            transitions: vec![],
        });
    }

    // ---- the timeline ----------------------------------------------------------------------------------
    let markers: Vec<TimelineMarker> = fx
        .events
        .iter()
        .filter(|e| matches!(e.kind, FxKind::ImpactFrame { .. }))
        .map(|e| TimelineMarker { name: "IMPACT".into(), comment: "impact frame".into(), time_sec: e.t, color: "red".into() })
        .collect();
    let mut metadata: HashMap<String, serde_json::Value> = HashMap::new();
    metadata.insert("ir_version".into(), json!(IR_VERSION));
    metadata.insert("fx".into(), serde_json::to_value(&fx).map_err(|e| e.to_string())?);
    metadata.insert("edit_style".into(), json!("dna"));
    metadata.insert("dna".into(), json!({ "fps": fps_ref, "frame_count": dna.source.frame_count, "shots": dna.shots.len(), "generator": dna.generator.as_ref().map(|g| format!("{} {}", g.name, g.version)) }));
    metadata.insert("cast".into(), json!({ "mean_score": r3(inp.cast.mean_score), "unfilled": inp.cast.unfilled }));
    let timeline = TimelineIR {
        id: format!("dna-{:08x}", fnv(&format!("{}|{}|{}|{}", inp.name, dna.source.frame_count, clips.len(), total))),
        name: inp.name.to_string(),
        width,
        height,
        fps: fps_out,
        ntsc: false,
        sample_rate: SAMPLE_RATE,
        duration_sec: total,
        assets,
        video_tracks: vec![Track { index: 1, name: "V1".into(), clips, transitions: vec![] }],
        audio_tracks,
        captions: vec![],
        markers,
        metadata,
    };
    let report = CompileReport {
        fps: fps_out,
        width,
        height,
        duration_sec: total,
        clips: segs.len(),
        held_shots: held,
        events: counts,
        events_dropped: dropped,
        text_layers: fx.text_layers.len(),
        text_layers_unfilled: unfilled,
        branding_stripped: stripped,
        brand: fx.brand.is_some(),
        notes,
    };
    Ok(Compiled { timeline, fx, report })
}

/// Helpers the other modules' tests share.
#[cfg(test)]
pub mod tests_support {
    use super::*;
    use crate::brief::{FootageBrief, MusicBrief, TextBrief};
    use crate::cast::{ScoreParts, ShotSize};

    /// The compiled effect spec for a DNA with a plain pool: one window per shot, no text, no brand.
    pub fn fx_of(dna: &EditDna) -> FxSpec {
        let sources: Vec<SourceFile> = (0..3).map(|i| SourceFile { id: format!("src-{i}"), path: format!("/footage/clip{i}.mp4"), width: 1920, height: 1080, fps: 30.0, duration_sec: 60.0, has_audio: true }).collect();
        let pool: Vec<ClipWindow> = (0..dna.shots.len())
            .map(|i| ClipWindow {
                id: format!("w{i}"),
                source_id: format!("src-{}", i % 3),
                origin: "user_library".into(),
                start_sec: (i / 3) as f64 * 8.0,
                end_sec: (i / 3) as f64 * 8.0 + 6.0,
                size: ShotSize::Unknown,
                motion: None,
                subject: "person".into(),
                action: "walk".into(),
                emotion: "neutral".into(),
                quality: Some(0.8),
            })
            .collect();
        let assignments = dna
            .shots
            .iter()
            .filter(|s| !s.reject)
            .enumerate()
            .map(|(n, s)| Assignment { slot: s.index, window: Some(n), window_id: Some(pool[n].id.clone()), score: 0.8, parts: ScoreParts::default(), speed: 1.0, source_in_sec: pool[n].start_sec, note: String::new() })
            .collect();
        let cast = CastResult { assignments, unfilled: vec![], mean_score: 0.8, notes: vec![] };
        let brief = Brief { footage: FootageBrief { extra_sources: vec![], query: None }, text: TextBrief { mode: TextMode::None, lines: vec![] }, brand: BrandBrief::None, music: MusicBrief::SameAsReference, notes: vec![], questions_asked: 0 };
        compile(&CompileInput { dna, cast: &cast, pool: &pool, sources: &sources, brief: &brief, brand_file: None, soundtrack: None, name: "x", target_sec: None }).expect("compiles").fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief::{FootageBrief, MusicBrief, TextBrief};
    use crate::cast::{ScoreParts, ShotSize};

    const FIXTURE: &str = include_str!("fixtures/slate30.dna.json");

    fn dna() -> EditDna {
        EditDna::from_json(FIXTURE).expect("fixture parses")
    }

    fn brief(text: &[&str], brand: BrandBrief) -> Brief {
        Brief {
            footage: FootageBrief { extra_sources: vec![], query: None },
            text: TextBrief { mode: if text.is_empty() { TextMode::None } else { TextMode::Own }, lines: text.iter().map(|s| s.to_string()).collect() },
            brand,
            music: MusicBrief::SameAsReference,
            notes: vec![],
            questions_asked: 0,
        }
    }

    fn sources() -> Vec<SourceFile> {
        (0..3).map(|i| SourceFile { id: format!("src-{i}"), path: format!("/footage/clip{i}.mp4"), width: 1920, height: 1080, fps: 30.0, duration_sec: 60.0, has_audio: true }).collect()
    }

    fn pool() -> Vec<ClipWindow> {
        (0..14)
            .map(|i| ClipWindow {
                id: format!("w{i}"),
                source_id: format!("src-{}", i % 3),
                origin: "user_library".into(),
                start_sec: (i / 3) as f64 * 8.0,
                end_sec: (i / 3) as f64 * 8.0 + 6.0,
                size: ShotSize::Unknown,
                motion: None,
                subject: "person".into(),
                action: "walk".into(),
                emotion: "neutral".into(),
                quality: Some(0.8),
            })
            .collect()
    }

    /// A casting result that fills every shot that is not rejected, one window per slot.
    fn cast_all(dna: &EditDna, pool: &[ClipWindow]) -> CastResult {
        let mut assignments = Vec::new();
        for (n, s) in dna.shots.iter().filter(|s| !s.reject).enumerate() {
            let w = n % pool.len();
            assignments.push(Assignment { slot: s.index, window: Some(w), window_id: Some(pool[w].id.clone()), score: 0.8, parts: ScoreParts::default(), speed: 1.0, source_in_sec: pool[w].start_sec, note: String::new() });
        }
        CastResult { assignments, unfilled: vec![], mean_score: 0.8, notes: vec![] }
    }

    fn run(dna: &EditDna, b: &Brief, brand: Option<&BrandFile>, soundtrack: Option<&SoundtrackFile>, target: Option<f64>) -> Result<Compiled, String> {
        let (p, s) = (pool(), sources());
        let c = cast_all(dna, &p);
        compile(&CompileInput { dna, cast: &c, pool: &p, sources: &s, brief: b, brand_file: brand, soundtrack, name: "Test edit", target_sec: target })
    }

    #[test]
    fn the_clips_tile_the_reel_and_keep_its_cut_grid_to_the_frame() {
        let d = dna();
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        let v1 = &out.timeline.video_tracks[0].clips;
        assert_eq!(v1.len(), d.shots.len());
        assert_eq!(v1[0].start_sec, 0.0);
        for w in v1.windows(2) {
            assert_eq!(w[0].end_sec, w[1].start_sec, "no gap and no overlap");
        }
        assert!((v1.last().unwrap().end_sec - 20.0).abs() < 1e-9);
        let ref_cuts: Vec<f64> = d.cut_times_sec();
        let got: Vec<f64> = out.fx.cuts.iter().map(|c| c.time_sec).collect();
        assert_eq!(got.len(), ref_cuts.len());
        for (a, b) in got.iter().zip(&ref_cuts) {
            assert!((a - b).abs() < 1e-4, "{a} vs {b}");
        }
        assert_eq!(out.fx.cuts.last().unwrap().transition, "dissolve");
        assert_eq!(out.fx.cuts[0].transition, "cut");
        assert_eq!(out.timeline.fps, 30.0);
    }

    #[test]
    fn every_effect_of_the_reference_is_in_the_spec_with_its_parameters() {
        let d = dna();
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        assert_eq!(out.fx.events.len(), d.events.len(), "{:?}", out.report.notes);
        let flash = d.events.iter().find(|e| e.effect.kind() == "flash").unwrap();
        let (Effect::Flash { dur, alpha, .. }, true) = (&flash.effect, true) else { panic!() };
        let got = out.fx.events.iter().find(|e| e.name == "flash" && (e.t - flash.t).abs() < 1e-4).unwrap();
        assert!(matches!(&got.kind, FxKind::Flash { dur: d2, alpha: a2, .. } if d2 == dur && a2 == alpha));
        // an RGB split keeps its size under the renderer's name for it
        let split = d.events.iter().find(|e| e.effect.kind() == "rgb_split").unwrap();
        let Effect::RgbSplit { frac, decay } = &split.effect else { panic!() };
        let got = out.fx.events.iter().find(|e| e.name == "rgb_split" && (e.t - split.t).abs() < 1e-4).unwrap();
        assert!(matches!(&got.kind, FxKind::RgbSplit { px, decay: dc } if px == frac && dc == decay));
        // sorted by time
        assert!(out.fx.events.windows(2).all(|w| w[0].t <= w[1].t));
        // the counts in the report match
        assert_eq!(out.report.events.values().sum::<usize>(), out.fx.events.len());
    }

    #[test]
    fn an_impact_frame_lasts_the_reference_frame_count_at_the_output_rate() {
        let d = dna();
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        let hit = out.fx.events.iter().find(|e| e.name == "impact_frame").unwrap();
        let FxKind::ImpactFrame { dur } = hit.kind else { panic!() };
        // two frames at 30 fps: frames 0 and 1 are inside, frame 2 is not
        assert!(dur > 1.0 / 30.0 && dur < 2.0 / 30.0, "{dur}");
    }

    #[test]
    fn the_grade_is_one_section_over_the_whole_edit() {
        let d = dna();
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        assert_eq!(out.fx.sections.len(), 1);
        let s = &out.fx.sections[0];
        assert_eq!((s.start, s.end), (0.0, out.timeline.duration_sec));
        assert_eq!(s.grade.saturation, d.grade.params.saturation);
        assert_eq!(s.grade.crush, d.grade.params.crush);
        assert_eq!(s.grade.shadow_tint, d.grade.params.shadow_tint);
        let mut plain = d.clone();
        plain.grade.graded = false;
        assert!(run(&plain, &brief(&[], BrandBrief::None), None, None, None).unwrap().fx.sections.is_empty());
    }

    #[test]
    fn the_users_words_go_in_the_references_text_slots() {
        let d = dna();
        let out = run(&d, &brief(&["Never again", "Back for more"], BrandBrief::None), None, None, None).unwrap();
        assert_eq!(out.fx.text_layers.len(), 2);
        let first = &out.fx.text_layers[0];
        assert_eq!(first.text, "Never again");
        assert!((first.start_sec - 2.833).abs() < 1e-9);
        assert!(first.size_frac > 0.05);
        // the reference's own words never appear
        let all = serde_json::to_string(&out.fx).unwrap().to_lowercase();
        assert!(!all.contains("no mercy") && !all.contains("he is back"));
    }

    #[test]
    fn missing_lines_and_spare_lines_are_reported() {
        let d = dna();
        let few = run(&d, &brief(&["Only one"], BrandBrief::None), None, None, None).unwrap();
        assert_eq!(few.report.text_layers, 1);
        assert!(few.report.text_layers_unfilled >= 1);
        assert!(few.report.notes.iter().any(|n| n.contains("left out")), "{:?}", few.report.notes);
        let many = run(&d, &brief(&["a1", "b2", "c3", "d4", "e5", "f6", "g7", "h8", "i9"], BrandBrief::None), None, None, None).unwrap();
        assert!(many.report.notes.iter().any(|n| n.contains("no layer to sit in")), "{:?}", many.report.notes);
    }

    #[test]
    fn no_text_brief_means_no_text() {
        let out = run(&dna(), &brief(&[], BrandBrief::None), None, None, None).unwrap();
        assert!(out.fx.text_layers.is_empty());
        assert!(out.report.notes.iter().any(|n| n.contains("no text")), "{:?}", out.report.notes);
    }

    #[test]
    fn the_references_watermark_is_dropped_and_the_users_goes_in_its_place() {
        let d = dna();
        let none = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        assert!(none.fx.brand.is_none());
        assert_eq!(none.report.branding_stripped, 1);
        assert!(!serde_json::to_string(&none.fx).unwrap().to_lowercase().contains("editking"));
        let mine = run(&d, &brief(&[], BrandBrief::Handle { handle: "maya.cuts".into() }), None, None, None).unwrap();
        let b = mine.fx.brand.as_ref().unwrap();
        assert_eq!(b.text.as_deref(), Some("@maya.cuts"));
        assert_eq!(b.anchor, "bottom_right", "same corner as the reference's mark");
    }

    #[test]
    fn the_brand_file_is_used_when_the_brief_asks_for_it() {
        let d = dna();
        let file = BrandFile { text: Some("@maya".into()), anchor: Some("top_left".into()), ..Default::default() };
        let out = run(&d, &brief(&[], BrandBrief::BrandFile), Some(&file), None, None).unwrap();
        assert_eq!(out.fx.brand.as_ref().unwrap().anchor, "top_left");
        let err = run(&d, &brief(&[], BrandBrief::BrandFile), None, None, None).err().unwrap();
        assert!(err.contains("brand.json"), "{err}");
    }

    #[test]
    fn repeating_the_creators_handle_stops_the_compile() {
        let d = dna();
        let err = run(&d, &brief(&[], BrandBrief::Handle { handle: "editking".into() }), None, None, None).err().unwrap();
        assert!(err.contains("handle"), "{err}");
        let err = run(&d, &brief(&["Follow @EditKing now"], BrandBrief::None), None, None, None).err().unwrap();
        assert!(err.contains("handle"), "{err}");
    }

    #[test]
    fn a_shot_without_a_clip_is_covered_by_the_clip_before_it() {
        let d = dna();
        let (p, s) = (pool(), sources());
        let mut c = cast_all(&d, &p);
        c.assignments[3].window = None;
        c.assignments[3].window_id = None;
        let out = compile(&CompileInput { dna: &d, cast: &c, pool: &p, sources: &s, brief: &brief(&[], BrandBrief::None), brand_file: None, soundtrack: None, name: "x", target_sec: None }).unwrap();
        let v1 = &out.timeline.video_tracks[0].clips;
        assert_eq!(v1.len(), d.shots.len() - 1);
        assert_eq!(out.report.held_shots, vec![3]);
        assert!((v1[2].end_sec - d.shots[3].end_sec).abs() < 1e-4, "clip 3 runs through shot 3");
        assert_eq!(out.fx.cuts.len(), v1.len() - 1);
        assert!(out.report.notes.iter().any(|n| n.contains("no clip that fit")));
    }

    #[test]
    fn when_the_first_shot_has_no_clip_the_next_clip_starts_at_zero() {
        let d = dna();
        let (p, s) = (pool(), sources());
        let mut c = cast_all(&d, &p);
        c.assignments[0].window = None;
        let out = compile(&CompileInput { dna: &d, cast: &c, pool: &p, sources: &s, brief: &brief(&[], BrandBrief::None), brand_file: None, soundtrack: None, name: "x", target_sec: None }).unwrap();
        assert_eq!(out.timeline.video_tracks[0].clips[0].start_sec, 0.0);
    }

    #[test]
    fn with_no_clips_at_all_the_compile_says_so() {
        let d = dna();
        let (p, s) = (pool(), sources());
        let c = CastResult { assignments: vec![], unfilled: vec![], mean_score: 0.0, notes: vec![] };
        let err = compile(&CompileInput { dna: &d, cast: &c, pool: &p, sources: &s, brief: &brief(&[], BrandBrief::None), brand_file: None, soundtrack: None, name: "x", target_sec: None }).err().unwrap();
        assert!(err.contains("No slot"), "{err}");
    }

    #[test]
    fn a_window_from_an_unknown_source_is_an_error() {
        let d = dna();
        let p = pool();
        let c = cast_all(&d, &p);
        let err = compile(&CompileInput { dna: &d, cast: &c, pool: &p, sources: &[], brief: &brief(&[], BrandBrief::None), brand_file: None, soundtrack: None, name: "x", target_sec: None }).err().unwrap();
        assert!(err.contains("not in the sources"), "{err}");
    }

    #[test]
    fn a_shorter_target_ends_on_a_cut_and_drops_the_later_effects() {
        let d = dna();
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, Some(8.0)).unwrap();
        let end = out.timeline.duration_sec;
        assert!(d.cut_times_sec().iter().any(|c| (c - end).abs() < 1e-3) || (end - 20.0).abs() < 1e-3, "{end}");
        assert!(end >= 7.0 && end <= 9.0, "{end}");
        assert!(out.fx.events.iter().all(|e| e.t < end));
        assert!(out.report.events_dropped > 0);
        assert!(out.fx.sections[0].end == end);
    }

    #[test]
    fn a_slowed_clip_reads_more_source_and_a_clip_past_its_file_is_pulled_back() {
        let d = dna();
        let (p, s) = (pool(), sources());
        let mut c = cast_all(&d, &p);
        c.assignments[1].speed = 0.5;
        // the window starts 3 s before the end of a 60 s file but the shot needs 1.3 s of it
        c.assignments[2].source_in_sec = 59.5;
        let out = compile(&CompileInput { dna: &d, cast: &c, pool: &p, sources: &s, brief: &brief(&[], BrandBrief::None), brand_file: None, soundtrack: None, name: "x", target_sec: None }).unwrap();
        let v1 = &out.timeline.video_tracks[0].clips;
        assert!((v1[1].source_out_sec - v1[1].source_in_sec - 0.65).abs() < 1e-3, "1.3 s at half speed reads 0.65 s");
        assert_eq!(v1[1].speed, 0.5);
        assert!(v1[2].source_out_sec <= 60.0 + 1e-9, "{}", v1[2].source_out_sec);
        assert!(v1[2].source_in_sec < 59.5);
    }

    #[test]
    fn a_speed_ramp_of_the_reference_is_kept_with_the_chosen_mean_speed() {
        let mut d = dna();
        d.shots[1].speed = json!({"mean": 1.0, "knots": [[0.0, 0.5], [0.5, 2.0], [1.0, 0.5]]});
        let out = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        let fx = &out.fx.clips["v1-02"];
        assert!(fx.ramp);
        let knots = fx.ramp_knots.as_ref().unwrap();
        assert_eq!(knots.len(), 3);
        assert!(knots[1][1] > knots[0][1] * 3.0);
        let clip = &out.timeline.video_tracks[0].clips[1];
        let mean = knots_mean(&knots.iter().map(|k| (k[0], k[1])).collect::<Vec<_>>());
        assert!((clip.speed - mean).abs() < 1e-3);
        assert!(!out.fx.clips["v1-01"].ramp);
    }

    #[test]
    fn the_soundtrack_becomes_the_music_clip() {
        let d = dna();
        let st = SoundtrackFile { path: "/job/soundtrack.wav".into(), duration_sec: 20.0 };
        let out = run(&d, &brief(&[], BrandBrief::None), None, Some(&st), None).unwrap();
        let a1 = &out.timeline.audio_tracks[0].clips[0];
        assert_eq!(a1.asset_id, "asset-soundtrack");
        assert_eq!(a1.end_sec, out.timeline.duration_sec);
        assert!(out.timeline.assets.iter().any(|a| a.id == "asset-soundtrack" && a.media_type == MediaType::Audio));
        let none = run(&d, &brief(&[], BrandBrief::None), None, None, None).unwrap();
        assert!(none.timeline.audio_tracks.is_empty());
    }

    #[test]
    fn the_timeline_is_marked_v2_and_the_spec_reads_back() {
        let out = run(&dna(), &brief(&["Hi", "There"], BrandBrief::Handle { handle: "maya".into() }), None, None, None).unwrap();
        assert_eq!(super::super::ir::ir_version(&out.timeline), 2);
        let back = FxSpec::from_timeline(&out.timeline).expect("spec");
        assert_eq!(back, out.fx);
        let mut old = out.timeline.clone();
        old.metadata.remove("ir_version");
        assert!(FxSpec::from_timeline(&old).is_none());
    }

    #[test]
    fn the_same_inputs_compile_to_the_same_timeline() {
        let d = dna();
        let b = brief(&["Never again", "Back"], BrandBrief::Handle { handle: "maya".into() });
        // compared as JSON values because the timeline's metadata is a hash map with no fixed key order
        let a = serde_json::to_value(&run(&d, &b, None, None, None).unwrap().timeline).unwrap();
        let c = serde_json::to_value(&run(&d, &b, None, None, None).unwrap().timeline).unwrap();
        assert_eq!(a, c);
        let fx_a = serde_json::to_string(&run(&d, &b, None, None, None).unwrap().fx).unwrap();
        let fx_c = serde_json::to_string(&run(&d, &b, None, None, None).unwrap().fx).unwrap();
        assert_eq!(fx_a, fx_c, "the effect spec has fixed key order and is identical byte for byte");
    }

    /// The compiled spec for the slate reference, stored so a change to the compiler shows up as a diff.
    /// Regenerate with `UPDATE_GOLDEN=1 cargo test golden`.
    #[test]
    fn golden_spec_for_the_slate_reference() {
        let d = dna();
        let b = brief(&["Never again", "Back for more"], BrandBrief::Handle { handle: "maya.cuts".into() });
        let out = run(&d, &b, None, None, None).unwrap();
        let got = serde_json::to_string_pretty(&out.fx).unwrap() + "\n";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dna/fixtures/slate30.compiled.fx.json");
        if std::env::var("UPDATE_GOLDEN").is_ok() {
            std::fs::write(&path, &got).unwrap();
        }
        let want = std::fs::read_to_string(&path).expect("golden file; run with UPDATE_GOLDEN=1 to create it");
        assert_eq!(got, want, "the compiled spec changed. If that is intended, rerun with UPDATE_GOLDEN=1");
    }
}
