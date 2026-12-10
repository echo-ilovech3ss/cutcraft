//! Mandatory Layer-by-Layer / Shot-by-Shot Effect Breakdown contract.
//!
//! Every VLM / LLM / Director pass that inspects or plans a reference video must produce an
//! ordered, numbered effect stack per shot covering all six compositing and timing categories:
//!   1. `background_compositing` (rotoscope cut-out, luma matte, depth/behind-subject order)
//!   2. `color_grade` (duotone palette, lift/crush, LUT)
//!   3. `camera_motion` (3D camera fly-through, zoom blur push, directional blur whip, shake, speed curve)
//!   4. `typography_strokes` (3D extruded text, 3D text plane, masked text glow stroke, neon write-on stroke, subtitle captions, text behind subject)
//!   5. `overlays_bursts_tracking` (shape layer burst, shatter particle burst, light streak flare, graffiti sticker overlay, motion-tracked doodle/eyes)
//!   6. `transitions_beat_sfx` (exact frame/ms timestamp + trigger sound/beat)
//!
//! Vague generic summaries (e.g. "fast-paced edit with zoom") are rejected, and every named
//! visual technique must map cleanly into typed `fx`, `layers`, or `unmatched`.

use super::{EditDna, Effect, Event, FlashColor, Shot, Unmatched};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

