//! TimelineIR v2: the typed effect side of a timeline.
//!
//! `TimelineIR` (models.rs) stays the editing record that the Premiere XML and After Effects exporters read.
//! Version 2 adds a typed `FxSpec` next to it, stored under `metadata["fx"]` with `metadata["ir_version"] = 2`.
//! The renderer (`seamless_engine.py` and `beat_fx.py`) reads exactly this JSON, so a spec that compiles here
//! cannot carry a misspelled effect name or a parameter the renderer does not know.
//!
//! All sizes are fractions of the output width unless a field says otherwise, so a 720p preview and a 1080p
//! final render look the same.

use super::FlashColor;
use crate::models::TimelineIR;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const IR_VERSION: u32 = 2;

/// One effect at one moment. The tag becomes the `type` key that `beat_fx.py` switches on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FxKind {
    ZoomPunch { scale: f64, decay: f64 },
    Shake { amp: f64, hz: f64, decay: f64, rot_deg: f64 },
    Flash { color: FlashColor, dur: f64, alpha: f64 },
    RgbSplit { px: f64, decay: f64 },
    /// `dur` is in seconds. The compiler turns the reference's frame count into seconds at the output rate.
    ImpactFrame { dur: f64 },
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

impl FxKind {
    pub fn name(&self) -> &'static str {
        match self {
            FxKind::ZoomPunch { .. } => "zoom_punch",
            FxKind::Shake { .. } => "shake",
            FxKind::Flash { .. } => "flash",
            FxKind::RgbSplit { .. } => "rgb_split",
            FxKind::ImpactFrame { .. } => "impact_frame",
            FxKind::Flicker { .. } => "flicker",
            FxKind::Letterbox { .. } => "letterbox",
            FxKind::BlurIn { .. } => "blur_in",
            FxKind::Glow { .. } => "glow",
            FxKind::FilmBurn { .. } => "film_burn",
            FxKind::ShapeLayerBurst { .. } => "shape_layer_burst",
            FxKind::TextBehindSubject { .. } => "text_behind_subject",
            FxKind::SubtitleCaptions { .. } => "subtitle_captions",
            FxKind::ShatterParticleBurst { .. } => "shatter_particle_burst",
            FxKind::FlashZoomBlur { .. } => "flash_zoom_blur",
            FxKind::DuotoneGrade { .. } => "duotone_grade",
            FxKind::Text3dExtruded { .. } => "text_3d_extruded",
            FxKind::GraffitiStickerOverlay { .. } => "graffiti_sticker_overlay",
            FxKind::DirectionalBlurWhip { .. } => "directional_blur_whip",
            FxKind::Camera3dFlythrough { .. } => "camera_3d_flythrough",
            FxKind::LightStreakFlare { .. } => "light_streak_flare",
            FxKind::ZoomBlurPush { .. } => "zoom_blur_push",
            FxKind::NeonWriteOnStroke { .. } => "neon_write_on_stroke",
            FxKind::MaskedTextGlowStroke { .. } => "masked_text_glow_stroke",
            FxKind::MotionTrackedDoodle { .. } => "motion_tracked_doodle",
            FxKind::LumaMatteFlash { .. } => "luma_matte_flash",
            FxKind::RotoscopeCutout { .. } => "rotoscope_cutout",
            FxKind::Text3dPlaneBurst { .. } => "text_3d_plane_burst",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxEvent {
    pub t: f64,
    pub name: String,
    #[serde(flatten)]
    pub kind: FxKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxCut {
    pub time_sec: f64,
    /// `cut` or `dissolve`. The reference's transitions are measured as one of those two.
    pub transition: String,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct FxClip {
    pub ramp: bool,
    /// `[u, speed]` pairs across the clip, absolute playback speed. Present when the reference ramped its speed.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ramp_knots: Option<Vec<[f64; 2]>>,
    pub drift: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct FxGrade {
    pub contrast: f64,
    pub crush: f64,
    pub lift: f64,
    pub saturation: f64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub shadow_tint: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub highlight_tint: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxSection {
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub grade: FxGrade,
}

/// A line of the user's text in the reference's text style.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxText {
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    /// `[x, y, width, height]` as fractions of the frame, copied from the reference layer.
    #[serde(rename = "box")]
    pub box_: [f64; 4],
    pub anchor: String,
    /// Line height as a fraction of the frame height.
    pub size_frac: f64,
    pub font_class: String,
    pub animation: String,
}

/// The creator's own mark, drawn after every effect so no flash, shake or grade touches it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxBrand {
    /// `text` or `image`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub image: Option<String>,
    pub anchor: String,
    /// Text height or image height as a fraction of the frame height.
    pub size_frac: f64,
    pub opacity: f64,
    pub margin_frac: f64,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FxSpec {
    pub mode: String,
    pub style: String,
    pub framing: String,
    pub animation_level: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub drop_sec: Option<f64>,
    pub beats_sec: Vec<f64>,
    pub cuts: Vec<FxCut>,
    pub clips: BTreeMap<String, FxClip>,
    pub overlays: Vec<serde_json::Value>,
    pub events: Vec<FxEvent>,
    pub sections: Vec<FxSection>,
    pub text_layers: Vec<FxText>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub brand: Option<FxBrand>,
}

impl FxSpec {
    /// The spec stored on a v2 timeline, or `None` for a timeline made by the older planners.
    pub fn from_timeline(tl: &TimelineIR) -> Option<FxSpec> {
        if ir_version(tl) < 2 {
            return None;
        }
        serde_json::from_value(tl.metadata.get("fx")?.clone()).ok()
    }
}

/// 1 for timelines from the older planners, 2 for compiled ones.
pub fn ir_version(tl: &TimelineIR) -> u32 {
    tl.metadata.get("ir_version").and_then(|v| v.as_u64()).map(|v| v as u32).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_serialise_with_the_keys_the_renderer_reads() {
        let e = FxEvent { t: 1.5, name: "shake".into(), kind: FxKind::Shake { amp: 0.02, hz: 6.0, decay: 0.27, rot_deg: 1.2 } };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({"t": 1.5, "name": "shake", "type": "shake", "amp": 0.02, "hz": 6.0, "decay": 0.27, "rot_deg": 1.2}));
        let l = FxEvent { t: 0.0, name: "letterbox".into(), kind: FxKind::Letterbox { frac: 0.11, in_sec: 0.12, until: 5.0 } };
        let v = serde_json::to_value(&l).unwrap();
        assert_eq!(v["in"], json!(0.12));
        assert_eq!(v["until"], json!(5.0));
        let f = FxEvent { t: 2.0, name: "flash".into(), kind: FxKind::Flash { color: FlashColor::Black, dur: 0.07, alpha: 0.6 } };
        assert_eq!(serde_json::to_value(&f).unwrap()["color"], json!("black"));
    }

    #[test]
    fn events_round_trip() {
        let all = vec![
            FxKind::ZoomPunch { scale: 1.1, decay: 0.17 },
            FxKind::Shake { amp: 0.02, hz: 6.0, decay: 0.27, rot_deg: 1.2 },
            FxKind::Flash { color: FlashColor::White, dur: 0.06, alpha: 0.59 },
            FxKind::RgbSplit { px: 0.012, decay: 0.1 },
            FxKind::ImpactFrame { dur: 0.06 },
            FxKind::Flicker { hz: 15.0, alpha: 0.46, dur: 0.9 },
            FxKind::Letterbox { frac: 0.11, in_sec: 0.12, until: 4.0 },
            FxKind::BlurIn { dur: 0.22, radius: 0.02 },
            FxKind::Glow { amount: 0.5, decay: 0.35 },
            FxKind::FilmBurn { dur: 0.55, alpha: 0.8 },
            FxKind::ShapeLayerBurst { dur: 0.4, count: 12, color: "#ff2a6d".into(), alpha: 0.85 },
            FxKind::TextBehindSubject { text: "DROP".into(), dur: 1.2, color: "#ffffff".into(), size_frac: 0.16, y_frac: 0.42 },
            FxKind::SubtitleCaptions { text: "run it back".into(), dur: 1.5, color: "#ffffff".into(), bg_alpha: 0.55, y_frac: 0.86 },
            FxKind::ShatterParticleBurst { dur: 0.6, count: 24, color: "#00f0ff".into(), alpha: 0.9 },
            FxKind::FlashZoomBlur { dur: 0.35, strength: 0.6, flash_alpha: 0.75 },
            FxKind::DuotoneGrade { dur: 2.0, shadow_color: "#09040a".into(), highlight_color: "#ff1e6e".into(), mix: 0.85 },
            FxKind::Text3dExtruded { text: "LEVEL UP".into(), dur: 1.4, color: "#ffffff".into(), extrude_color: "#ff1e6e".into(), depth: 0.025, behind_subject: true },
            FxKind::GraffitiStickerOverlay { text: "RAW".into(), dur: 1.0, color: "#ffe600".into(), x_frac: 0.22, y_frac: 0.25, rot_deg: -12.0 },
            FxKind::DirectionalBlurWhip { dur: 0.25, angle_deg: 0.0, strength: 0.06 },
            FxKind::Camera3dFlythrough { text: "ENTER".into(), dur: 1.2, tilt_deg: 18.0, zoom_end: 2.0, color: "#ffffff".into() },
            FxKind::LightStreakFlare { dur: 0.5, color: "#00e5ff".into(), angle_deg: -15.0, alpha: 0.85 },
            FxKind::ZoomBlurPush { dur: 0.3, strength: 0.7, flash_alpha: 0.65 },
            FxKind::NeonWriteOnStroke { dur: 0.9, color: "#39ff14".into(), thickness: 0.012, pattern: "wave".into() },
            FxKind::MaskedTextGlowStroke { text: "VIBE".into(), dur: 1.2, color: "#00f0ff".into(), size_frac: 0.18, y_frac: 0.45 },
            FxKind::MotionTrackedDoodle { dur: 1.5, color: "#ffea00".into(), style: "eye_glow".into(), alpha: 0.9 },
            FxKind::LumaMatteFlash { dur: 0.3, bg_color: "#ffffff".into(), fg_color: "#0b0b0f".into(), alpha: 0.9 },
            FxKind::RotoscopeCutout { dur: 1.6, bg_color: "#1b0029".into(), outline_color: "#ff2a6d".into(), outline_px: 0.006 },
            FxKind::Text3dPlaneBurst { text: "BOOM".into(), dur: 1.1, color: "#ffffff".into(), burst_color: "#ff2a6d".into(), tilt_deg: -16.0 },
        ];
        for (i, kind) in all.into_iter().enumerate() {
            let e = FxEvent { t: i as f64, name: kind.name().into(), kind };
            let back: FxEvent = serde_json::from_value(serde_json::to_value(&e).unwrap()).unwrap();
            assert_eq!(back, e);
        }
    }
}
