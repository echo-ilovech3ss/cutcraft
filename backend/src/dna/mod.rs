//! Edit DNA v1: how a reference reel was cut, measured at its native frame rate.
//!
//! The deconstructor (`backend/scripts/deconstruct/`) writes the document and validates it against
//! `docs/edit-dna.schema.json`. This module is the Rust side: typed structs, semantic checks the schema
//! cannot express (shots tile the reel, timing agrees with the frame number, parameters are in range) and
//! the derived values the compiler and the originality guard need.
//!
//! Nothing here reads the reference footage. The DNA holds measurements only. Words found in text layers
//! and branding are kept so the compiler can tell content from branding.

pub mod brand;
pub mod breakdown;
pub mod compile;
#[cfg(test)]
mod e2e;
pub mod fidelity;
pub mod ir;
pub mod pipeline;
pub mod runner;
pub mod soundtrack;
pub mod stage;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub const DNA_VERSION: &str = "1";
pub const SCHEMA_JSON: &str = include_str!("../../../docs/edit-dna.schema.json");

/// Largest effect parameter values the schema allows. The semantic check repeats them so a hand-edited
/// document cannot push the renderer outside the ranges it was built for.
const MAX_FPS: f64 = 240.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditDna {
    pub dna_version: String,
    #[serde(default)]
    pub generator: Option<Generator>,
    pub source: Source,
    #[serde(default)]
    pub cut_stats: Option<CutStats>,
    pub shots: Vec<Shot>,
    pub events: Vec<Event>,
    #[serde(default)]
    pub text_layers: Vec<TextLayer>,
    #[serde(default)]
    pub overlays: Vec<Overlay>,
    #[serde(default)]
    pub branding: Vec<BrandingItem>,
    pub grade: Grade,
    #[serde(default)]
    pub letterbox: Letterbox,
    #[serde(default)]
    pub audio: Value,
    #[serde(default)]
    pub unmatched: Vec<Unmatched>,
    #[serde(default)]
    pub analysis: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Generator {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub analysis_width: Option<u32>,
    #[serde(default)]
    pub aspect: String,
    pub duration_sec: f64,
    pub frame_count: u32,
    #[serde(default)]
    pub vfr: bool,
    #[serde(default)]
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CutStats {
    pub shot_count: usize,
    pub cuts_per_sec: f64,
    pub mean_shot_sec: f64,
    pub median_shot_sec: f64,
    pub shortest_shot_sec: f64,
    pub longest_shot_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    Start,
    Cut,
    Dissolve,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShotMotion {
    #[serde(default)]
    pub drift_x_per_sec: f64,
    #[serde(default)]
    pub drift_y_per_sec: f64,
    #[serde(default)]
    pub zoom_per_sec: f64,
    #[serde(default)]
    pub energy: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShotLabels {
    #[serde(default = "unknown")]
    pub size: String,
    #[serde(default = "unknown")]
    pub subject: String,
    #[serde(default = "unknown")]
    pub action: String,
    #[serde(default = "unknown")]
    pub emotion: String,
}

fn unknown() -> String {
    "unknown".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shot {
    pub index: usize,
    pub start_frame: u32,
    pub end_frame: u32,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default = "default_transition")]
    pub transition_in: Transition,
    #[serde(default)]
    pub dissolve_frames: Option<u32>,
    #[serde(default)]
    pub motion: ShotMotion,
    #[serde(default)]
    pub speed: Value,
    #[serde(default)]
    pub labels: ShotLabels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_breakdown: Option<breakdown::ShotLayerBreakdown>,
    #[serde(default)]
    pub reject: bool,
}

fn default_transition() -> Transition {
    Transition::Cut
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FlashColor {
    White,
    Black,
}

/// One effect with its fitted parameters. The tag is the schema's `type`, the content is `params`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "params", rename_all = "snake_case")]
pub enum Effect {
    ZoomPunch { scale: f64, decay: f64 },
    Shake { amp: f64, hz: f64, decay: f64, rot_deg: f64 },
    Flash { color: FlashColor, dur: f64, alpha: f64 },
    RgbSplit { frac: f64, decay: f64 },
    ImpactFrame { frames: f64 },
    Flicker { hz: f64, alpha: f64, dur: f64 },
    Letterbox {
        frac: f64,
        #[serde(rename = "in")]
        in_sec: f64,
        until: f64,
    },
    BlurIn { dur: f64, radius: f64 },
    Glow { amount: f64, decay: f64 },
    FilmBurn { dur: f64, alpha: f64 },
    ShapeLayerBurst { dur: f64, count: u32, color: String, alpha: f64 },
    TextBehindSubject { text: String, dur: f64, color: String, size_frac: f64, y_frac: f64 },
    SubtitleCaptions { text: String, dur: f64, color: String, bg_alpha: f64, y_frac: f64 },
    ShatterParticleBurst { dur: f64, count: u32, color: String, alpha: f64 },
    FlashZoomBlur { dur: f64, strength: f64, flash_alpha: f64 },
    DuotoneGrade { dur: f64, shadow_color: String, highlight_color: String, mix: f64 },
    Text3dExtruded { text: String, dur: f64, color: String, extrude_color: String, depth: f64, behind_subject: bool },
    GraffitiStickerOverlay { text: String, dur: f64, color: String, x_frac: f64, y_frac: f64, rot_deg: f64 },
    DirectionalBlurWhip { dur: f64, angle_deg: f64, strength: f64 },
    Camera3dFlythrough { text: String, dur: f64, tilt_deg: f64, zoom_end: f64, color: String },
    LightStreakFlare { dur: f64, color: String, angle_deg: f64, alpha: f64 },
    ZoomBlurPush { dur: f64, strength: f64, flash_alpha: f64 },
    NeonWriteOnStroke { dur: f64, color: String, thickness: f64, pattern: String },
    MaskedTextGlowStroke { text: String, dur: f64, color: String, size_frac: f64, y_frac: f64 },
    MotionTrackedDoodle { dur: f64, color: String, style: String, alpha: f64 },
    LumaMatteFlash { dur: f64, bg_color: String, fg_color: String, alpha: f64 },
    RotoscopeCutout { dur: f64, bg_color: String, outline_color: String, outline_px: f64 },
    Text3dPlaneBurst { text: String, dur: f64, color: String, burst_color: String, tilt_deg: f64 },
}

impl Effect {
    pub fn kind(&self) -> &'static str {
        match self {
            Effect::ZoomPunch { .. } => "zoom_punch",
            Effect::Shake { .. } => "shake",
            Effect::Flash { .. } => "flash",
            Effect::RgbSplit { .. } => "rgb_split",
            Effect::ImpactFrame { .. } => "impact_frame",
            Effect::Flicker { .. } => "flicker",
            Effect::Letterbox { .. } => "letterbox",
            Effect::BlurIn { .. } => "blur_in",
            Effect::Glow { .. } => "glow",
            Effect::FilmBurn { .. } => "film_burn",
            Effect::ShapeLayerBurst { .. } => "shape_layer_burst",
            Effect::TextBehindSubject { .. } => "text_behind_subject",
            Effect::SubtitleCaptions { .. } => "subtitle_captions",
            Effect::ShatterParticleBurst { .. } => "shatter_particle_burst",
            Effect::FlashZoomBlur { .. } => "flash_zoom_blur",
            Effect::DuotoneGrade { .. } => "duotone_grade",
            Effect::Text3dExtruded { .. } => "text_3d_extruded",
            Effect::GraffitiStickerOverlay { .. } => "graffiti_sticker_overlay",
            Effect::DirectionalBlurWhip { .. } => "directional_blur_whip",
            Effect::Camera3dFlythrough { .. } => "camera_3d_flythrough",
            Effect::LightStreakFlare { .. } => "light_streak_flare",
            Effect::ZoomBlurPush { .. } => "zoom_blur_push",
            Effect::NeonWriteOnStroke { .. } => "neon_write_on_stroke",
            Effect::MaskedTextGlowStroke { .. } => "masked_text_glow_stroke",
            Effect::MotionTrackedDoodle { .. } => "motion_tracked_doodle",
            Effect::LumaMatteFlash { .. } => "luma_matte_flash",
            Effect::RotoscopeCutout { .. } => "rotoscope_cutout",
            Effect::Text3dPlaneBurst { .. } => "text_3d_plane_burst",
        }
    }

    /// Parameter ranges as the schema states them. Returns the first violation.
    fn check(&self) -> Result<(), String> {
        fn within(name: &str, v: f64, lo: f64, hi: f64) -> Result<(), String> {
            if v.is_finite() && v >= lo && v <= hi {
                Ok(())
            } else {
                Err(format!("{name} = {v} is outside {lo}..{hi}"))
            }
        }
        match self {
            Effect::ZoomPunch { scale, decay } => {
                within("scale", *scale, 1.0, 2.0)?;
                within("decay", *decay, 0.03, 2.0)
            }
            Effect::Shake { amp, hz, decay, rot_deg } => {
                within("amp", *amp, 0.002, 0.12)?;
                within("hz", *hz, 1.0, 40.0)?;
                within("decay", *decay, 0.03, 2.0)?;
                within("rot_deg", *rot_deg, 0.0, 8.0)
            }
            Effect::Flash { dur, alpha, .. } => {
                within("dur", *dur, 0.01, 1.0)?;
                within("alpha", *alpha, 0.03, 1.0)
            }
            Effect::RgbSplit { frac, decay } => {
                within("frac", *frac, 0.002, 0.08)?;
                within("decay", *decay, 0.02, 1.5)
            }
            Effect::ImpactFrame { frames } => within("frames", *frames, 1.0, 6.0),
            Effect::Flicker { hz, alpha, dur } => {
                within("hz", *hz, 2.0, 60.0)?;
                within("alpha", *alpha, 0.05, 0.95)?;
                within("dur", *dur, 0.1, 5.0)
            }
            Effect::Letterbox { frac, in_sec, until } => {
                within("frac", *frac, 0.01, 0.45)?;
                within("in", *in_sec, 0.02, 1.0)?;
                within("until", *until, 0.0, 1.0e6)
            }
            Effect::BlurIn { dur, radius } => {
                within("dur", *dur, 0.05, 1.0)?;
                within("radius", *radius, 0.002, 0.1)
            }
            Effect::Glow { amount, decay } => {
                within("amount", *amount, 0.05, 1.5)?;
                within("decay", *decay, 0.05, 2.0)
            }
            Effect::FilmBurn { dur, alpha } => {
                within("dur", *dur, 0.1, 3.0)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::ShapeLayerBurst { dur, count, alpha, .. } => {
                within("dur", *dur, 0.05, 2.0)?;
                within("count", *count as f64, 3.0, 64.0)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::TextBehindSubject { dur, size_frac, y_frac, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("size_frac", *size_frac, 0.04, 0.35)?;
                within("y_frac", *y_frac, 0.05, 0.95)
            }
            Effect::SubtitleCaptions { dur, bg_alpha, y_frac, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("bg_alpha", *bg_alpha, 0.0, 1.0)?;
                within("y_frac", *y_frac, 0.5, 0.96)
            }
            Effect::ShatterParticleBurst { dur, count, alpha, .. } => {
                within("dur", *dur, 0.05, 2.5)?;
                within("count", *count as f64, 4.0, 120.0)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::FlashZoomBlur { dur, strength, flash_alpha } => {
                within("dur", *dur, 0.05, 1.5)?;
                within("strength", *strength, 0.05, 1.0)?;
                within("flash_alpha", *flash_alpha, 0.05, 1.0)
            }
            Effect::DuotoneGrade { dur, mix, .. } => {
                within("dur", *dur, 0.05, 30.0)?;
                within("mix", *mix, 0.05, 1.0)
            }
            Effect::Text3dExtruded { dur, depth, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("depth", *depth, 0.005, 0.08)
            }
            Effect::GraffitiStickerOverlay { dur, x_frac, y_frac, rot_deg, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("x_frac", *x_frac, 0.0, 1.0)?;
                within("y_frac", *y_frac, 0.0, 1.0)?;
                within("rot_deg", *rot_deg, -45.0, 45.0)
            }
            Effect::DirectionalBlurWhip { dur, angle_deg, strength } => {
                within("dur", *dur, 0.05, 1.5)?;
                within("angle_deg", *angle_deg, -180.0, 180.0)?;
                within("strength", *strength, 0.01, 0.15)
            }
            Effect::Camera3dFlythrough { dur, tilt_deg, zoom_end, .. } => {
                within("dur", *dur, 0.1, 5.0)?;
                within("tilt_deg", *tilt_deg, -45.0, 45.0)?;
                within("zoom_end", *zoom_end, 1.05, 3.5)
            }
            Effect::LightStreakFlare { dur, angle_deg, alpha, .. } => {
                within("dur", *dur, 0.05, 2.5)?;
                within("angle_deg", *angle_deg, -90.0, 90.0)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::ZoomBlurPush { dur, strength, flash_alpha } => {
                within("dur", *dur, 0.05, 1.5)?;
                within("strength", *strength, 0.05, 1.0)?;
                within("flash_alpha", *flash_alpha, 0.0, 1.0)
            }
            Effect::NeonWriteOnStroke { dur, thickness, .. } => {
                within("dur", *dur, 0.1, 5.0)?;
                within("thickness", *thickness, 0.003, 0.04)
            }
            Effect::MaskedTextGlowStroke { dur, size_frac, y_frac, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("size_frac", *size_frac, 0.04, 0.35)?;
                within("y_frac", *y_frac, 0.05, 0.95)
            }
            Effect::MotionTrackedDoodle { dur, alpha, .. } => {
                within("dur", *dur, 0.1, 10.0)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::LumaMatteFlash { dur, alpha, .. } => {
                within("dur", *dur, 0.05, 1.5)?;
                within("alpha", *alpha, 0.05, 1.0)
            }
            Effect::RotoscopeCutout { dur, outline_px, .. } => {
                within("dur", *dur, 0.1, 15.0)?;
                within("outline_px", *outline_px, 0.0, 0.02)
            }
            Effect::Text3dPlaneBurst { dur, tilt_deg, .. } => {
                within("dur", *dur, 0.1, 5.0)?;
                within("tilt_deg", *tilt_deg, -45.0, 45.0)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Fit {
    #[serde(default)]
    pub r2: f64,
    #[serde(default)]
    pub onset_inferred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    #[serde(flatten)]
    pub effect: Effect,
    /// First affected frame.
    pub frame: u32,
    /// Start in seconds. Equals `frame / fps` less a sub-frame offset.
    pub t: f64,
    #[serde(default)]
    pub shot: Option<usize>,
    #[serde(default)]
    pub on_cut: bool,
    #[serde(default)]
    pub fit: Option<Fit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextLayer {
    #[serde(default)]
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(rename = "box")]
    pub box_: [f64; 4],
    #[serde(default)]
    pub anchor: String,
    #[serde(default)]
    pub size_frac: f64,
    #[serde(default = "unknown")]
    pub font_class: String,
    #[serde(default = "unknown")]
    pub animation: String,
    #[serde(default)]
    pub persistent: bool,
    #[serde(default)]
    pub branding: bool,
    #[serde(default)]
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overlay {
    #[serde(rename = "box")]
    pub box_: [f64; 4],
    #[serde(default)]
    pub area_frac: f64,
    #[serde(default)]
    pub persistence: f64,
    #[serde(default)]
    pub shots_covered: u32,
    #[serde(default)]
    pub anchor: String,
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub ocr_conf: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrandingItem {
    pub source: String,
    #[serde(rename = "box")]
    pub box_: [f64; 4],
    #[serde(default)]
    pub anchor: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub handles: Vec<String>,
    #[serde(default)]
    pub persistence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GradeParams {
    #[serde(default)]
    pub contrast: f64,
    #[serde(default)]
    pub crush: f64,
    #[serde(default)]
    pub lift: f64,
    #[serde(default = "one")]
    pub saturation: f64,
    #[serde(default)]
    pub shadow_tint: Option<[f64; 3]>,
    #[serde(default)]
    pub highlight_tint: Option<[f64; 3]>,
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GradeFit {
    #[serde(default)]
    pub residual: f64,
    #[serde(default)]
    pub neutral: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub frames_used: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LutRef {
    pub file: String,
    pub size: u32,
    #[serde(default)]
    pub baked_from: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grade {
    pub graded: bool,
    pub params: GradeParams,
    #[serde(default)]
    pub fit: GradeFit,
    #[serde(default)]
    pub stats: Value,
    #[serde(default)]
    pub lut: Option<LutRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StaticBars {
    pub frac: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Letterbox {
    #[serde(default, rename = "static")]
    pub static_bars: Option<StaticBars>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Unmatched {
    pub kind: String,
    pub frame: u32,
    #[serde(default)]
    pub t: f64,
    #[serde(default)]
    pub strength: f64,
    #[serde(default)]
    pub reason: String,
}

/// Counts for the reference card and the brief. Small on purpose.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DnaSummary {
    pub dna_version: String,
    pub fps: f64,
    pub shots: usize,
    pub events: BTreeMap<String, usize>,
    pub graded: bool,
    pub grade_confidence: String,
    pub text_layers: usize,
    pub branding: usize,
    pub unmatched: usize,
}

impl EditDna {
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let dna: EditDna = serde_json::from_str(raw).map_err(|e| format!("Edit DNA does not parse: {e}"))?;
        let problems = dna.validate();
        if problems.is_empty() {
            Ok(dna)
        } else {
            Err(format!("Edit DNA is not valid: {}", problems.join("; ")))
        }
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::from_json(&raw)
    }

    /// Checks the schema cannot express. Empty means valid.
    pub fn validate(&self) -> Vec<String> {
        let mut bad: Vec<String> = Vec::new();
        if self.dna_version != DNA_VERSION {
            bad.push(format!("dna_version {:?} is not {:?}", self.dna_version, DNA_VERSION));
        }
        let fps = self.source.fps;
        if !(fps > 0.0 && fps <= MAX_FPS) {
            bad.push(format!("source.fps {fps} is outside 0..{MAX_FPS}"));
            return bad;
        }
        if self.source.frame_count == 0 {
            bad.push("source.frame_count is 0".into());
            return bad;
        }
        if self.shots.is_empty() {
            bad.push("there are no shots".into());
            return bad;
        }
        let eps = 1.5 / fps;
        let mut expect = 0u32;
        for (i, s) in self.shots.iter().enumerate() {
            if s.index != i {
                bad.push(format!("shot {i} has index {}", s.index));
            }
            if s.start_frame != expect {
                bad.push(format!("shot {i} starts at frame {} but the previous shot ended at {expect}", s.start_frame));
            }
            if s.end_frame <= s.start_frame {
                bad.push(format!("shot {i} is empty"));
            }
            if (s.start_sec - s.start_frame as f64 / fps).abs() > eps {
                bad.push(format!("shot {i} start_sec {} disagrees with frame {}", s.start_sec, s.start_frame));
            }
            if i == 0 && s.transition_in != Transition::Start {
                bad.push("the first shot must have transition_in \"start\"".into());
            }
            if i > 0 && s.transition_in == Transition::Start {
                bad.push(format!("shot {i} claims to be the start of the reel"));
            }
            if let Some(lb) = &s.layer_breakdown {
                if lb.shot_index != s.index {
                    bad.push(format!("shot {i} layer_breakdown shot_index {} disagrees", lb.shot_index));
                }
                bad.extend(breakdown::validate_shot_breakdown(lb, Some(fps)));
            }
            expect = s.end_frame;
        }
        if expect != self.source.frame_count {
            bad.push(format!("shots end at frame {expect} but the reel has {} frames", self.source.frame_count));
        }
        let mut ids = HashSet::new();
        for e in &self.events {
            if !ids.insert(e.id.as_str()) {
                bad.push(format!("duplicate event id {}", e.id));
            }
            if e.frame >= self.source.frame_count {
                bad.push(format!("event {} is at frame {} past the end", e.id, e.frame));
            }
            // `t` is stored with 5 decimals. A flash may start up to one frame before its first affected frame.
            if e.t > e.frame as f64 / fps + 1e-4 || e.frame as f64 / fps - e.t > 1.0 / fps + 1e-4 {
                bad.push(format!("event {} t {} disagrees with frame {}", e.id, e.t, e.frame));
            }
            if let Err(why) = e.effect.check() {
                bad.push(format!("event {} ({}): {}", e.id, e.effect.kind(), why));
            }
            if let Some(si) = e.shot {
                if si >= self.shots.len() {
                    bad.push(format!("event {} names shot {si}, which does not exist", e.id));
                }
            }
        }
        for l in &self.text_layers {
            if l.end_sec < l.start_sec {
                bad.push(format!("text layer {:?} ends before it starts", l.text));
            }
        }
        bad
    }

    // ---------------------------------------------------------------- derived values
    /// First frame of every shot after the first, the cut grid of the reference.
    pub fn cut_frames(&self) -> Vec<u32> {
        self.shots.iter().skip(1).map(|s| s.start_frame).collect()
    }

    pub fn cut_times_sec(&self) -> Vec<f64> {
        self.cut_frames().into_iter().map(|f| f as f64 / self.source.fps).collect()
    }

    pub fn shot_durations_sec(&self) -> Vec<f64> {
        self.shots.iter().map(|s| (s.end_frame - s.start_frame) as f64 / self.source.fps).collect()
    }

    pub fn events_in_shot(&self, shot: usize) -> Vec<&Event> {
        self.events.iter().filter(|e| e.shot == Some(shot)).collect()
    }

    pub fn events_of<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Event> + 'a {
        self.events.iter().filter(move |e| e.effect.kind() == kind)
    }

    /// Handles and names that identify the reference's creator, lower case. The originality guard rejects
    /// any output that contains them. Both the text as read and the spelling without a misread "@" are kept.
    pub fn branding_handles(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut push = |s: &str| {
            let n: String = s.trim().trim_start_matches(['@', '＠']).to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.').collect();
            if n.len() >= 3 && !out.contains(&n) {
                out.push(n);
            }
        };
        for b in &self.branding {
            for h in &b.handles {
                push(h);
            }
            if b.handles.is_empty() {
                if let Some(t) = &b.text {
                    push(t);
                }
            }
        }
        out
    }

    /// Shots the Director or the user marked as credits, logos or title cards.
    pub fn rejected_shots(&self) -> Vec<usize> {
        self.shots.iter().filter(|s| s.reject).map(|s| s.index).collect()
    }

    pub fn summary(&self) -> DnaSummary {
        let mut events: BTreeMap<String, usize> = BTreeMap::new();
        for e in &self.events {
            *events.entry(e.effect.kind().to_string()).or_default() += 1;
        }
        DnaSummary {
            dna_version: self.dna_version.clone(),
            fps: self.source.fps,
            shots: self.shots.len(),
            events,
            graded: self.grade.graded,
            grade_confidence: self.grade.fit.confidence.clone(),
            text_layers: self.text_layers.iter().filter(|l| !l.branding).count(),
            branding: self.branding.len(),
            unmatched: self.unmatched.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("fixtures/slate30.dna.json");

    fn fixture() -> EditDna {
        EditDna::from_json(FIXTURE).expect("fixture is valid")
    }

    #[test]
    fn fixture_parses_and_validates() {
        let d = fixture();
        assert_eq!(d.dna_version, "1");
        assert_eq!(d.source.fps, 30.0);
        assert_eq!(d.shots.len(), 14);
        assert!(d.validate().is_empty());
    }

    #[test]
    fn cut_grid_comes_from_shot_starts() {
        let d = fixture();
        assert_eq!(d.cut_frames(), vec![45, 84, 120, 156, 192, 228, 264, 300, 336, 372, 420, 468, 516]);
        let t = d.cut_times_sec();
        assert!((t[0] - 1.5).abs() < 1e-9);
        assert!((d.shot_durations_sec().iter().sum::<f64>() - d.source.frame_count as f64 / 30.0).abs() < 1e-6);
    }

    #[test]
    fn events_are_typed() {
        let d = fixture();
        let shake: Vec<_> = d.events_of("shake").collect();
        assert_eq!(shake.len(), 5);
        match &shake[0].effect {
            Effect::Shake { amp, hz, .. } => {
                assert!(*amp > 0.005 && *hz > 4.0);
            }
            other => panic!("expected a shake, got {other:?}"),
        }
        let lb = d.events_of("letterbox").next().expect("letterbox");
        match &lb.effect {
            Effect::Letterbox { frac, in_sec, until } => {
                assert!((*frac - 0.11).abs() < 0.02);
                assert!(*in_sec > 0.05 && *until > 8.0);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn branding_handles_cover_a_misread_at_sign() {
        let d = fixture();
        let h = d.branding_handles();
        assert!(h.contains(&"editking".to_string()), "{h:?}");
    }

    #[test]
    fn captions_are_not_counted_as_branding() {
        let s = fixture().summary();
        assert_eq!(s.text_layers, 2);
        assert!(s.branding >= 1);
        assert_eq!(s.events.get("flash"), Some(&5));
    }

    #[test]
    fn round_trip_keeps_the_effect_tags() {
        let d = fixture();
        let raw = serde_json::to_string(&d).unwrap();
        let v: Value = serde_json::from_str(&raw).unwrap();
        let first = &v["events"][0];
        assert!(first["type"].is_string() && first["params"].is_object());
        let back = EditDna::from_json(&raw).unwrap();
        assert_eq!(back.events.len(), d.events.len());
        assert_eq!(back.events[3].effect, d.events[3].effect);
    }

    #[test]
    fn shots_must_tile_the_reel() {
        let mut d = fixture();
        d.shots[3].start_frame += 2;
        assert!(d.validate().iter().any(|m| m.contains("shot 3 starts at frame")));
        let mut d = fixture();
        d.source.frame_count += 10;
        assert!(d.validate().iter().any(|m| m.contains("shots end at frame")));
    }

    #[test]
    fn out_of_range_parameters_are_rejected() {
        let mut d = fixture();
        let i = d.events.iter().position(|e| matches!(e.effect, Effect::Shake { .. })).unwrap();
        d.events[i].effect = Effect::Shake { amp: 0.5, hz: 6.0, decay: 0.3, rot_deg: 1.0 };
        assert!(d.validate().iter().any(|m| m.contains("amp")));
    }

    #[test]
    fn event_time_must_match_its_frame() {
        let mut d = fixture();
        d.events[0].t += 1.0;
        assert!(d.validate().iter().any(|m| m.contains("disagrees with frame")));
    }

    #[test]
    fn unknown_effect_type_is_a_parse_error() {
        let mut v: Value = serde_json::from_str(FIXTURE).unwrap();
        v["events"][0]["type"] = Value::String("wobble".into());
        assert!(EditDna::from_json(&v.to_string()).is_err());
    }

    #[test]
    fn schema_and_rust_agree_on_effect_types() {
        let schema: Value = serde_json::from_str(SCHEMA_JSON).expect("schema is json");
        let listed: HashSet<String> = schema["$defs"]["event"]["properties"]["type"]["enum"]
            .as_array()
            .expect("enum")
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let rust: HashSet<String> = [
            Effect::ZoomPunch { scale: 1.1, decay: 0.2 },
            Effect::Shake { amp: 0.02, hz: 6.0, decay: 0.3, rot_deg: 1.0 },
            Effect::Flash { color: FlashColor::White, dur: 0.07, alpha: 0.6 },
            Effect::RgbSplit { frac: 0.01, decay: 0.14 },
            Effect::ImpactFrame { frames: 2.0 },
            Effect::Flicker { hz: 15.0, alpha: 0.4, dur: 1.0 },
            Effect::Letterbox { frac: 0.1, in_sec: 0.1, until: 2.0 },
            Effect::BlurIn { dur: 0.2, radius: 0.02 },
            Effect::Glow { amount: 0.5, decay: 0.3 },
            Effect::FilmBurn { dur: 0.5, alpha: 0.5 },
            Effect::ShapeLayerBurst { dur: 0.4, count: 12, color: "#ff2a6d".into(), alpha: 0.85 },
            Effect::TextBehindSubject { text: "DROP".into(), dur: 1.2, color: "#ffffff".into(), size_frac: 0.16, y_frac: 0.42 },
            Effect::SubtitleCaptions { text: "run it back".into(), dur: 1.5, color: "#ffffff".into(), bg_alpha: 0.55, y_frac: 0.86 },
            Effect::ShatterParticleBurst { dur: 0.6, count: 24, color: "#00f0ff".into(), alpha: 0.9 },
            Effect::FlashZoomBlur { dur: 0.35, strength: 0.6, flash_alpha: 0.75 },
            Effect::DuotoneGrade { dur: 2.0, shadow_color: "#09040a".into(), highlight_color: "#ff1e6e".into(), mix: 0.85 },
            Effect::Text3dExtruded { text: "LEVEL UP".into(), dur: 1.4, color: "#ffffff".into(), extrude_color: "#ff1e6e".into(), depth: 0.025, behind_subject: true },
            Effect::GraffitiStickerOverlay { text: "RAW".into(), dur: 1.0, color: "#ffe600".into(), x_frac: 0.22, y_frac: 0.25, rot_deg: -12.0 },
            Effect::DirectionalBlurWhip { dur: 0.25, angle_deg: 0.0, strength: 0.06 },
            Effect::Camera3dFlythrough { text: "ENTER".into(), dur: 1.2, tilt_deg: 18.0, zoom_end: 2.0, color: "#ffffff".into() },
            Effect::LightStreakFlare { dur: 0.5, color: "#00e5ff".into(), angle_deg: -15.0, alpha: 0.85 },
            Effect::ZoomBlurPush { dur: 0.3, strength: 0.7, flash_alpha: 0.65 },
            Effect::NeonWriteOnStroke { dur: 0.9, color: "#39ff14".into(), thickness: 0.012, pattern: "wave".into() },
            Effect::MaskedTextGlowStroke { text: "VIBE".into(), dur: 1.2, color: "#00f0ff".into(), size_frac: 0.18, y_frac: 0.45 },
            Effect::MotionTrackedDoodle { dur: 1.5, color: "#ffea00".into(), style: "eye_glow".into(), alpha: 0.9 },
            Effect::LumaMatteFlash { dur: 0.3, bg_color: "#ffffff".into(), fg_color: "#0b0b0f".into(), alpha: 0.9 },
            Effect::RotoscopeCutout { dur: 1.6, bg_color: "#1b0029".into(), outline_color: "#ff2a6d".into(), outline_px: 0.006 },
            Effect::Text3dPlaneBurst { text: "BOOM".into(), dur: 1.1, color: "#ffffff".into(), burst_color: "#ff2a6d".into(), tilt_deg: -16.0 },
        ]
        .iter()
        .map(|e| e.kind().to_string())
        .collect();
        assert_eq!(listed, rust);
    }

    #[test]
    fn schema_ranges_match_the_semantic_checks() {
        let schema: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
        let shake = &schema["$defs"]["p_shake"]["properties"];
        assert_eq!(shake["amp"]["maximum"].as_f64(), Some(0.12));
        assert_eq!(shake["hz"]["maximum"].as_f64(), Some(40.0));
        let zoom = &schema["$defs"]["p_zoom_punch"]["properties"];
        assert_eq!(zoom["scale"]["maximum"].as_f64(), Some(2.0));
    }
}