pub const ALL_FX_TYPES: &[&str] = &[
    "zoom_punch",
    "shake",
    "flash",
    "rgb_split",
    "impact_frame",
    "flicker",
    "letterbox",
    "blur_in",
    "glow",
    "film_burn",
    "shape_layer_burst",
    "text_behind_subject",
    "subtitle_captions",
    "shatter_particle_burst",
    "flash_zoom_blur",
    "duotone_grade",
    "text_3d_extruded",
    "graffiti_sticker_overlay",
    "directional_blur_whip",
    "camera_3d_flythrough",
    "light_streak_flare",
    "zoom_blur_push",
    "neon_write_on_stroke",
    "masked_text_glow_stroke",
    "motion_tracked_doodle",
    "luma_matte_flash",
    "rotoscope_cutout",
    "text_3d_plane_burst",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerCategory {
    BackgroundCompositing,
    ColorGrade,
    CameraMotion,
    TypographyStrokes,
    OverlaysBurstsTracking,
    TransitionsBeatSfx,
}

impl LayerCategory {
    pub const ALL: [LayerCategory; 6] = [
        LayerCategory::BackgroundCompositing,
        LayerCategory::ColorGrade,
        LayerCategory::CameraMotion,
        LayerCategory::TypographyStrokes,
        LayerCategory::OverlaysBurstsTracking,
        LayerCategory::TransitionsBeatSfx,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            LayerCategory::BackgroundCompositing => "background_compositing",
            LayerCategory::ColorGrade => "color_grade",
            LayerCategory::CameraMotion => "camera_motion",
            LayerCategory::TypographyStrokes => "typography_strokes",
            LayerCategory::OverlaysBurstsTracking => "overlays_bursts_tracking",
            LayerCategory::TransitionsBeatSfx => "transitions_beat_sfx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakdownTarget {
    Fx,
    Layers,
    Unmatched,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeatSfxAnchor {
    pub frame: u32,
    pub timestamp_ms: u64,
    pub trigger_sound: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BreakdownLayer {
    pub order: u32,
    pub category: LayerCategory,
    pub technique: String,
    pub target: BreakdownTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_kind: Option<String>,
    pub frame: u32,
    pub timestamp_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_sfx_anchor: Option<BeatSfxAnchor>,
    #[serde(default = "default_params")]
    pub params: Value,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmatched_reason: Option<String>,
}

fn default_params() -> Value {
    Value::Object(Default::default())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotLayerBreakdown {
    pub shot_index: usize,
    pub start_frame: u32,
    pub end_frame: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub layers: Vec<BreakdownLayer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub absent_categories: BTreeMap<LayerCategory, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ReferenceBreakdown {
    pub shots: Vec<ShotLayerBreakdown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Ordered from most specific to least specific so compound names (e.g. `flash_zoom_blur`,
/// `luma_matte_flash`, `text_3d_plane_burst`) match before generic substrings (`flash`, `glow`).
const TECHNIQUE_SYNONYMS: &[(&[&str], &str)] = &[
    (&["shape_layer_burst", "shape layer burst", "geometric radial burst", "shape burst"], "shape_layer_burst"),
    (&["text_behind_subject", "text behind subject", "behind subject text", "behind-subject text"], "text_behind_subject"),
    (&["subtitle_captions", "subtitle captions", "subtitle caption", "bottom captions", "lyric captions"], "subtitle_captions"),
    (&["shatter_particle_burst", "shatter particle burst", "shatter burst", "particle shatter", "geometric shards"], "shatter_particle_burst"),
    (&["flash_zoom_blur", "flash zoom blur", "flash-zoom-blur"], "flash_zoom_blur"),
    (&["duotone_grade", "duotone grade", "duotone palette", "duotone", "two-color grade", "two-tone grade"], "duotone_grade"),
    (&["text_3d_extruded", "3d extruded text", "3d beveled text", "extruded text"], "text_3d_extruded"),
    (&["graffiti_sticker_overlay", "graffiti sticker overlay", "graffiti sticker", "sticker overlay", "graffiti tag"], "graffiti_sticker_overlay"),
    (&["directional_blur_whip", "directional blur whip", "directional whip", "whip blur"], "directional_blur_whip"),
    (&["camera_3d_flythrough", "3d camera fly-through", "3d camera flythrough", "camera fly-through", "camera flythrough"], "camera_3d_flythrough"),
    (&["light_streak_flare", "light streak flare", "anamorphic light streak", "light streak"], "light_streak_flare"),
    (&["zoom_blur_push", "zoom blur push", "radial zoom blur push", "zoom-blur push"], "zoom_blur_push"),
    (&["neon_write_on_stroke", "neon write-on stroke", "neon write on stroke", "write-on stroke", "neon stroke"], "neon_write_on_stroke"),
    (&["masked_text_glow_stroke", "masked text glow stroke", "masked glow stroke", "hollow glow text"], "masked_text_glow_stroke"),
    (&["motion_tracked_doodle", "motion tracked doodle", "motion-tracked doodle", "tracked doodle", "eye glow", "eye_glow"], "motion_tracked_doodle"),
    (&["luma_matte_flash", "luma matte flash", "luma-matte flash", "luma matte"], "luma_matte_flash"),
    (&["rotoscope_cutout", "rotoscope cut-out", "rotoscope cutout", "rotoscope"], "rotoscope_cutout"),
    (&["text_3d_plane_burst", "3d text plane light burst", "3d text plane", "text 3d plane burst", "text plane burst"], "text_3d_plane_burst"),
    (&["zoom_punch", "zoom punch"], "zoom_punch"),
    (&["rgb_split", "rgb split", "chromatic aberration"], "rgb_split"),
    (&["impact_frame", "impact frame"], "impact_frame"),
    (&["film_burn", "film burn", "light leak"], "film_burn"),
    (&["blur_in", "blur in", "blur-in"], "blur_in"),
    (&["letterbox"], "letterbox"),
    (&["flicker"], "flicker"),
    (&["shake"], "shake"),
    (&["glow", "bloom"], "glow"),
    (&["flash"], "flash"),
];

const VAGUE_PHRASES: &[&str] = &[
    "fast-paced edit",
    "fast paced edit",
    "fast-paced montage",
    "fast paced montage",
    "quick cuts",
    "dynamic cuts",
    "cool transitions",
    "smooth transitions",
    "cinematic look",
    "high-energy edit",
    "high energy edit",
    "high-energy montage",
    "high energy montage",
    "various effects",
    "lots of effects",
    "multiple effects",
    "aesthetic edit",
    "viral style",
    "nice color grade",
    "good pacing",
    "energetic edit",
    "stylized edit",
];

const BARE_GENERIC_TOKENS: &[&str] = &[
    "zoom",
    "edit",
    "effect",
    "effects",
    "transition",
    "transitions",
    "blur",
    "text",
    "color",
    "grade",
    "filter",
    "overlay",
    "motion",
    "cut",
    "cuts",
    "vfx",
    "fx",
    "unknown",
    "n/a",
    "tbd",
];

/// Maps a human-readable visual technique name (e.g. `"18) 3D text plane light burst"`) to its
/// canonical Edit DNA `fx_type`, if it names one of the 28 typed effects.
pub fn canonical_fx_for_technique(technique: &str) -> Option<&'static str> {
    let norm = normalize_label(technique);
    if norm.is_empty() {
        return None;
    }
    for (patterns, fx) in TECHNIQUE_SYNONYMS {
        for pat in *patterns {
            if norm.contains(pat) {
                return Some(fx);
            }
        }
    }
    None
}

fn normalize_label(raw: &str) -> String {
    let cleaned: String = raw
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ' ' { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the matched vague phrase or bare generic token if `text` is a vague/unspecific cop-out.
pub fn detect_vague_summary(text: &str) -> Option<String> {
    let norm = normalize_label(text);
    if norm.is_empty() {
        return Some("empty".to_string());
    }
    if BARE_GENERIC_TOKENS.contains(&norm.as_str()) {
        return Some(format!("bare generic term '{norm}'"));
    }
    for phrase in VAGUE_PHRASES {
        if norm.contains(phrase) && canonical_fx_for_technique(&norm).is_none() {
            return Some(format!("vague generic summary '{phrase}'"));
        }
    }
    None
}

fn is_valid_fx_type(fx: &str) -> bool {
    ALL_FX_TYPES.contains(&fx)
}

/// Validates a single shot's ordered, numbered layer-by-layer breakdown.
pub fn validate_shot_breakdown(sb: &ShotLayerBreakdown, fps: Option<f64>) -> Vec<String> {
    let mut errs = Vec::new();
    let tag = format!("shot {}", sb.shot_index);

    if sb.end_frame <= sb.start_frame {
        errs.push(format!("{tag}: end_frame ({}) must exceed start_frame ({})", sb.end_frame, sb.start_frame));
    }
    if sb.end_ms < sb.start_ms {
        errs.push(format!("{tag}: end_ms ({}) is before start_ms ({})", sb.end_ms, sb.start_ms));
    }
    if sb.layers.is_empty() {
        errs.push(format!("{tag}: layers cannot be empty; provide an ordered numbered effect stack"));
        return errs;
    }

    let mut covered_categories: HashSet<LayerCategory> = HashSet::new();
    let mut has_transition_anchor = false;

    for (idx, layer) in sb.layers.iter().enumerate() {
        let expected_order = (idx + 1) as u32;
        if layer.order != expected_order {
            errs.push(format!(
                "{tag}: layer order must be strictly sequential 1..N (expected {expected_order}, got {})",
                layer.order
            ));
        }
        if let Some(vague) = detect_vague_summary(&layer.technique) {
            errs.push(format!("{tag} layer {}: technique rejected ({vague})", layer.order));
        }
        if !layer.notes.trim().is_empty() {
            if let Some(vague) = detect_vague_summary(&layer.notes) {
                errs.push(format!("{tag} layer {}: notes rejected ({vague})", layer.order));
            }
        }
        if layer.frame < sb.start_frame || layer.frame > sb.end_frame {
            errs.push(format!(
                "{tag} layer {}: frame {} outside shot bounds {}..{}",
                layer.order, layer.frame, sb.start_frame, sb.end_frame
            ));
        }
        if layer.timestamp_ms < sb.start_ms || layer.timestamp_ms > sb.end_ms {
            errs.push(format!(
                "{tag} layer {}: timestamp_ms {} outside shot bounds {}..{}",
                layer.order, layer.timestamp_ms, sb.start_ms, sb.end_ms
            ));
        }
        if let Some(f) = fps.filter(|v| *v > 0.0) {
            let expected_ms = (layer.frame as f64 / f) * 1000.0;
            let tol_ms = (1500.0 / f).max(20.0);
            if (layer.timestamp_ms as f64 - expected_ms).abs() > tol_ms {
                errs.push(format!(
                    "{tag} layer {}: timestamp_ms {} disagrees with frame {} at {f:.2} fps",
                    layer.order, layer.timestamp_ms, layer.frame
                ));
            }
        }

        let inferred_fx = canonical_fx_for_technique(&layer.technique);
        match layer.target {
            BreakdownTarget::Fx => {
                match layer.fx_type.as_deref() {
                    Some(fx) if is_valid_fx_type(fx) => {
                        if let Some(expected) = inferred_fx {
                            if fx != expected {
                                errs.push(format!(
                                    "{tag} layer {}: technique {:?} maps to '{expected}', not '{fx}'",
                                    layer.order, layer.technique
                                ));
                            }
                        }
                    }
                    Some(other) => {
                        errs.push(format!("{tag} layer {}: unknown fx_type '{other}'", layer.order));
                    }
                    None => {
                        errs.push(format!("{tag} layer {}: target 'fx' requires fx_type", layer.order));
                    }
                }
            }
            BreakdownTarget::Layers => {
                if layer.layer_kind.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    errs.push(format!("{tag} layer {}: target 'layers' requires layer_kind", layer.order));
                }
                if let Some(expected) = inferred_fx {
                    let kind = layer.layer_kind.as_deref().unwrap_or("");
                    let allowed_non_fx_layer = matches!(
                        (expected, kind),
                        ("subtitle_captions" | "text_behind_subject", "text_layer")
                            | ("rotoscope_cutout", "rotoscope_mask")
                            | ("luma_matte_flash", "luma_matte")
                            | ("duotone_grade", "grade" | "lut")
                    );
                    if !allowed_non_fx_layer && layer.fx_type.as_deref() != Some(expected) {
                        errs.push(format!(
                            "{tag} layer {}: named FX {:?} must target 'fx' with fx_type '{expected}'",
                            layer.order, layer.technique
                        ));
                    }
                }
            }
            BreakdownTarget::Unmatched => {
                let reason = layer.unmatched_reason.as_deref().map(str::trim).unwrap_or("");
                if reason.is_empty() {
                    errs.push(format!("{tag} layer {}: target 'unmatched' requires unmatched_reason", layer.order));
                } else if let Some(vague) = detect_vague_summary(reason) {
                    errs.push(format!("{tag} layer {}: unmatched_reason rejected ({vague})", layer.order));
                }
                if let Some(expected) = inferred_fx {
                    errs.push(format!(
                        "{tag} layer {}: known technique {:?} must map to typed fx '{expected}', not 'unmatched'",
                        layer.order, layer.technique
                    ));
                }
            }
        }

        if layer.category == LayerCategory::TransitionsBeatSfx {
            match &layer.beat_sfx_anchor {
                Some(anchor) if !anchor.trigger_sound.trim().is_empty() => {
                    has_transition_anchor = true;
                }
                Some(_) => {
                    errs.push(format!("{tag} layer {}: beat_sfx_anchor.trigger_sound cannot be empty", layer.order));
                }
                None => {
                    errs.push(format!(
                        "{tag} layer {}: transitions_beat_sfx layer requires beat_sfx_anchor (frame, timestamp_ms, trigger_sound)",
                        layer.order
                    ));
                }
            }
        }

        covered_categories.insert(layer.category);
    }

    if !has_transition_anchor {
        errs.push(format!(
            "{tag}: missing required 'transitions_beat_sfx' layer with beat_sfx_anchor (frame, timestamp_ms, trigger_sound)"
        ));
    }

    for cat in LayerCategory::ALL {
        if covered_categories.contains(&cat) {
            continue;
        }
        match sb.absent_categories.get(&cat) {
            Some(reason) if !reason.trim().is_empty() => {
                if cat == LayerCategory::TransitionsBeatSfx {
                    errs.push(format!("{tag}: transitions_beat_sfx cannot be absent; anchor every shot boundary/beat"));
                }
            }
            _ => {
                errs.push(format!(
                    "{tag}: missing category '{}' in layers or absent_categories",
                    cat.as_str()
                ));
            }
        }
    }

    errs
}

/// Validates a full reference breakdown payload across every shot and rejects vague summaries.
pub fn validate_reference_breakdown(
    rb: &ReferenceBreakdown,
    expected_shots: Option<&[Shot]>,
    fps: Option<f64>,
) -> Vec<String> {
    let mut errs = Vec::new();
    if let Some(summary) = rb.summary.as_deref() {
        if let Some(vague) = detect_vague_summary(summary) {
            errs.push(format!("breakdown summary rejected ({vague})"));
        }
    }
    if rb.shots.is_empty() {
        errs.push("breakdown must contain at least one shot".to_string());
        return errs;
    }

    let mut seen_shots = HashSet::new();
    for sb in &rb.shots {
        if !seen_shots.insert(sb.shot_index) {
            errs.push(format!("duplicate breakdown for shot {}", sb.shot_index));
        }
        errs.extend(validate_shot_breakdown(sb, fps));
    }

    if let Some(shots) = expected_shots {
        for s in shots {
            if !seen_shots.contains(&s.index) {
                errs.push(format!("missing layer breakdown for shot {}", s.index));
            }
        }
    }

    errs
}

/// Parses raw model JSON into a validated `ReferenceBreakdown`.
pub fn parse_and_validate_breakdown(
    raw: &str,
    expected_shots: Option<&[Shot]>,
    fps: Option<f64>,
) -> Result<ReferenceBreakdown, Vec<String>> {
    let json_slice = extract_json_slice(raw).ok_or_else(|| vec!["response is not valid JSON".to_string()])?;
    let rb: ReferenceBreakdown = serde_json::from_str(json_slice)
        .map_err(|e| vec![format!("breakdown JSON schema error: {e}")])?;
    let errs = validate_reference_breakdown(&rb, expected_shots, fps);
    if errs.is_empty() {
        Ok(rb)
    } else {
        Err(errs)
    }
}

fn extract_json_slice(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    (end > start).then(|| &raw[start..=end])
}

/// Converts a `BreakdownLayer` targeting `fx` into a schema-valid typed `Effect`.
pub fn layer_to_effect(layer: &BreakdownLayer) -> Result<Effect, String> {
    let fx_type = layer
        .fx_type
        .as_deref()
        .or_else(|| canonical_fx_for_technique(&layer.technique))
        .ok_or_else(|| format!("cannot map '{}' to a typed effect", layer.technique))?;
    let p = &layer.params;
    let f = |k: &str, d: f64, lo: f64, hi: f64| p.get(k).and_then(|v| v.as_f64()).unwrap_or(d).clamp(lo, hi);
    let u = |k: &str, d: u32, lo: u32, hi: u32| {
        p.get(k).and_then(|v| v.as_u64()).map(|v| v as u32).unwrap_or(d).clamp(lo, hi)
    };
    let s = |k: &str, d: &str| {
        p.get(k)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    let b = |k: &str, d: bool| p.get(k).and_then(|v| v.as_bool()).unwrap_or(d);

    let eff = match fx_type {
        "zoom_punch" => Effect::ZoomPunch { scale: f("scale", 1.15, 1.0, 2.0), decay: f("decay", 0.18, 0.03, 2.0) },
        "shake" => Effect::Shake {
            amp: f("amp", 0.025, 0.002, 0.12),
            hz: f("hz", 12.0, 1.0, 40.0),
            decay: f("decay", 0.25, 0.03, 2.0),
            rot_deg: f("rot_deg", 1.2, 0.0, 8.0),
        },
        "flash" => Effect::Flash {
            color: if s("color", "white").eq_ignore_ascii_case("black") { FlashColor::Black } else { FlashColor::White },
            dur: f("dur", 0.10, 0.01, 1.0),
            alpha: f("alpha", 0.80, 0.03, 1.0),
        },
        "rgb_split" => Effect::RgbSplit { frac: f("frac", 0.014, 0.002, 0.08), decay: f("decay", 0.15, 0.02, 1.5) },
        "impact_frame" => Effect::ImpactFrame { frames: f("frames", 2.0, 1.0, 6.0) },
        "flicker" => Effect::Flicker {
            hz: f("hz", 15.0, 2.0, 60.0),
            alpha: f("alpha", 0.45, 0.05, 0.95),
            dur: f("dur", 0.8, 0.1, 5.0),
        },
        "letterbox" => Effect::Letterbox {
            frac: f("frac", 0.11, 0.01, 0.45),
            in_sec: f("in", 0.12, 0.02, 1.0),
            until: f("until", 4.0, 0.0, 1.0e6),
        },
        "blur_in" => Effect::BlurIn { dur: f("dur", 0.22, 0.05, 1.0), radius: f("radius", 0.025, 0.002, 0.1) },
        "glow" => Effect::Glow { amount: f("amount", 0.55, 0.05, 1.5), decay: f("decay", 0.35, 0.05, 2.0) },
        "film_burn" => Effect::FilmBurn { dur: f("dur", 0.55, 0.1, 3.0), alpha: f("alpha", 0.70, 0.05, 1.0) },
        "shape_layer_burst" => Effect::ShapeLayerBurst {
            dur: f("dur", 0.4, 0.05, 2.0),
            count: u("count", 12, 3, 64),
            color: s("color", "#ff2a6d"),
            alpha: f("alpha", 0.85, 0.05, 1.0),
        },
        "text_behind_subject" => Effect::TextBehindSubject {
            text: s("text", "DROP"),
            dur: f("dur", 1.2, 0.1, 10.0),
            color: s("color", "#ffffff"),
            size_frac: f("size_frac", 0.16, 0.04, 0.35),
            y_frac: f("y_frac", 0.42, 0.05, 0.95),
        },
        "subtitle_captions" => Effect::SubtitleCaptions {
            text: s("text", "caption"),
            dur: f("dur", 1.5, 0.1, 10.0),
            color: s("color", "#ffffff"),
            bg_alpha: f("bg_alpha", 0.55, 0.0, 1.0),
            y_frac: f("y_frac", 0.86, 0.5, 0.96),
        },
        "shatter_particle_burst" => Effect::ShatterParticleBurst {
            dur: f("dur", 0.6, 0.05, 2.5),
            count: u("count", 24, 4, 120),
            color: s("color", "#00f0ff"),
            alpha: f("alpha", 0.9, 0.05, 1.0),
        },
        "flash_zoom_blur" => Effect::FlashZoomBlur {
            dur: f("dur", 0.35, 0.05, 1.5),
            strength: f("strength", 0.6, 0.05, 1.0),
            flash_alpha: f("flash_alpha", 0.75, 0.05, 1.0),
        },
        "duotone_grade" => Effect::DuotoneGrade {
            dur: f("dur", 2.0, 0.05, 30.0),
            shadow_color: s("shadow_color", "#09040a"),
            highlight_color: s("highlight_color", "#ff1e6e"),
            mix: f("mix", 0.85, 0.05, 1.0),
        },
        "text_3d_extruded" => Effect::Text3dExtruded {
            text: s("text", "LEVEL UP"),
            dur: f("dur", 1.4, 0.1, 10.0),
            color: s("color", "#ffffff"),
            extrude_color: s("extrude_color", "#ff1e6e"),
            depth: f("depth", 0.025, 0.005, 0.08),
            behind_subject: b("behind_subject", true),
        },
        "graffiti_sticker_overlay" => Effect::GraffitiStickerOverlay {
            text: s("text", "RAW"),
            dur: f("dur", 1.0, 0.1, 10.0),
            color: s("color", "#ffe600"),
            x_frac: f("x_frac", 0.22, 0.0, 1.0),
            y_frac: f("y_frac", 0.25, 0.0, 1.0),
            rot_deg: f("rot_deg", -12.0, -45.0, 45.0),
        },
        "directional_blur_whip" => Effect::DirectionalBlurWhip {
            dur: f("dur", 0.25, 0.05, 1.5),
            angle_deg: f("angle_deg", 0.0, -180.0, 180.0),
            strength: f("strength", 0.06, 0.01, 0.15),
        },
        "camera_3d_flythrough" => Effect::Camera3dFlythrough {
            text: s("text", "ENTER"),
            dur: f("dur", 1.2, 0.1, 5.0),
            tilt_deg: f("tilt_deg", 18.0, -45.0, 45.0),
            zoom_end: f("zoom_end", 2.0, 1.05, 3.5),
            color: s("color", "#ffffff"),
        },
        "light_streak_flare" => Effect::LightStreakFlare {
            dur: f("dur", 0.5, 0.05, 2.5),
            color: s("color", "#00e5ff"),
            angle_deg: f("angle_deg", -15.0, -90.0, 90.0),
            alpha: f("alpha", 0.85, 0.05, 1.0),
        },
        "zoom_blur_push" => Effect::ZoomBlurPush {
            dur: f("dur", 0.3, 0.05, 1.5),
            strength: f("strength", 0.7, 0.05, 1.0),
            flash_alpha: f("flash_alpha", 0.65, 0.0, 1.0),
        },
        "neon_write_on_stroke" => Effect::NeonWriteOnStroke {
            dur: f("dur", 0.9, 0.1, 5.0),
            color: s("color", "#39ff14"),
            thickness: f("thickness", 0.012, 0.003, 0.04),
            pattern: s("pattern", "wave"),
        },
        "masked_text_glow_stroke" => Effect::MaskedTextGlowStroke {
            text: s("text", "VIBE"),
            dur: f("dur", 1.2, 0.1, 10.0),
            color: s("color", "#00f0ff"),
            size_frac: f("size_frac", 0.18, 0.04, 0.35),
            y_frac: f("y_frac", 0.45, 0.05, 0.95),
        },
        "motion_tracked_doodle" => Effect::MotionTrackedDoodle {
            dur: f("dur", 1.5, 0.1, 10.0),
            color: s("color", "#ffea00"),
            style: s("style", "eye_glow"),
            alpha: f("alpha", 0.9, 0.05, 1.0),
        },
        "luma_matte_flash" => Effect::LumaMatteFlash {
            dur: f("dur", 0.3, 0.05, 1.5),
            bg_color: s("bg_color", "#ffffff"),
            fg_color: s("fg_color", "#0b0b0f"),
            alpha: f("alpha", 0.9, 0.05, 1.0),
        },
        "rotoscope_cutout" => Effect::RotoscopeCutout {
            dur: f("dur", 1.6, 0.1, 15.0),
            bg_color: s("bg_color", "#1b0029"),
            outline_color: s("outline_color", "#ff2a6d"),
            outline_px: f("outline_px", 0.006, 0.0, 0.02),
        },
        "text_3d_plane_burst" => Effect::Text3dPlaneBurst {
            text: s("text", "BOOM"),
            dur: f("dur", 1.1, 0.1, 5.0),
            color: s("color", "#ffffff"),
            burst_color: s("burst_color", "#ff2a6d"),
            tilt_deg: f("tilt_deg", -16.0, -45.0, 45.0),
        },
        other => return Err(format!("unknown fx_type '{other}'")),
    };
    eff.check()?;
    Ok(eff)
}

/// Validates `rb`, attaches `layer_breakdown` to each shot in `dna`, and maps every typed
/// `fx` / `unmatched` layer entry into `dna.events` / `dna.unmatched`.
pub fn apply_breakdown_to_dna(dna: &mut EditDna, rb: &ReferenceBreakdown) -> Result<(), String> {
    let errs = validate_reference_breakdown(rb, Some(&dna.shots), Some(dna.source.fps));
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    let fps = dna.source.fps;
    let max_frame = dna.source.frame_count.saturating_sub(1);
    let mut next_id = dna.events.len();

    for sb in &rb.shots {
        if let Some(shot) = dna.shots.iter_mut().find(|s| s.index == sb.shot_index) {
            shot.layer_breakdown = Some(sb.clone());
        }
        for layer in &sb.layers {
            let clamped_frame = layer.frame.min(max_frame);
            match layer.target {
                BreakdownTarget::Fx => {
                    let effect = layer_to_effect(layer)?;
                    let kind = effect.kind();
                    let exists = dna.events.iter().any(|e| {
                        e.effect.kind() == kind && e.frame.abs_diff(clamped_frame) <= 1
                    });
                    if !exists {
                        let id = format!("bd{next_id}");
                        next_id += 1;
                        let on_cut = dna.shots.iter().any(|s| s.start_frame.abs_diff(clamped_frame) <= 1);
                        dna.events.push(Event {
                            id,
                            effect,
                            frame: clamped_frame,
                            t: ((clamped_frame as f64 / fps) * 100_000.0).round() / 100_000.0,
                            shot: Some(sb.shot_index),
                            on_cut,
                            fit: None,
                        });
                    }
                }
                BreakdownTarget::Unmatched => {
                    dna.unmatched.push(Unmatched {
                        kind: layer.technique.clone(),
                        frame: clamped_frame,
                        t: ((clamped_frame as f64 / fps) * 10_000.0).round() / 10_000.0,
                        strength: layer.params.get("strength").and_then(|v| v.as_f64()).unwrap_or(0.5),
                        reason: layer.unmatched_reason.clone().unwrap_or_default(),
                    });
                }
                BreakdownTarget::Layers => {}
            }
        }
    }

    dna.events.sort_by(|a, b| a.frame.cmp(&b.frame).then_with(|| a.id.cmp(&b.id)));
    let dna_errs = dna.validate();
    if dna_errs.is_empty() {
        Ok(())
    } else {
        Err(dna_errs.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brief::{BrandBrief, Brief, FootageBrief, MusicBrief, TextBrief, TextMode};
    use crate::cast::{Assignment, CastResult, ClipWindow, ScoreParts, ShotSize};
    use crate::dna::compile::{CompileInput, SourceFile, compile};
    use crate::dna::{Grade, GradeFit, GradeParams, Letterbox, ShotLabels, ShotMotion, Source, Transition};
    use serde_json::json;

    fn sample_dna_3_shots() -> EditDna {
        let shots = (0..3)
            .map(|i| Shot {
                index: i,
                start_frame: (i as u32) * 60,
                end_frame: ((i + 1) as u32) * 60,
                start_sec: (i as f64) * 2.0,
                end_sec: ((i + 1) as f64) * 2.0,
                duration_sec: 2.0,
                transition_in: if i == 0 { Transition::Start } else { Transition::Cut },
                dissolve_frames: None,
                motion: ShotMotion::default(),
                speed: json!({"mean": 1.0}),
                labels: ShotLabels::default(),
                layer_breakdown: None,
                reject: false,
            })
            .collect();
        EditDna {
            dna_version: "1".into(),
            generator: None,
            source: Source {
                fps: 30.0,
                width: 1080,
                height: 1920,
                analysis_width: Some(360),
                aspect: "9:16".into(),
                duration_sec: 6.0,
                frame_count: 180,
                vfr: false,
                has_audio: true,
            },
            cut_stats: None,
            shots,
            events: vec![],
            text_layers: vec![],
            overlays: vec![],
            branding: vec![],
            grade: Grade {
                graded: true,
                params: GradeParams { contrast: 0.12, crush: 0.02, lift: 0.01, saturation: 1.05, shadow_tint: None, highlight_tint: None },
                fit: GradeFit { residual: 0.2, neutral: "canon".into(), confidence: "high".into(), frames_used: 12 },
                stats: json!({}),
                lut: None,
            },
            letterbox: Letterbox::default(),
            audio: json!({"present": true, "bpm": 120.0, "beats_sec": [0.0, 0.5, 1.0, 2.0, 4.0]}),
            unmatched: vec![],
            analysis: json!({}),
        }
    }

    fn full_18_fx_breakdown_json() -> Value {
        json!({
            "shots": [
                {
                    "shot_index": 0,
                    "start_frame": 0,
                    "end_frame": 60,
                    "start_ms": 0,
                    "end_ms": 2000,
                    "layers": [
                        {"order": 1, "category": "background_compositing", "technique": "Rotoscope cut-out", "target": "fx", "fx_type": "rotoscope_cutout", "frame": 0, "timestamp_ms": 0, "params": {"dur": 1.6, "bg_color": "#1b0029", "outline_color": "#ff2a6d", "outline_px": 0.006}, "notes": "Subject isolated over #1b0029 backdrop"},
                        {"order": 2, "category": "background_compositing", "technique": "Luma matte flash", "target": "fx", "fx_type": "luma_matte_flash", "frame": 2, "timestamp_ms": 67, "params": {"dur": 0.3, "bg_color": "#ffffff", "fg_color": "#0b0b0f", "alpha": 0.9}, "notes": "Silhouette luma flash intro"},
                        {"order": 3, "category": "color_grade", "technique": "Duotone grade", "target": "fx", "fx_type": "duotone_grade", "frame": 0, "timestamp_ms": 0, "params": {"dur": 2.0, "shadow_color": "#09040a", "highlight_color": "#ff1e6e", "mix": 0.85}, "notes": "Shadow #09040a highlight #ff1e6e"},
                        {"order": 4, "category": "camera_motion", "technique": "3D camera fly-through", "target": "fx", "fx_type": "camera_3d_flythrough", "frame": 0, "timestamp_ms": 0, "params": {"text": "ENTER", "dur": 1.2, "tilt_deg": 18.0, "zoom_end": 2.0, "color": "#ffffff"}, "notes": "Homography camera tilt fly-in"},
                        {"order": 5, "category": "typography_strokes", "technique": "Text behind subject", "target": "fx", "fx_type": "text_behind_subject", "frame": 4, "timestamp_ms": 133, "params": {"text": "DROP", "dur": 1.2, "color": "#ffffff", "size_frac": 0.16, "y_frac": 0.42}, "notes": "Masked behind foreground subject"},
                        {"order": 6, "category": "typography_strokes", "technique": "Subtitle captions", "target": "fx", "fx_type": "subtitle_captions", "frame": 10, "timestamp_ms": 333, "params": {"text": "run it back", "dur": 1.5, "color": "#ffffff", "bg_alpha": 0.55, "y_frac": 0.86}, "notes": "Bottom pill lyric caption"},
                        {"order": 7, "category": "overlays_bursts_tracking", "technique": "Shape layer burst", "target": "fx", "fx_type": "shape_layer_burst", "frame": 0, "timestamp_ms": 0, "params": {"dur": 0.4, "count": 12, "color": "#ff2a6d", "alpha": 0.85}, "notes": "12-ray burst on beat 1"},
                        {"order": 8, "category": "transitions_beat_sfx", "technique": "Flash zoom blur transition", "target": "fx", "fx_type": "flash_zoom_blur", "frame": 50, "timestamp_ms": 1667, "beat_sfx_anchor": {"frame": 50, "timestamp_ms": 1667, "trigger_sound": "whoosh_riser", "beat_role": "cut"}, "params": {"dur": 0.35, "strength": 0.6, "flash_alpha": 0.75}, "notes": "Radial flash zoom blur out"}
                    ]
                },
                {
                    "shot_index": 1,
                    "start_frame": 60,
                    "end_frame": 120,
                    "start_ms": 2000,
                    "end_ms": 4000,
                    "layers": [
                        {"order": 1, "category": "background_compositing", "technique": "Depth behind-subject mask", "target": "layers", "layer_kind": "depth_order", "frame": 60, "timestamp_ms": 2000, "notes": "Subject depth layer separated above typography"},
                        {"order": 2, "category": "color_grade", "technique": "Crushed shadows S-curve LUT", "target": "layers", "layer_kind": "grade", "frame": 60, "timestamp_ms": 2000, "notes": "Lift 0.01 crush 0.03 teal shadows"},
                        {"order": 3, "category": "camera_motion", "technique": "Zoom blur push", "target": "fx", "fx_type": "zoom_blur_push", "frame": 60, "timestamp_ms": 2000, "params": {"dur": 0.3, "strength": 0.7, "flash_alpha": 0.65}, "notes": "Radial zoom push on drop"},
                        {"order": 4, "category": "typography_strokes", "technique": "3D extruded text", "target": "fx", "fx_type": "text_3d_extruded", "frame": 62, "timestamp_ms": 2067, "params": {"text": "LEVEL UP", "dur": 1.4, "color": "#ffffff", "extrude_color": "#ff1e6e", "depth": 0.025, "behind_subject": true}, "notes": "Beveled #ff1e6e extrusion behind subject"},
                        {"order": 5, "category": "typography_strokes", "technique": "Neon write-on stroke", "target": "fx", "fx_type": "neon_write_on_stroke", "frame": 65, "timestamp_ms": 2167, "params": {"dur": 0.9, "color": "#39ff14", "thickness": 0.012, "pattern": "wave"}, "notes": "Animated #39ff14 neon wave"},
                        {"order": 6, "category": "overlays_bursts_tracking", "technique": "Shatter particle burst", "target": "fx", "fx_type": "shatter_particle_burst", "frame": 60, "timestamp_ms": 2000, "params": {"dur": 0.6, "count": 24, "color": "#00f0ff", "alpha": 0.9}, "notes": "24 #00f0ff shards on drop"},
                        {"order": 7, "category": "overlays_bursts_tracking", "technique": "Graffiti sticker overlay", "target": "fx", "fx_type": "graffiti_sticker_overlay", "frame": 70, "timestamp_ms": 2333, "params": {"text": "RAW", "dur": 1.0, "color": "#ffe600", "x_frac": 0.22, "y_frac": 0.25, "rot_deg": -12.0}, "notes": "Off-center #ffe600 tag"},
                        {"order": 8, "category": "overlays_bursts_tracking", "technique": "Light streak flare", "target": "fx", "fx_type": "light_streak_flare", "frame": 75, "timestamp_ms": 2500, "params": {"dur": 0.5, "color": "#00e5ff", "angle_deg": -15.0, "alpha": 0.85}, "notes": "Anamorphic cyan flare sweep"},
                        {"order": 9, "category": "transitions_beat_sfx", "technique": "Directional blur whip", "target": "fx", "fx_type": "directional_blur_whip", "frame": 112, "timestamp_ms": 3733, "beat_sfx_anchor": {"frame": 112, "timestamp_ms": 3733, "trigger_sound": "snare_whip", "beat_role": "snare"}, "params": {"dur": 0.25, "angle_deg": 0.0, "strength": 0.06}, "notes": "Horizontal whip blur transition"}
                    ]
                },
                {
                    "shot_index": 2,
                    "start_frame": 120,
                    "end_frame": 180,
                    "start_ms": 4000,
                    "end_ms": 6000,
                    "layers": [
                        {"order": 1, "category": "background_compositing", "technique": "Clean foreground plate", "target": "layers", "layer_kind": "base_plate", "frame": 120, "timestamp_ms": 4000, "notes": "Full-bleed 9:16 portrait plate"},
                        {"order": 2, "category": "color_grade", "technique": "Cool shadow tint LUT", "target": "layers", "layer_kind": "lut", "frame": 120, "timestamp_ms": 4000, "notes": "Matching grade.cube teal curve"},
                        {"order": 3, "category": "camera_motion", "technique": "Optical flow speed ramp curve", "target": "layers", "layer_kind": "speed_curve", "frame": 120, "timestamp_ms": 4000, "notes": "Slow 0.4x on hit then 1.8x settle"},
                        {"order": 4, "category": "typography_strokes", "technique": "Masked text glow stroke", "target": "fx", "fx_type": "masked_text_glow_stroke", "frame": 122, "timestamp_ms": 4067, "params": {"text": "VIBE", "dur": 1.2, "color": "#00f0ff", "size_frac": 0.18, "y_frac": 0.45}, "notes": "Hollow #00f0ff outline behind subject"},
                        {"order": 5, "category": "typography_strokes", "technique": "3D text plane light burst", "target": "fx", "fx_type": "text_3d_plane_burst", "frame": 135, "timestamp_ms": 4500, "params": {"text": "BOOM", "dur": 1.1, "color": "#ffffff", "burst_color": "#ff2a6d", "tilt_deg": -16.0}, "notes": "Tilted 3D plane + radial burst"},
                        {"order": 6, "category": "overlays_bursts_tracking", "technique": "Motion tracked doodle", "target": "fx", "fx_type": "motion_tracked_doodle", "frame": 125, "timestamp_ms": 4167, "params": {"dur": 1.5, "color": "#ffea00", "style": "eye_glow", "alpha": 0.9}, "notes": "Face-tracked #ffea00 eye glow"},
                        {"order": 7, "category": "overlays_bursts_tracking", "technique": "VHS scanline phosphor warp", "target": "unmatched", "frame": 140, "timestamp_ms": 4667, "unmatched_reason": "Analog phosphor scanline distortion observed on top edge", "notes": "Unmapped analog tape warp"},
                        {"order": 8, "category": "transitions_beat_sfx", "technique": "Hard cut on bass hit", "target": "layers", "layer_kind": "sfx_anchor", "frame": 179, "timestamp_ms": 5967, "beat_sfx_anchor": {"frame": 179, "timestamp_ms": 5967, "trigger_sound": "sub_bass_boom", "beat_role": "downbeat"}, "notes": "Outro cut on sub bass hit"}
                    ]
                }
            ]
        })
    }

    #[test]
    fn maps_all_18_viral_fx_techniques_and_10_classic_fx() {
        let cases = [
            ("1) Shape layer burst", "shape_layer_burst"),
            ("2) Text behind subject", "text_behind_subject"),
            ("3) Subtitle captions", "subtitle_captions"),
            ("4) Shatter particle burst", "shatter_particle_burst"),
            ("5) Flash zoom blur transition", "flash_zoom_blur"),
            ("6) Duotone grade", "duotone_grade"),
            ("7) 3D extruded text", "text_3d_extruded"),
            ("8) Graffiti sticker overlay", "graffiti_sticker_overlay"),
            ("9) Directional blur whip", "directional_blur_whip"),
            ("10) 3D camera fly-through", "camera_3d_flythrough"),
            ("11) Light streak flare", "light_streak_flare"),
            ("12) Zoom blur push", "zoom_blur_push"),
            ("13) Neon write-on stroke", "neon_write_on_stroke"),
            ("14) Masked text glow stroke", "masked_text_glow_stroke"),
            ("15) Motion tracked doodle", "motion_tracked_doodle"),
            ("16) Luma matte flash", "luma_matte_flash"),
            ("17) Rotoscope cut-out", "rotoscope_cutout"),
            ("18) 3D text plane light burst", "text_3d_plane_burst"),
            ("Zoom punch", "zoom_punch"),
            ("Camera shake", "shake"),
            ("White flash", "flash"),
            ("RGB split", "rgb_split"),
            ("Impact frame", "impact_frame"),
            ("Flicker", "flicker"),
            ("Letterbox", "letterbox"),
            ("Blur in", "blur_in"),
            ("Glow", "glow"),
            ("Film burn", "film_burn"),
        ];
        for (raw, expected) in cases {
            assert_eq!(canonical_fx_for_technique(raw), Some(expected), "failed for {raw}");
        }
    }

    #[test]
    fn rejects_empty_and_vague_generic_summaries() {
        for bad in ["", "fast-paced edit with zoom", "cool transitions", "cinematic look", "dynamic cuts", "zoom", "transition"] {
            assert!(detect_vague_summary(bad).is_some(), "should reject vague summary: {bad}");
        }
        let mut v = full_18_fx_breakdown_json();
        v["summary"] = json!("fast-paced edit with zoom");
        let err = parse_and_validate_breakdown(&v.to_string(), None, Some(30.0)).unwrap_err();
        assert!(err.iter().any(|e| e.contains("summary rejected")), "{err:?}");
    }

    #[test]
    fn rejects_missing_category_non_sequential_order_missing_anchor_and_unmatched_known_fx() {
        let mut v = full_18_fx_breakdown_json();
        // break sequential order, drop beat anchor, hide a known 18-FX in unmatched, omit a category
        v["shots"][0]["layers"][1]["order"] = json!(9);
        v["shots"][0]["layers"][7] = json!({
            "order": 8, "category": "transitions_beat_sfx", "technique": "Hard cut",
            "target": "layers", "layer_kind": "sfx_anchor", "frame": 50, "timestamp_ms": 1667
        });
        v["shots"][1]["layers"][3] = json!({
            "order": 4, "category": "typography_strokes", "technique": "3D extruded text",
            "target": "unmatched", "frame": 62, "timestamp_ms": 2067, "unmatched_reason": "saw 3d text"
        });
        v["shots"][2]["layers"].as_array_mut().unwrap().remove(1); // drops color_grade without absent_categories
        let err = parse_and_validate_breakdown(&v.to_string(), None, Some(30.0)).unwrap_err();
        assert!(err.iter().any(|e| e.contains("strictly sequential")), "{err:?}");
        assert!(err.iter().any(|e| e.contains("beat_sfx_anchor")), "{err:?}");
        assert!(err.iter().any(|e| e.contains("not 'unmatched'")), "{err:?}");
        assert!(err.iter().any(|e| e.contains("missing category 'color_grade'")), "{err:?}");
    }

    #[test]
    fn accepts_full_18_fx_breakdown_applies_to_dna_and_compiles_to_v2_fx_spec() {
        let mut dna = sample_dna_3_shots();
        let rb = parse_and_validate_breakdown(
            &full_18_fx_breakdown_json().to_string(),
            Some(&dna.shots),
            Some(dna.source.fps),
        )
        .expect("valid 18-FX breakdown");
        apply_breakdown_to_dna(&mut dna, &rb).expect("applies cleanly");

        assert!(dna.shots.iter().all(|s| s.layer_breakdown.is_some()));
        assert_eq!(dna.unmatched.len(), 1);
        assert_eq!(dna.unmatched[0].kind, "VHS scanline phosphor warp");

        let expected_18 = [
            "shape_layer_burst", "text_behind_subject", "subtitle_captions", "shatter_particle_burst",
            "flash_zoom_blur", "duotone_grade", "text_3d_extruded", "graffiti_sticker_overlay",
            "directional_blur_whip", "camera_3d_flythrough", "light_streak_flare", "zoom_blur_push",
            "neon_write_on_stroke", "masked_text_glow_stroke", "motion_tracked_doodle", "luma_matte_flash",
            "rotoscope_cutout", "text_3d_plane_burst",
        ];
        let event_kinds: HashSet<&str> = dna.events.iter().map(|e| e.effect.kind()).collect();
        for fx in expected_18 {
            assert!(event_kinds.contains(fx), "missing {fx} in EditDna.events");
        }

        // Compile to TimelineIR v2 FxSpec and confirm all 18 effects survive compilation
        let sources: Vec<SourceFile> = (0..3)
            .map(|i| SourceFile {
                id: format!("src-{i}"), path: format!("/footage/clip{i}.mp4"),
                width: 1080, height: 1920, fps: 30.0, duration_sec: 10.0, has_audio: true,
            })
            .collect();
        let pool: Vec<ClipWindow> = (0..3)
            .map(|i| ClipWindow {
                id: format!("w{i}"), source_id: format!("src-{i}"), origin: "user_library".into(),
                start_sec: 0.0, end_sec: 4.0, size: ShotSize::Cu, motion: None,
                subject: "person".into(), action: "talk".into(), emotion: "tense".into(), quality: Some(0.9),
            })
            .collect();
        let assignments = (0..3)
            .map(|i| Assignment {
                slot: i, window: Some(i), window_id: Some(format!("w{i}")),
                score: 0.9, parts: ScoreParts::default(), speed: 1.0, source_in_sec: 0.0, note: String::new(),
            })
            .collect();
        let cast = CastResult { assignments, unfilled: vec![], mean_score: 0.9, notes: vec![] };
        let brief = Brief {
            footage: FootageBrief { extra_sources: vec![], query: None },
            text: TextBrief { mode: TextMode::None, lines: vec![] },
            brand: BrandBrief::None,
            music: MusicBrief::SameAsReference,
            notes: vec![],
            questions_asked: 0,
        };
        let compiled = compile(&CompileInput {
            dna: &dna, cast: &cast, pool: &pool, sources: &sources,
            brief: &brief, brand_file: None, soundtrack: None, name: "18FX", target_sec: None,
        })
        .expect("compiles 18-FX breakdown");
        let compiled_kinds: HashSet<&str> = compiled.fx.events.iter().map(|e| e.kind.name()).collect();
        for fx in expected_18 {
            assert!(compiled_kinds.contains(fx), "missing {fx} in compiled FxSpec");
        }
    }
}
