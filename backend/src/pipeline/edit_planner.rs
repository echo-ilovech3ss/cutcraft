//! Universal beat-synced edit planner.
//!
//! Turns mined hero moments + a music bed into a TimelineIR whose cuts sit on the beat
//! grid *aligned to the song's drop*, with a per-style transition language, speed ramps,
//! camera drift, and sound design. The plan is written into `timeline.metadata["fx"]`
//! for `scripts/seamless_engine.py`, and mirrored into Premiere-compatible transitions,
//! markers and an SFX track so the XML/OTIO exports match what the MP4 shows.

use crate::models::{
    AudioAnalysis, ClipItem, MediaAsset, MediaType, MotionTransform, ScalarKeyframe, TimelineIR,
    TimelineMarker, Track, TransitionItem, TransitionKind, VideoProbe,
};
use crate::pipeline::clip_miner::{ClipSheet, HeroCandidate};
use crate::pipeline::sfx::SfxBankPaths;
use crate::pipeline::subtitles::DialogueBeat;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

const SEQ_W: f64 = 1080.0;
const SEQ_FPS: f64 = 60.0;

/// Picks cinema-safe canvas geometry from the primary hero asset's aspect ratio:
/// - Scope (>= 2.15, e.g. 2.39:1) -> 1080x1080 (1:1, keeps 42% width like 5/8 reference Shorts)
/// - Widescreen 16:9 (>= 1.25)    -> 1080x1350 (4:5, keeps 45% width vs 31.6% skinny 9:16 slit!)
/// - Native vertical phone (<1.25)-> 1080x1920 (9:16)
pub fn canvas_dims_for_probes(probes: &[VideoProbe]) -> (u32, u32) {
    if let Some(p) = probes.first() {
        if p.width > 16 && p.height > 16 {
            let ar = p.width as f64 / p.height as f64;
            if ar >= 2.15 {
                return (1080, 1080);
            }
            if ar >= 1.25 {
                return (1080, 1350);
            }
        }
    }
    (1080, 1920)
}

#[derive(Debug, Clone, Serialize)]
pub struct EditStyle {
    pub id: &'static str,
    pub label: &'static str,
    pub tagline: &'static str,
    pub framing: &'static str,
    pub framing_label: &'static str,
    pub grade_summary: &'static str,
    pub pace_summary: &'static str,
    pub caption_style_label: &'static str,
    pub swatch: [&'static str; 3],
    /// Target shot length before / after the drop (seconds). Quantized at runtime to
    /// 1/2/4/8 beats of the actual song so cuts always stay on the grid.
    pub pre_shot_sec: f64,
    pub post_shot_sec: f64,
    /// Where the drop sits in the finished edit (0..1).
    pub drop_ratio: f64,
    pub target_sec: f64,
    pub pre: &'static [&'static str],
    pub drop: &'static str,
    pub post: &'static [&'static str],
    pub ramps: bool,
    /// Insert a half-beat double cut right before each 8-beat phrase boundary.
    pub phrase_bursts: bool,
    /// Closest legacy niche preset (After Effects exporter + legacy look).
    pub legacy_preset: &'static str,
    pub whoosh_db: f64,
    pub sting_on_drop: bool,
}

pub static EDIT_STYLES: &[EditStyle] = &[
    EditStyle {
        id: "edit_velocity",
        label: "Channel: Velocity Character Edit",
        tagline: "Hook line -> flicker build -> flash/impact drop -> beat-locked velocity ramps, shakes & RGB hits -> twixtor outro",
        framing: "fill",
        framing_label: "Per-shot face-tracked 4:5 / 1:1",
        grade_summary: "Crushed teal shadows · B&W hook & outro",
        pace_summary: "1-beat cuts, half-beat doubles, ramp hit on every cut",
        caption_style_label: "Hook line captions + kinetic name title",
        swatch: ["#05080c", "#1b2a36", "#ff2d2d"],
        pre_shot_sec: 0.9,
        post_shot_sec: 0.45,
        drop_ratio: 0.3,
        target_sec: 24.0,
        pre: &["cut"],
        drop: "cut",
        post: &["cut"],
        ramps: true,
        phrase_bursts: false,
        legacy_preset: "movie_edit",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "edit_showcase",
        label: "Channel: Character Showcase (Aidyxz-style)",
        tagline: "Hook line -> soft-flash build -> drop -> 1-beat onset cuts with heavy shake, flashes & zoom punches -> slow-mo name outro (1:1)",
        framing: "fill",
        framing_label: "Per-shot face-tracked 1:1",
        grade_summary: "Clean, lifted shadows, strong highlights",
        pace_summary: "1-beat cuts (~1.5 cuts/s), ramps every 2nd shot",
        caption_style_label: "Hook line captions + name title",
        swatch: ["#0b0d10", "#3b4552", "#f2f2f2"],
        pre_shot_sec: 0.9,
        post_shot_sec: 0.45,
        drop_ratio: 0.3,
        target_sec: 30.0,
        pre: &["cut"],
        drop: "cut",
        post: &["cut"],
        ramps: true,
        phrase_bursts: false,
        legacy_preset: "movie_edit",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "edit_badass",
        label: "Channel: Badass / Villain Edit",
        tagline: "Defining line -> letterbox-slam drop -> 1-beat cuts with downbeat shakes -> slow-mo face outro",
        framing: "fill",
        framing_label: "Per-shot face-tracked 4:5 / 1:1",
        grade_summary: "Teal/orange · high contrast",
        pace_summary: "1-beat cuts, ramps every 2nd shot",
        caption_style_label: "Hook line captions + name title",
        swatch: ["#07090b", "#3a2a1c", "#ffb347"],
        pre_shot_sec: 0.9,
        post_shot_sec: 0.45,
        drop_ratio: 0.3,
        target_sec: 26.0,
        pre: &["cut"],
        drop: "cut",
        post: &["cut"],
        ramps: true,
        phrase_bursts: false,
        legacy_preset: "movie_edit",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "edit_emotional",
        label: "Channel: Sad / Emotional Edit",
        tagline: "B&W defining line -> slow 4-beat holds in twixtor slow-mo -> film burns & glow -> name on the outro",
        framing: "fill",
        framing_label: "Per-shot face-tracked 4:5 / 1:1",
        grade_summary: "Warm faded · halation · B&W bookends",
        pace_summary: "2-4 beat holds, twixtor 0.32x",
        caption_style_label: "Hook line captions + outro name",
        swatch: ["#120f14", "#5b4a5e", "#ffd1a8"],
        pre_shot_sec: 0.9,
        post_shot_sec: 0.45,
        drop_ratio: 0.3,
        target_sec: 30.0,
        pre: &["cut"],
        drop: "cut",
        post: &["cut"],
        ramps: false,
        phrase_bursts: false,
        legacy_preset: "dark_psychology",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "edit_flow",
        label: "Channel: Flow AMV",
        tagline: "Phrase-locked 2-beat cuts, mid-shot velocity hits, glow and film-burn transitions",
        framing: "fill",
        framing_label: "Per-shot face-tracked 4:5 / 1:1",
        grade_summary: "Clean saturated · glow",
        pace_summary: "2-beat cuts, ramp hit mid-shot",
        caption_style_label: "Hook line captions",
        swatch: ["#0b1020", "#2c4a7a", "#8fd3ff"],
        pre_shot_sec: 0.9,
        post_shot_sec: 0.45,
        drop_ratio: 0.3,
        target_sec: 40.0,
        pre: &["cut"],
        drop: "cut",
        post: &["cut"],
        ramps: true,
        phrase_bursts: false,
        legacy_preset: "ai_pov",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "velocity",
        label: "Phonk Velocity",
        tagline: "Full-bleed speed ramps, rebound swing, wave ripple & ghost beat trails",
        framing: "fill",
        framing_label: "Full 9:16 face-tracked",
        grade_summary: "Teal-slate shadows · halation glow · high contrast",
        pace_summary: "1.3s buildup → 0.5–0.8s rapid ramps & rebound bursts",
        caption_style_label: "Borderless impact pop words + glow",
        swatch: ["#0d1620", "#274056", "#ff453a"],
        pre_shot_sec: 2.2,
        post_shot_sec: 0.56,
        drop_ratio: 0.42,
        target_sec: 42.0,
        pre: &["cut"],
        drop: "flash",
        post: &["cut", "cut", "punch", "cut", "zoom_blur", "cut"],
        ramps: true,
        phrase_bursts: true,
        legacy_preset: "movie_edit",
        whoosh_db: -8.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "cinematic",
        label: "Cinema Hook",
        tagline: "Full-bleed 9:16 cinema grade, word-pop captions, wave ripple & mirror whips",
        framing: "fill",
        framing_label: "Full 9:16 edge-to-edge cinema crop",
        grade_summary: "Warm highlights · deep teal shadows · 35mm grain",
        pace_summary: "1.6s tension build → 0.85s beat-locked hits & ripples",
        caption_style_label: "Borderless word-by-word pop (never covers faces)",
        swatch: ["#0a151b", "#c9854c", "#ffc478"],
        pre_shot_sec: 2.4,
        post_shot_sec: 0.62,
        drop_ratio: 0.42,
        target_sec: 42.0,
        pre: &["cut"],
        drop: "flash",
        post: &["cut", "cut", "punch", "cut", "bloom_flash", "cut"],
        ramps: true,
        phrase_bursts: true,
        legacy_preset: "movie_edit",
        whoosh_db: -11.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "dark_psych",
        label: "Dark Psych / Sigma",
        tagline: "Full-bleed moody contrast, red+white header, wave-ripple & zoom-blur hits",
        framing: "fill",
        framing_label: "Full 9:16 moody vignette",
        grade_summary: "Dark vignette · crushed shadows · B&W drop option",
        pace_summary: "1.4s → 0.95s hypnotic cuts · bloom & blur hits",
        caption_style_label: "White + crimson serif title & borderless captions",
        swatch: ["#050507", "#1e1f26", "#e62e2d"],
        pre_shot_sec: 2.4,
        post_shot_sec: 0.64,
        drop_ratio: 0.44,
        target_sec: 44.0,
        pre: &["cut"],
        drop: "flash",
        post: &["cut", "cut", "punch", "cut", "zoom_blur", "cut"],
        ramps: false,
        phrase_bursts: false,
        legacy_preset: "dark_psychology",
        whoosh_db: -12.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "anime",
        label: "AMV Impact",
        tagline: "B&W impact frames, rebound swing, chroma hits & rapid beat cuts",
        framing: "fill",
        framing_label: "Full 9:16 action crop",
        grade_summary: "Vibrant saturation · neon glow · 2-frame B&W impact",
        pace_summary: "0.85s tension → 0.45s rapid beat & impact cuts",
        caption_style_label: "Rapid cyan-glow kinetic impact phrases",
        swatch: ["#0c152e", "#78dcff", "#ff6ad5"],
        pre_shot_sec: 1.0,
        post_shot_sec: 0.50,
        drop_ratio: 0.17,
        target_sec: 64.0,
        pre: &["whip_left", "zoom_blur"],
        drop: "flash",
        post: &["rebound_swing", "punch", "flash", "wave_ripple", "zoom_blur", "glitch"],
        ramps: true,
        phrase_bursts: true,
        legacy_preset: "movie_edit",
        whoosh_db: -10.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "smooth",
        label: "Smooth Flow",
        tagline: "Chained rebound swings, wave ripples, mirror whips & fluid spins",
        framing: "fill",
        framing_label: "Full 9:16 seamless crop",
        grade_summary: "Clean filmic warmth · heavy motion blur",
        pace_summary: "1.4s glide → 0.70s fluid match-flow transitions",
        caption_style_label: "Word-by-word clean kinetic reveal",
        swatch: ["#1d1610", "#305248", "#ffcc66"],
        pre_shot_sec: 1.5,
        post_shot_sec: 0.75,
        drop_ratio: 0.17,
        target_sec: 64.0,
        pre: &["zoom_in", "whip_left", "rebound_swing", "spin_cw"],
        drop: "bloom_flash",
        post: &["whip_right", "wave_ripple", "zoom_blur", "spin_ccw", "whip_mirror_v", "zoom_out"],
        ramps: false,
        phrase_bursts: true,
        legacy_preset: "ai_pov",
        whoosh_db: -10.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "aesthetic",
        label: "Sad / Aesthetic",
        tagline: "Full-bleed dreamy halation, bloom dissolves, wave ripple & lyric pops",
        framing: "fill",
        framing_label: "Full 9:16 dreamy bloom grade",
        grade_summary: "Lifted pastel blacks · dreamy bloom · 35mm grain",
        pace_summary: "2.0s holds → 1.15s glowing dissolves & wave ripples",
        caption_style_label: "Soft serif word-by-word borderless lyrics",
        swatch: ["#1d1624", "#705d82", "#ffb6c1"],
        pre_shot_sec: 2.0,
        post_shot_sec: 1.15,
        drop_ratio: 0.17,
        target_sec: 64.0,
        pre: &["bloom_flash", "dissolve", "blur"],
        drop: "bloom_flash",
        post: &["bloom_flash", "wave_ripple", "dissolve", "zoom_out"],
        ramps: false,
        phrase_bursts: false,
        legacy_preset: "dark_psychology",
        whoosh_db: -16.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "hype",
        label: "Hype / Sports",
        tagline: "Every-beat zoom punches, rebound swings, RGB split & flash strobes",
        framing: "fill",
        framing_label: "Full 9:16 dynamic crop",
        grade_summary: "Punchy contrast · vivid color · RGB split",
        pace_summary: "0.85s build → 0.45s high-energy beat punches",
        caption_style_label: "Rapid borderless yellow IMPACT pop words",
        swatch: ["#1f0c06", "#7a1d32", "#ffe600"],
        pre_shot_sec: 1.8,
        post_shot_sec: 0.48,
        drop_ratio: 0.54,
        target_sec: 48.0,
        pre: &["cut", "whip_left", "zoom_blur"],
        drop: "flash",
        post: &["punch", "flash", "zoom_blur", "whip_left", "bloom_flash", "zoom_in"],
        ramps: false,
        phrase_bursts: true,
        legacy_preset: "movie_edit",
        whoosh_db: -10.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "horror",
        label: "Horror Dread",
        tagline: "Crushed blacks, mirror-whip stings, wave ripple & drop shatter",
        framing: "fill",
        framing_label: "Full 9:16 dark crushed vignette",
        grade_summary: "Desaturated cold rust/teal · deep crushed shadows",
        pace_summary: "1.8s eerie hold → 0.50s strobe & glitch shatter",
        caption_style_label: "Atmospheric crimson hook (optional warning)",
        swatch: ["#050607", "#232a28", "#dc1e1e"],
        pre_shot_sec: 1.8,
        post_shot_sec: 0.58,
        drop_ratio: 0.17,
        target_sec: 64.0,
        pre: &["dip", "dissolve"],
        drop: "glitch",
        post: &["glitch", "wave_ripple", "whip_mirror_v", "zoom_blur", "flash"],
        ramps: false,
        phrase_bursts: true,
        legacy_preset: "horror_edit",
        whoosh_db: -12.0,
        sting_on_drop: true,
    },
    EditStyle {
        id: "story",
        label: "Story / POV",
        tagline: "Full-bleed fast-changing cuts, rebound swings, wave ripples & pop captions",
        framing: "fill",
        framing_label: "Full 9:16 portrait crop",
        grade_summary: "Natural vivid contrast · spring camera life",
        pace_summary: "1.2s hook → 0.75s animated cuts & whips",
        caption_style_label: "Rapid glowing center pop-phrases + premise tag",
        swatch: ["#121622", "#35496e", "#b078ff"],
        pre_shot_sec: 1.4,
        post_shot_sec: 0.80,
        drop_ratio: 0.17,
        target_sec: 68.0,
        pre: &["rebound_swing", "whip_left", "zoom_in"],
        drop: "bloom_flash",
        post: &["whip_right", "wave_ripple", "zoom_blur", "punch", "whip_mirror_v"],
        ramps: false,
        phrase_bursts: true,
        legacy_preset: "ai_pov",
        whoosh_db: -13.0,
        sting_on_drop: false,
    },
    EditStyle {
        id: "meme",
        label: "Meme / Brainrot",
        tagline: "Chaotic punch zooms, split slides, tilt snaps & rapid IMPACT pops",
        framing: "fill",
        framing_label: "Full 9:16 punch crop",
        grade_summary: "High saturation · sharp contrast · zero dead air",
        pace_summary: "0.75s → 0.42s chaotic punches & whip snaps",
        caption_style_label: "Rapid borderless yellow IMPACT pop words",
        swatch: ["#112109", "#3b5c1c", "#ffff00"],
        pre_shot_sec: 0.8,
        post_shot_sec: 0.45,
        drop_ratio: 0.22,
        target_sec: 36.0,
        pre: &["punch", "rebound_swing"],
        drop: "punch",
        post: &["punch", "split_slide", "zoom_blur", "spin_cw", "whip_mirror_h"],
        ramps: false,
        phrase_bursts: true,
        legacy_preset: "ai_pov",
        whoosh_db: -9.0,
        sting_on_drop: false,
    },
];

pub fn style_by_id(id: &str) -> &'static EditStyle {
    let key = id.trim().to_lowercase();
    let key = match key.as_str() {
        "amv" => "anime",
        "sports" | "gym" => "hype",
        "travel" | "transitions" => "smooth",
        "movie" | "movie_edit" | "tv" | "cinema" => "cinematic",
        "dark_psychology" | "dark-psych" | "sigma" | "stoic" | "stoicism" => "dark_psych",
        "brainrot" | "funny" => "meme",
        "pov" | "ai_pov" => "story",
        "phonk" => "velocity",
        "channel" | "character" | "char_edit" | "edit" => "edit_velocity",
        "badass" | "villain" => "edit_badass",
        "emotional" | "sad_edit" => "edit_emotional",
        "flow" | "amv_flow" => "edit_flow",
        "showcase" | "aidyxz" | "aiden" | "character_showcase" => "edit_showcase",
        "sad" | "lofi" => "aesthetic",
        other => other,
    }
    .to_string();
    EDIT_STYLES
        .iter()
        .find(|s| s.id == key)
        .or_else(|| EDIT_STYLES.iter().find(|s| s.id == "velocity"))
        .unwrap_or(&EDIT_STYLES[0])
}

/// Infer an edit style from a free-text brief.
pub fn infer_style(text: &str) -> Option<&'static str> {
    let l = text.to_lowercase();
    let pairs: &[(&[&str], &str)] = &[
        (&["aidyxz", "aiden", "showcase edit", "character showcase"], "edit_showcase"),
        (&["character edit", "channel edit", "edit channel", "fan edit", "xenoz"], "edit_velocity"),
        (&["badass", "villain", "built different"], "edit_badass"),
        (&["sad edit", "emotional edit", "character arc"], "edit_emotional"),
        (&["flow amv", "amv flow"], "edit_flow"),
        (&["dark psych", "dark_psych", "sigma", "stoic", "psychology", "manipulat"], "dark_psych"),
        (&["velocity", "phonk", "speed ramp", "speedramp"], "velocity"),
        (&["smooth", "transition", "travel", "vlog", "trip"], "smooth"),
        (&["hype", "sport", "gym", "football", "nba", "goal"], "hype"),
        (&["aesthetic", "dreamy", "soft", "lofi", "vibe", "sad", "nostalg"], "aesthetic"),
        (&["anime", "amv", "manga"], "anime"),
        (&["horror", "scary", "creepy", "dread"], "horror"),
        (&["meme", "brainrot", "funny", "shitpost"], "meme"),
        (&["story", "pov", "storytime", "narrat"], "story"),
        (&["cinematic", "movie", "film", "series", "tv show", "trailer", "dialogue"], "cinematic"),
    ];
    for (keys, id) in pairs {
        if keys.iter().any(|k| l.contains(k)) {
            return Some(id);
        }
    }
    None
}

fn base_transition_sec(kind: &str) -> f64 {
    match kind {
        "cut" | "punch" => 0.0,
        "zoom_in" => 0.32,
        "zoom_out" => 0.34,
        "zoom_blur" => 0.28,
        "pip_zoom" => 0.34,
        "rebound_swing" => 0.32,
        "wave_ripple" => 0.36,
        "bloom_flash" => 0.30,
        "split_slide" => 0.26,
        "whip_left" | "whip_right" | "whip_up" | "whip_down" => 0.24,
        "whip_mirror_v" | "whip_mirror_h" => 0.28,
        "spin_cw" | "spin_ccw" => 0.38,
        "flash" => 0.28,
        "dissolve" => 0.45,
        "luma_glow" => 0.52,
        "dip" => 0.45,
        "glitch" => 0.22,
        "blur" => 0.42,
        _ => 0.3,
    }
}

fn wants_whoosh(kind: &str) -> bool {
    kind.starts_with("zoom")
        || kind.starts_with("whip")
        || kind.starts_with("spin")
        || matches!(kind, "pip_zoom" | "rebound_swing" | "wave_ripple" | "split_slide")
}

/// Peak (loudest 10ms window) offset of a 16-bit PCM WAV, so a whoosh's peak can land
/// exactly on the cut instead of its start.
pub fn wav_peak_offset_sec(path: &str) -> Option<(f64, f64)> {
    let bytes = std::fs::read(Path::new(path)).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" {
        return None;
    }
    let mut pos = 12;
    let (mut sr, mut ch, mut bits) = (48_000u32, 2u16, 16u16);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            ch = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]);
            sr = u32::from_le_bytes([bytes[body + 4], bytes[body + 5], bytes[body + 6], bytes[body + 7]]);
            bits = u16::from_le_bytes([bytes[body + 14], bytes[body + 15]]);
        } else if id == b"data" {
            if bits != 16 || ch == 0 {
                return None;
            }
            let end = (body + sz).min(bytes.len());
            let data = &bytes[body..end];
            let frame_bytes = 2 * ch as usize;
            let frames = data.len() / frame_bytes;
            let win = (sr as usize / 100).max(1);
            let (mut best_i, mut best_e, mut acc) = (0usize, 0f64, 0f64);
            let mut energies = Vec::with_capacity(frames);
            for f in 0..frames {
                let o = f * frame_bytes;
                let s = i16::from_le_bytes([data[o], data[o + 1]]) as f64;
                energies.push(s * s);
            }
            for i in 0..frames {
                acc += energies[i];
                if i >= win {
                    acc -= energies[i - win];
                }
                if acc > best_e {
                    best_e = acc;
                    best_i = i.saturating_sub(win / 2);
                }
            }
            return Some((best_i as f64 / sr as f64, frames as f64 / sr as f64));
        }
        pos = body + sz + (sz & 1);
    }
    None
}

pub struct MusicBed<'a> {
    pub probe: &'a VideoProbe,
    /// Where in the song the edit starts.
    pub offset_sec: f64,
    /// Detected drop in song time (if any).
    pub drop_song_sec: Option<f64>,
}

/// Choose where in the song the edit should start so the song's drop lands at the
/// style's drop position.
pub fn choose_music_offset(song_dur: f64, drop_song: Option<f64>, target: f64, drop_ratio: f64) -> f64 {
    let max_off = (song_dur - target).max(0.0);
    match drop_song {
        Some(d) => (d - drop_ratio * target).clamp(0.0, max_off),
        None => (song_dur * 0.25).min(max_off).max(0.0),
    }
}

pub struct PlanInputs<'a> {
    pub sheet: &'a ClipSheet,
    pub probes: &'a [VideoProbe],
    pub music: Option<MusicBed<'a>>,
    pub analysis: &'a AudioAnalysis,
    pub style: &'static EditStyle,
    pub selected: Option<&'a [usize]>,
    pub target_sec: f64,
    pub sfx: &'a SfxBankPaths,
    pub name: String,
    pub dialogue_hook: bool,
    pub framing_override: Option<&'a str>,
    pub animation_level: Option<&'a str>,
    pub top_title: Option<&'a str>,
    pub bottom_tag: Option<&'a str>,
    pub caption_anim: Option<&'a str>,
    pub story_beats: &'a [DialogueBeat],
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Pre,
    Drop,
    Post,
}

fn round_ms(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn normalize_fps(fps: f64) -> f64 {
    if fps > 1.0 { fps } else { 30.0 }
}

pub fn plan_edit(inp: PlanInputs) -> TimelineIR {
    let (canvas_w, canvas_h) = canvas_dims_for_probes(inp.probes);
    let seq_w = canvas_w as f64;
    let seq_h = canvas_h as f64;
    let style = inp.style;
    let offset = inp.music.as_ref().map(|m| m.offset_sec).unwrap_or(0.0);
    let song_room = inp
        .music
        .as_ref()
        .map(|m| (m.probe.duration_sec - offset).max(4.0))
        .unwrap_or(f64::MAX);
    let wanted_total = inp.target_sec.clamp(6.0, 180.0);
    // Honor full target duration (up to 180s); extend short audio smoothly in the A1 builder if needed
    let total = if inp.music.is_some() && song_room >= 45.0 {
        wanted_total
    } else {
        wanted_total.min(song_room).max(4.0)
    };

    // ---- beat grid in timeline time ------------------------------------------------
    let mut beats: Vec<f64> = inp
        .analysis
        .beats_sec
        .iter()
        .map(|b| b - offset)
        .filter(|b| *b > 0.05 && *b < total - 0.05)
        .collect();
    let bpm = if inp.analysis.bpm > 40.0 { inp.analysis.bpm } else { 120.0 };
    if beats.len() < 4 {
        let step = 60.0 / bpm;
        beats = (1..).map(|i| i as f64 * step).take_while(|t| *t < total - 0.05).collect();
    }
    let beat_len = {
        let mut d: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).filter(|x| *x > 0.15).collect();
        d.sort_by(|a, b| a.total_cmp(b));
        d.get(d.len() / 2).copied().unwrap_or(60.0 / bpm).clamp(0.25, 1.2)
    };

    // ---- drop -------------------------------------------------------------------------
    // Viral Scene-to-Drop mode: play the ENTIRE continuous scene (24s-46s, ~80-86% of edit),
    // then drop into ONLY a tight 6.5-9.0s hero payoff montage (never 30s of endless flashing cuts!).
    let single_scene_drop = if inp.dialogue_hook
        && inp.story_beats.len() == 1
        && inp.story_beats[0].duration_sec >= 8.0
    {
        // Give +0.60s tail room so the final spoken syllable NEVER clips before the drop beat
        Some((inp.story_beats[0].duration_sec + 0.60).clamp(8.5, (total - 6.0).max(8.5)))
    } else {
        None
    };
    let wanted_drop = single_scene_drop.unwrap_or_else(|| {
        inp.music
            .as_ref()
            .and_then(|m| m.drop_song_sec)
            .map(|d| d - offset)
            .filter(|d| *d > 1.2 && *d < total - 1.5)
            .unwrap_or(style.drop_ratio * total)
    });
    let kd = beats
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - wanted_drop).abs().total_cmp(&(b.1 - wanted_drop).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let drop = beats.get(kd).copied().unwrap_or(wanted_drop);

    // ---- cut grid anchored on the drop -------------------------------------------
    let quantize = |target: f64| -> usize {
        let ratio = (target / beat_len).max(0.5);
        [1usize, 2, 4, 8]
            .into_iter()
            .min_by(|a, b| ((*a as f64).log2() - ratio.log2()).abs().total_cmp(&((*b as f64).log2() - ratio.log2()).abs()))
            .unwrap_or(2)
    };
    let beats_pre = quantize(style.pre_shot_sec);
    let beats_post = quantize(style.post_shot_sec);
    let mut cut_times: Vec<f64> = Vec::new();
    let mut k = kd as isize;
    while k >= 0 {
        let t = beats[k as usize];
        if t >= 0.9 {
            cut_times.push(t);
        }
        k -= beats_pre.max(1) as isize;
    }
    let mut k = kd + beats_post.max(1);
    let mut since_phrase = 0usize;
    let extra_half_cuts = matches!(inp.animation_level, Some("hyper") | None)
        && style.post_shot_sec < beat_len * 0.95
        && beats_post == 1;
    while k < beats.len() {
        let t = beats[k];
        if t > total - 0.7 {
            break;
        }
        since_phrase += beats_post.max(1);
        if extra_half_cuts && (since_phrase % 2 == 0) {
            let half = t - beat_len * 0.5;
            if half > drop + 0.3 {
                cut_times.push(half);
            }
        } else if style.phrase_bursts && since_phrase >= 8 && beats_post <= 2 {
            let half = t - beat_len * 0.5;
            if half > drop + 0.3 {
                cut_times.push(half);
            }
            since_phrase = 0;
        }
        cut_times.push(t);
        k += beats_post.max(1);
    }
    cut_times.sort_by(|a, b| a.total_cmp(b));
    cut_times.dedup_by(|a, b| (*a - *b).abs() < 0.20);

    // ---- multi-act dialogue story anchors (Act 1 setup + 1-3 coherent post-drop turns) ----
    let asset0_has_audio = inp.probes.first().map(|p| p.has_audio).unwrap_or(false);
    let a0_dur = inp.probes.first().map(|p| p.duration_sec).unwrap_or(60.0).max(0.1);
    let use_story_dialogue = inp.dialogue_hook && asset0_has_audio && !inp.story_beats.is_empty();

    let mut chosen_beats: Vec<&DialogueBeat> = Vec::new();
    if use_story_dialogue {
        let mut sorted: Vec<&DialogueBeat> = inp.story_beats.iter().collect();
        // If AI/fallback already ordered beats chronologically, keep that story progression
        let is_chrono = sorted.windows(2).all(|w| w[0].start_sec <= w[1].start_sec);
        if !is_chrono {
            sorted.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        }
        let max_acts = if total >= 45.0 { 4 } else { 2 };
        // Prefer beats fitting Act 1 (~3s..drop+1) first, then up to 3 subsequent coherent beats
        if let Some(b0) = sorted
            .iter()
            .copied()
            .find(|b| b.duration_sec <= (drop + 1.5).max(3.5))
            .or_else(|| sorted.first().copied())
        {
            chosen_beats.push(b0);
            for b in sorted.into_iter() {
                if chosen_beats.len() >= max_acts {
                    break;
                }
                if (b.start_sec - b0.start_sec).abs() < 2.0 {
                    continue;
                }
                let overlaps = chosen_beats.iter().any(|c| !(b.end_sec <= c.start_sec - 2.0 || b.start_sec >= c.end_sec + 2.0));
                if !overlaps {
                    chosen_beats.push(b);
                }
            }
        }
        chosen_beats.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    }

    // slot boundaries (coalesce continuous spoken windows on Act 1 + post-drop dialogue acts)
    let mut bounds = vec![0.0];
    bounds.extend(cut_times.iter().copied().filter(|t| *t > 0.3 && *t < total - 0.3));
    bounds.push(total);

    struct StoryWindowSpec {
        tl_start: f64,
        tl_end: f64,
        src_in: f64,
        act_idx: usize,
    }
    let mut story_windows: Vec<StoryWindowSpec> = Vec::new();

    if let Some(b0) = chosen_beats.first().copied() {
        // Keep the entire pre-drop dialogue scene (0..drop) as ONE continuous V1 clip:
        // `shot_tracker.py` detects every REAL internal TV camera cut inside it and hard-resets
        // the virtual camera on the exact frame of each TV cut (no artificial mid-sentence splits!).
        bounds.retain(|t| *t <= 0.05 || *t >= drop - 0.05);
        let b0_len = b0.duration_sec.min(drop).max(0.5);
        let lead = if drop > b0_len + 0.35 { ((drop - b0_len) * 0.40).min(0.35) } else { 0.06 };
        let src_in0 = (b0.start_sec - lead).clamp(0.0, (a0_dur - drop - 0.1).max(0.0));
        story_windows.push(StoryWindowSpec {
            tl_start: 0.0,
            tl_end: drop,
            src_in: src_in0,
            act_idx: 0,
        });

        let post_beats = &chosen_beats[1..];
        let post_span = (total - drop).max(1.0);
        let first_post_floor = drop + if post_span >= 30.0 { 5.2 } else { (post_span * 0.38).max(2.2) };
        let mut prev_window_end = first_post_floor - 3.0;
        let k_count = post_beats.len();

        for (k_i, pb) in post_beats.iter().copied().enumerate() {
            let frac = (k_i as f64 + 0.65) / (k_count as f64 + 0.45);
            let zone_target = if k_i + 1 == k_count && k_count >= 2 && pb.duration_sec <= 4.5 && total >= 45.0 {
                // Place final short cold button cleanly near end of edit
                (total - pb.duration_sec.clamp(2.0, 4.2) - 0.8).max(prev_window_end + 3.2)
            } else {
                (drop + post_span * frac * 0.86).max(prev_window_end + 3.6)
            };
            let post_end_limit = if k_i + 1 == k_count { total - 0.4 } else { total - 2.2 };
            let target_len = (pb.duration_sec + 0.25).clamp(1.6, if total >= 45.0 { 11.5 } else { 3.8 });

            if let Some(p0_idx) = bounds.iter().position(|t| *t >= zone_target && *t < post_end_limit - 1.4) {
                let p_st = bounds[p0_idx];
                let mut p_end_idx = p0_idx + 1;
                while p_end_idx + 1 < bounds.len()
                    && bounds[p_end_idx] - p_st < target_len - 0.15
                    && bounds[p_end_idx + 1] <= post_end_limit
                {
                    p_end_idx += 1;
                }
                let p_en = bounds[p_end_idx];
                if p_en - p_st >= 1.35 && p_en <= post_end_limit + 0.05 {
                    // Retain up to 1-2 gentle visual cuts inside long spoken acts (invisible cuts, never ripping words)
                    let inner: Vec<f64> = bounds[p0_idx + 1..p_end_idx].to_vec();
                    let wlen = p_en - p_st;
                    let keep_n = if wlen >= 7.0 { 2usize } else if wlen >= 3.2 { 1usize } else { 0usize };
                    let mut keeps: Vec<f64> = Vec::new();
                    if keep_n > 0 && !inner.is_empty() {
                        for j in 1..=keep_n {
                            let idx = (j * inner.len()) / (keep_n + 1);
                            keeps.push(inner[idx.min(inner.len() - 1)]);
                        }
                    }
                    bounds.retain(|t| {
                        *t <= p_st + 1e-4
                            || *t >= p_en - 1e-4
                            || keeps.iter().any(|m| (*t - *m).abs() < 1e-4)
                    });
                    let src_in_k = (pb.start_sec - 0.12).clamp(0.0, (a0_dur - (p_en - p_st) - 0.1).max(0.0));
                    story_windows.push(StoryWindowSpec {
                        tl_start: p_st,
                        tl_end: p_en,
                        src_in: src_in_k,
                        act_idx: k_i + 1,
                    });
                    prev_window_end = p_en;
                }
            }
        }
    }

    let slots: Vec<(f64, f64, Phase)> = bounds
        .windows(2)
        .map(|w| {
            let ph = if (w[0] - drop).abs() < 0.05 {
                Phase::Drop
            } else if w[0] < drop {
                Phase::Pre
            } else {
                Phase::Post
            };
            (w[0], w[1], ph)
        })
        .collect();

    // ---- assets -----------------------------------------------------------------------
    let mut assets: Vec<MediaAsset> = inp
        .probes
        .iter()
        .enumerate()
        .map(|(i, p)| MediaAsset {
            id: format!("asset-src-{}", i),
            name: p.filename.clone(),
            path: p.path.clone(),
            media_type: if p.duration_sec <= 0.05 { MediaType::Image } else { MediaType::Video },
            duration_sec: p.duration_sec.max(0.1),
            fps: normalize_fps(p.fps),
            width: p.width.max(16),
            height: p.height.max(16),
            has_audio: p.has_audio,
            sample_rate: p.sample_rate.max(48_000),
            audio_channels: p.audio_channels.max(2),
        })
        .collect();

    // ---- shot ordering ----------------------------------------------------------------
    let cands: &[HeroCandidate] = &inp.sheet.candidates;
    let order: Vec<usize> = if let Some(sel) = inp.selected.filter(|s| !s.is_empty()) {
        sel.iter().copied().filter(|i| *i < cands.len()).collect()
    } else {
        Vec::new()
    };
    // Lock the Drop Hero Shot to `cands[0]` when hero_gate already placed the protagonist's
    // largest crisp face close-up at index 0; otherwise pick highest drama + action candidate.
    let hero = if !cands.is_empty() && cands[0].gate == "PASS_FACE" {
        Some(0usize)
    } else {
        (0..cands.len()).max_by(|a, b| {
            let sa = cands[*a].drama_score + if cands[*a].is_peak_action { 0.25 } else { 0.0 };
            let sb = cands[*b].drama_score + if cands[*b].is_peak_action { 0.25 } else { 0.0 };
            sa.total_cmp(&sb)
        })
    };
    let mut pre_pool: Vec<usize> = (0..cands.len()).filter(|i| Some(*i) != hero).collect();
    pre_pool.sort_by(|a, b| {
        let ka = cands[*a].motion_score - cands[*a].contrast_score * 0.3;
        let kb = cands[*b].motion_score - cands[*b].contrast_score * 0.3;
        ka.total_cmp(&kb)
    });
    let mut post_pool = pre_pool.clone();
    post_pool.sort_by(|a, b| {
        let ka = cands[*a].motion_score + cands[*a].drama_score * 0.6;
        let kb = cands[*b].motion_score + cands[*b].drama_score * 0.6;
        kb.total_cmp(&ka)
    });

    let mut used: HashMap<usize, usize> = HashMap::new();
    let mut picks: Vec<Option<usize>> = Vec::with_capacity(slots.len());
    let mut last: Option<usize> = None;
    let mut ord_i = 0usize;
    for (_, _, ph) in &slots {
        let pick = if ord_i < order.len() {
            let p = order[ord_i];
            ord_i += 1;
            Some(p)
        } else if *ph == Phase::Drop && hero.is_some() && !used.contains_key(&hero.unwrap()) {
            hero
        } else {
            let pool = if *ph == Phase::Pre { &pre_pool } else { &post_pool };
            let min_use = pool.iter().map(|i| used.get(i).copied().unwrap_or(0)).min().unwrap_or(0);
            pool.iter()
                .copied()
                .find(|i| used.get(i).copied().unwrap_or(0) == min_use && Some(*i) != last)
                .or_else(|| pool.first().copied())
                .or(hero)
        };
        if let Some(p) = pick {
            *used.entry(p).or_insert(0) += 1;
        }
        last = pick;
        picks.push(pick);
    }

    // ---- V1 clips ---------------------------------------------------------------------
    let drifts_calm = ["push_in", "pull_out", "push_in", "pan_left", "push_in", "pan_right"];
    let drifts_hype = ["push_in", "push_in", "pan_left", "push_in", "pan_right", "pull_out"];
    let mut clips: Vec<ClipItem> = Vec::new();
    let mut clip_fx = serde_json::Map::new();
    let mut reuse_count: HashMap<usize, usize> = HashMap::new();
    let mut ramp_toggle = false;
    for (i, ((st, en, ph), pick)) in slots.iter().zip(picks.iter()).enumerate() {
        let d = (en - st).max(0.05);
        let sw_match = story_windows
            .iter()
            .find(|sw| *st >= sw.tl_start - 0.01 && *en <= sw.tl_end + 0.01);
        let is_spoken_slot = sw_match.is_some();

        let (asset_idx, src_in, src_out, label) = if let Some(sw) = sw_match {
            let si = (sw.src_in + (*st - sw.tl_start)).clamp(0.0, (a0_dur - d).max(0.0));
            (0usize, si, (si + d).min(a0_dur), format!("story_act{} · dialogue", sw.act_idx + 1))
        } else {
            match pick.and_then(|p| cands.get(p).map(|c| (p, c))) {
                Some((pi, c)) => {
                    let probe = &inp.probes[c.asset_index.min(inp.probes.len().saturating_sub(1))];
                    let a_dur = probe.duration_sec.max(0.1);
                    let reuse = *reuse_count.entry(pi).or_insert(0);
                    *reuse_count.get_mut(&pi).unwrap() += 1;
                    let center = (c.start_sec + c.end_sec) * 0.5 + reuse as f64 * c.duration_sec.max(1.0) * 0.6;
                    let (si, so) = if a_dur <= d + 0.6 {
                        (0.0, a_dur)
                    } else {
                        let si = (center - d * 0.5).clamp(0.3, a_dur - d - 0.3);
                        (si, si + d)
                    };
                    (c.asset_index, si, so, format!("{} · {}", c.mood, c.framing))
                }
                None => {
                    let probe = &inp.probes[i % inp.probes.len().max(1)];
                    let a_dur = probe.duration_sec.max(0.1);
                    let si = ((i as f64 * 3.7) % (a_dur - d).max(0.1)).max(0.0);
                    (i % inp.probes.len().max(1), si, (si + d).min(a_dur), "fallback".to_string())
                }
            }
        };
        let asset = &assets[asset_idx.min(assets.len() - 1)];
        let cover = (seq_w / asset.width as f64).max(seq_h / asset.height as f64) * 100.0;
        let ramp = !is_spoken_slot
            && style.ramps
            && d >= 0.85
            && match ph {
                Phase::Drop => true,
                Phase::Post => {
                    ramp_toggle = !ramp_toggle;
                    ramp_toggle
                }
                Phase::Pre => false,
            };
        let drift = if matches!(ph, Phase::Pre) {
            drifts_calm[i % drifts_calm.len()]
        } else {
            drifts_hype[i % drifts_hype.len()]
        };
        let id = format!("v1-{:02}", i + 1);
        clip_fx.insert(id.clone(), json!({ "ramp": ramp, "drift": drift }));
        clips.push(ClipItem {
            id,
            name: format!("Shot {:02}", i + 1),
            asset_id: asset.id.clone(),
            start_sec: round_ms(*st),
            end_sec: round_ms(*en),
            source_in_sec: round_ms(src_in),
            source_out_sec: round_ms(src_out.max(src_in + 0.05)),
            speed: round_ms(((src_out - src_in) / d).clamp(0.1, 4.0)),
            motion: Some(MotionTransform {
                scale: cover,
                center_x: 0.0,
                center_y: 0.0,
                rotation: 0.0,
                scale_keyframes: vec![
                    ScalarKeyframe { time_sec: 0.0, value: round_ms(cover) },
                    ScalarKeyframe {
                        time_sec: round_ms(d),
                        value: round_ms(cover * if drift == "pull_out" { 0.97 } else { 1.06 }),
                    },
                ],
                position_keyframes: vec![],
            }),
            opacity: Some(100.0),
            volume_db: Some(-60.0),
            label: Some(label),
            notes: Some(format!(
                "{} phase{}",
                match ph {
                    Phase::Pre => "build-up",
                    Phase::Drop => "DROP hero",
                    Phase::Post => "post-drop",
                },
                if ramp { " · velocity ramp" } else { "" }
            )),
            linked_clip_id: None,
        });
    }

    // ---- transitions ------------------------------------------------------------------
    let tempo_scale = (beat_len / 0.5).clamp(0.75, 1.25);
    let mut fx_cuts: Vec<serde_json::Value> = Vec::new();
    let mut v1_transitions: Vec<TransitionItem> = Vec::new();
    let (mut pi, mut qi) = (0usize, 0usize);
    let mut prev_kind = "";
    for i in 1..clips.len() {
        let t = clips[i].start_sec;
        let ph = slots[i].2;
        let continuous_speech_cut = clips[i - 1]
            .label
            .as_deref()
            .zip(clips[i].label.as_deref())
            .map(|(la, lb)| {
                la == lb
                    && la.contains("dialogue")
                    && (clips[i].source_in_sec - clips[i - 1].source_out_sec).abs() < 0.08
            })
            .unwrap_or(false);
        let mut kind = if continuous_speech_cut {
            "cut"
        } else {
            match ph {
                Phase::Drop => style.drop,
                Phase::Pre => {
                    let k = style.pre[pi % style.pre.len()];
                    pi += 1;
                    k
                }
                Phase::Post => {
                    let k = style.post[qi % style.post.len()];
                    qi += 1;
                    k
                }
            }
        };
        if !continuous_speech_cut && kind == prev_kind && ph != Phase::Drop {
            let pal = if ph == Phase::Pre { style.pre } else { style.post };
            kind = pal[(pal.iter().position(|k| *k == kind).unwrap_or(0) + 1) % pal.len()];
        }
        prev_kind = kind;
        let neighbour = (clips[i - 1].end_sec - clips[i - 1].start_sec).min(clips[i].end_sec - clips[i].start_sec);
        let dur = if continuous_speech_cut {
            0.0
        } else {
            round_ms((base_transition_sec(kind) * tempo_scale).min(neighbour * 0.85))
        };
        fx_cuts.push(json!({ "time_sec": t, "transition": kind, "duration_sec": dur }));
        let pr_kind = match kind {
            "dissolve" | "luma_glow" | "blur" => Some(TransitionKind::CrossDissolve),
            "dip" => Some(TransitionKind::DipToBlack),
            "cut" | "punch" => None,
            _ => Some(TransitionKind::WhipFlash),
        };
        if let Some(k) = pr_kind {
            if dur > 0.05 {
                v1_transitions.push(TransitionItem {
                    kind: k,
                    start_sec: round_ms(t - dur * 0.5),
                    end_sec: round_ms(t + dur * 0.5),
                    alignment: "center".into(),
                });
            }
        }
    }

    // ---- audio: music bed (A1) + sound design (A2) ------------------------------------
    let mut audio_tracks: Vec<Track> = Vec::new();
    if let Some(m) = &inp.music {
        let id = "asset-music".to_string();
        assets.push(MediaAsset {
            id: id.clone(),
            name: m.probe.filename.clone(),
            path: m.probe.path.clone(),
            media_type: if m.probe.width == 0 { MediaType::Audio } else { MediaType::Video },
            duration_sec: m.probe.duration_sec.max(0.1),
            fps: if m.probe.fps > 0.0 { normalize_fps(m.probe.fps) } else { SEQ_FPS },
            width: m.probe.width,
            height: m.probe.height,
            has_audio: true,
            sample_rate: m.probe.sample_rate.max(48_000),
            audio_channels: m.probe.audio_channels.max(2),
        });
        let has_intro_dialogue = inp.dialogue_hook
            && clips.first().and_then(|c| assets.iter().find(|a| a.id == c.asset_id)).map(|a| a.has_audio).unwrap_or(false)
            && drop > 0.8;
        let music_clips = if has_intro_dialogue {
            vec![
                ClipItem {
                    id: "a1-music-pre".into(),
                    name: format!("{} (ducked)", m.probe.filename),
                    asset_id: id.clone(),
                    start_sec: 0.0,
                    end_sec: round_ms(drop),
                    source_in_sec: round_ms(m.offset_sec),
                    source_out_sec: round_ms(m.offset_sec + drop),
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(-11.0),
                    label: Some("Music bed (intro duck)".into()),
                    notes: Some("Ducked under opening dialogue hook".into()),
                    linked_clip_id: None,
                },
                ClipItem {
                    id: "a1-music-drop".into(),
                    name: m.probe.filename.clone(),
                    asset_id: id,
                    start_sec: round_ms(drop),
                    end_sec: round_ms(total),
                    source_in_sec: round_ms(m.offset_sec + drop),
                    source_out_sec: round_ms(m.offset_sec + total),
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(0.0),
                    label: Some("Music bed (drop)".into()),
                    notes: Some(format!("Full slam at drop {:.2}s", drop)),
                    linked_clip_id: None,
                },
            ]
        } else {
            vec![ClipItem {
                id: "a1-music".into(),
                name: m.probe.filename.clone(),
                asset_id: id,
                start_sec: 0.0,
                end_sec: round_ms(total),
                source_in_sec: round_ms(m.offset_sec),
                source_out_sec: round_ms(m.offset_sec + total),
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(0.0),
                label: Some("Music bed".into()),
                notes: Some(format!("Song window chosen so the drop lands at {:.2}s", drop)),
                linked_clip_id: None,
            }]
        };
        audio_tracks.push(Track {
            index: 1,
            name: "A1 - Music".into(),
            clips: music_clips,
            transitions: vec![],
        });
    }

    // Synchronized character dialogue on A3: seamless continuous speech acts across the entire narrative
    if inp.dialogue_hook {
        let mut dlg_clips: Vec<ClipItem> = Vec::new();
        if !story_windows.is_empty() {
            for sw in &story_windows {
                let span = (sw.tl_end - sw.tl_start).max(0.05);
                let first_id = clips
                    .iter()
                    .find(|c| c.start_sec >= sw.tl_start - 0.01 && c.end_sec <= sw.tl_end + 0.01)
                    .map(|c| c.id.clone());
                let src_in_s = round_ms(sw.src_in);
                let src_out_s = round_ms((sw.src_in + span).min(a0_dur));
                dlg_clips.push(ClipItem {
                    id: format!("a3-dlg-act{}", sw.act_idx + 1),
                    name: format!("Dialogue Act {}", sw.act_idx + 1),
                    asset_id: "asset-src-0".into(),
                    start_sec: round_ms(sw.tl_start),
                    end_sec: round_ms(sw.tl_end),
                    source_in_sec: src_in_s,
                    source_out_sec: src_out_s,
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(if sw.act_idx == 0 { 3.2 } else { 3.8 }),
                    label: Some(format!("Dialogue act {}", sw.act_idx + 1)),
                    notes: Some("Continuous character dialogue scene".into()),
                    linked_clip_id: first_id,
                });
            }
        } else {
            // Fallback when no SRT subtitles exist: keep pre-drop original clip dialogue on A3
            for (idx, c) in clips
                .iter()
                .take_while(|c| c.start_sec < drop - 0.15)
                .filter(|c| assets.iter().find(|a| a.id == c.asset_id).map(|a| a.has_audio).unwrap_or(false))
                .filter(|c| (c.speed - 1.0).abs() < 0.35)
                .enumerate()
            {
                let end_t = c.end_sec.min(drop);
                let span = ((end_t - c.start_sec) * c.speed).max(0.05);
                dlg_clips.push(ClipItem {
                    id: format!("a3-dlg-{}", idx + 1),
                    name: format!("Dialogue {}", idx + 1),
                    asset_id: c.asset_id.clone(),
                    start_sec: c.start_sec,
                    end_sec: round_ms(end_t),
                    source_in_sec: c.source_in_sec,
                    source_out_sec: round_ms(c.source_in_sec + span),
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(2.0),
                    label: Some("Dialogue hook".into()),
                    notes: Some("Synchronized pre-drop spoken hook".into()),
                    linked_clip_id: Some(c.id.clone()),
                });
            }
        }
        if !dlg_clips.is_empty() {
            audio_tracks.push(Track {
                index: audio_tracks.len() + 1,
                name: format!("A{} - Dialogue", audio_tracks.len() + 1),
                clips: dlg_clips,
                transitions: vec![],
            });
        }
    }

    let mut sfx_clips: Vec<ClipItem> = Vec::new();
    let mut sfx_assets: Vec<(String, String, f64)> = Vec::new();
    let mut add_sfx = |kind: &str, path: &Option<String>, start: f64, vol: f64, why: &str| {
        let Some(p) = path else { return };
        let (_, len) = wav_peak_offset_sec(p).unwrap_or((0.0, 1.0));
        let id = format!("sfx-{}", kind);
        if !sfx_assets.iter().any(|(i, _, _)| i == &id) {
            sfx_assets.push((id.clone(), p.clone(), len));
        }
        let st = start.max(0.0);
        let en = (start + len).min(total);
        if en - st < 0.05 {
            return;
        }
        let src_in = (st - start).max(0.0);
        sfx_clips.push(ClipItem {
            id: format!("a2-{:02}-{}", sfx_clips.len() + 1, kind),
            name: format!("SFX {}", kind),
            asset_id: id,
            start_sec: round_ms(st),
            end_sec: round_ms(en),
            source_in_sec: round_ms(src_in),
            source_out_sec: round_ms(src_in + (en - st)),
            speed: 1.0,
            motion: None,
            opacity: None,
            volume_db: Some(vol),
            label: Some(kind.to_string()),
            notes: Some(why.to_string()),
            linked_clip_id: None,
        });
    };
    if let Some(r) = &inp.sfx.riser {
        let (rpeak, rlen) = wav_peak_offset_sec(r).unwrap_or((1.4, 1.5));
        let align = if rpeak > 0.2 { rpeak } else { rlen };
        if drop > align * 0.6 {
            add_sfx("riser", &inp.sfx.riser, drop - align, -7.0, "riser swelling into drop");
        }
    }
    let drop_peak = inp
        .sfx
        .bass_drop
        .as_ref()
        .and_then(|p| wav_peak_offset_sec(p))
        .map(|(pk, _)| pk)
        .unwrap_or(0.05);
    add_sfx("bass_drop", &inp.sfx.bass_drop, drop - drop_peak.min(0.20), -2.5, "real viral drop slam");
    if let Some(sb) = &inp.sfx.sub_boom_ref {
        let (spk, _) = wav_peak_offset_sec(sb).unwrap_or((0.35, 0.65));
        add_sfx("sub_boom_ref", &inp.sfx.sub_boom_ref, drop - spk.min(0.4), -4.5, "harvested sub boom layer");
    }
    if style.sting_on_drop {
        add_sfx("horror_sting", &inp.sfx.horror_sting, drop, -6.0, "scare sting");
    }

    let whoosh_pool: Vec<(&str, &Option<String>)> = [
        ("whoosh", &inp.sfx.whoosh),
        ("whoosh_2", &inp.sfx.whoosh_2),
        ("whoosh_3", &inp.sfx.whoosh_3),
    ]
    .into_iter()
    .filter(|(_, p)| p.is_some())
    .collect();
    let punch_pool: Vec<(&str, &Option<String>)> = [
        ("punch", &inp.sfx.punch),
        ("punch_2", &inp.sfx.punch_2),
        ("shutter", &inp.sfx.shutter),
    ]
    .into_iter()
    .filter(|(_, p)| p.is_some())
    .collect();

    let mut last_sfx_t = -10.0;
    let mut wi = 0usize;
    let mut pi_sfx = 0usize;
    for c in &fx_cuts {
        let kind = c["transition"].as_str().unwrap_or("");
        let t = c["time_sec"].as_f64().unwrap_or(0.0);
        if kind == "cut" || (t - drop).abs() <= 0.25 || t - last_sfx_t < 0.56 {
            continue;
        }
        if kind == "glitch" {
            let pick = inp.sfx.glitch.as_ref().or(inp.sfx.whoosh.as_ref());
            let pk = pick.and_then(|p| wav_peak_offset_sec(p)).map(|(x, _)| x).unwrap_or(0.15);
            add_sfx("glitch", &pick.cloned(), t - pk.min(0.25), style.whoosh_db + 1.0, "electric glitch cut");
            last_sfx_t = t;
        } else if matches!(kind, "punch" | "flash" | "bloom_flash") && !punch_pool.is_empty() {
            let (nm, path_opt) = punch_pool[pi_sfx % punch_pool.len()];
            pi_sfx += 1;
            let pk = path_opt.as_ref().and_then(|p| wav_peak_offset_sec(p)).map(|(x, _)| x).unwrap_or(0.08);
            add_sfx(nm, path_opt, t - pk.min(0.22), style.whoosh_db + 1.5, "beat punch hit");
            last_sfx_t = t;
        } else if matches!(kind, "wave_ripple" | "zoom_blur") && inp.sfx.whoosh_deep.is_some() {
            let pk = inp.sfx.whoosh_deep.as_ref().and_then(|p| wav_peak_offset_sec(p)).map(|(x, _)| x).unwrap_or(0.4);
            add_sfx("whoosh_deep", &inp.sfx.whoosh_deep, t - pk.min(0.5), style.whoosh_db + 0.5, "deep ripple whoosh");
            last_sfx_t = t;
        } else if wants_whoosh(kind) && !whoosh_pool.is_empty() {
            let (nm, path_opt) = whoosh_pool[wi % whoosh_pool.len()];
            wi += 1;
            let pk = path_opt.as_ref().and_then(|p| wav_peak_offset_sec(p)).map(|(x, _)| x).unwrap_or(0.22);
            add_sfx(nm, path_opt, t - pk.min(0.35), style.whoosh_db, "whoosh peak on cut");
            last_sfx_t = t;
        }
    }
    for (id, path, len) in &sfx_assets {
        assets.push(MediaAsset {
            id: id.clone(),
            name: Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            path: path.clone(),
            media_type: MediaType::Audio,
            duration_sec: round_ms(*len),
            fps: SEQ_FPS,
            width: 0,
            height: 0,
            has_audio: true,
            sample_rate: 48_000,
            audio_channels: 2,
        });
    }
    if !sfx_clips.is_empty() {
        sfx_clips.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
        audio_tracks.push(Track {
            index: audio_tracks.len() + 1,
            name: format!("A{} - Sound design", audio_tracks.len() + 1),
            clips: sfx_clips,
            transitions: vec![],
        });
    }

    // ---- markers ------------------------------------------------------------------------
    let mut markers = vec![TimelineMarker {
        name: "DROP".into(),
        comment: format!("{} drop · {:.1} BPM", style.label, bpm),
        time_sec: round_ms(drop),
        color: "red".into(),
    }];
    for (i, b) in beats.iter().enumerate() {
        if i % 4 == 0 {
            markers.push(TimelineMarker {
                name: format!("Beat {}", i + 1),
                comment: "bar".into(),
                time_sec: round_ms(*b),
                color: "green".into(),
            });
        }
    }

    // ---- never slap bordered cards over clips; only honor explicit user image overlays ----
    let anim_level = inp.animation_level.unwrap_or("hyper");
    let fx_overlays: Vec<serde_json::Value> = Vec::new();
    let _ = &cands;

    let framing_effective = inp.framing_override.unwrap_or(style.framing);
    let mut fx_map = serde_json::Map::new();
    fx_map.insert("style".to_string(), json!(style.id));
    fx_map.insert("framing".to_string(), json!(framing_effective));
    fx_map.insert("animation_level".to_string(), json!(anim_level));
    fx_map.insert("drop_sec".to_string(), json!(round_ms(drop)));
    fx_map.insert("bpm".to_string(), json!(bpm));
    fx_map.insert("beats_sec".to_string(), json!(beats.iter().map(|b| round_ms(*b)).collect::<Vec<_>>()));
    fx_map.insert("cuts".to_string(), json!(fx_cuts));
    fx_map.insert("clips".to_string(), json!(clip_fx));
    fx_map.insert("overlays".to_string(), json!(fx_overlays));
    if let Some(ca) = inp.caption_anim {
        fx_map.insert("caption_anim".to_string(), json!(ca));
    }
    if let Some(tt) = inp.top_title.filter(|s| !s.trim().is_empty()) {
        fx_map.insert("top_title".to_string(), json!(tt.trim()));
    }
    if let Some(bt) = inp.bottom_tag.filter(|s| !s.trim().is_empty()) {
        fx_map.insert("bottom_tag".to_string(), json!(bt.trim()));
    }
    let fx = serde_json::Value::Object(fx_map);
    let mut metadata = HashMap::new();
    metadata.insert("fx".to_string(), fx);
    metadata.insert("edit_style".to_string(), json!(style.id));
    metadata.insert("music_offset_sec".to_string(), json!(round_ms(offset)));

    TimelineIR {
        id: uuid::Uuid::new_v4().to_string(),
        name: inp.name,
        width: canvas_w,
        height: canvas_h,
        fps: SEQ_FPS,
        ntsc: false,
        sample_rate: 48_000,
        duration_sec: round_ms(total),
        assets,
        video_tracks: vec![Track { index: 1, name: "V1".into(), clips, transitions: v1_transitions }],
        audio_tracks,
        captions: vec![],
        markers,
        metadata,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AudioAnalysis, VideoProbe};

    fn probe(path: &str, dur: f64, w: u32, h: u32) -> VideoProbe {
        VideoProbe {
            path: path.into(),
            filename: path.into(),
            width: w,
            height: h,
            fps: 24.0,
            duration_sec: dur,
            has_audio: true,
            sample_rate: 48_000,
            audio_channels: 2,
            codec: "h264".into(),
        }
    }

    fn cand(i: usize, start: f64, drama: f64, motion: f64) -> HeroCandidate {
        HeroCandidate {
            asset_index: 0,
            filename: "a".into(),
            start_sec: start,
            end_sec: start + 2.0,
            duration_sec: 2.0,
            drama_score: drama,
            motion_score: motion,
            contrast_score: 0.5,
            avg_luma: 80.0,
            mood: format!("m{}", i),
            framing: "letterbox_16x9".into(),
            is_peak_action: false,
            has_flash: false,
            ..Default::default()
        }
    }

    #[test]
    fn plan_cuts_land_on_drop_and_beats() {
        let probes = vec![probe("src.mp4", 120.0, 1920, 1080)];
        let music = probe("song.mp3", 90.0, 0, 0);
        let sheet = ClipSheet {
            total_source_sec: 120.0,
            source_count: 1,
            candidates: (0..12).map(|i| cand(i, i as f64 * 9.0 + 2.0, (i % 5) as f64 / 5.0, (i % 3) as f64 / 3.0)).collect(),
        };
        let beats: Vec<f64> = (0..180).map(|i| i as f64 * 0.5).collect();
        let analysis = AudioAnalysis {
            bpm: 120.0,
            beats_sec: beats,
            strong_onsets_sec: vec![],
            speech_segments: vec![],
            silence_segments: vec![],
            duration_sec: 90.0,
        };
        let style = style_by_id("velocity");
        let offset = choose_music_offset(90.0, Some(40.0), 18.0, style.drop_ratio);
        let tl = plan_edit(PlanInputs {
            sheet: &sheet,
            probes: &probes,
            music: Some(MusicBed { probe: &music, offset_sec: offset, drop_song_sec: Some(40.0) }),
            analysis: &analysis,
            style,
            selected: None,
            target_sec: 18.0,
            sfx: &SfxBankPaths::default(),
            name: "Test".into(),
            dialogue_hook: false,
            framing_override: None,
            animation_level: None,
            top_title: None,
            bottom_tag: None,
            caption_anim: None,
            story_beats: &[],
        });
        let fx = &tl.metadata["fx"];
        let drop = fx["drop_sec"].as_f64().unwrap();
        assert!((drop - (40.0 - offset)).abs() < 0.26, "drop {} offset {}", drop, offset);
        let v1 = &tl.video_tracks[0].clips;
        assert!(v1.len() >= 6);
        assert!(v1.iter().any(|c| (c.start_sec - drop).abs() < 1e-3), "a cut lands on the drop");
        // contiguous, no gaps
        for w in v1.windows(2) {
            assert!((w[0].end_sec - w[1].start_sec).abs() < 1e-6);
        }
        // every cut is on a beat or half beat of the song (timeline = song - offset)
        for c in v1.iter().skip(1) {
            let song_t = c.start_sec + offset;
            let r = (song_t / 0.25).round() * 0.25;
            assert!((song_t - r).abs() < 0.01, "cut {} off-grid", c.start_sec);
        }
        assert!(v1[0].end_sec >= 0.9, "opening shot too short");
        assert_eq!(tl.audio_tracks[0].clips[0].source_in_sec, (offset * 1000.0).round() / 1000.0);
        assert_eq!(fx["cuts"].as_array().unwrap().len(), v1.len() - 1);
    }

    #[test]
    fn infers_styles() {
        assert_eq!(infer_style("make a phonk velocity edit"), Some("velocity"));
        assert_eq!(infer_style("smooth travel transitions"), Some("smooth"));
        assert_eq!(infer_style("anime AMV"), Some("anime"));
        assert_eq!(style_by_id("amv").id, "anime");
        assert_eq!(style_by_id("nope").id, "velocity");
    }

    #[test]
    fn dialogue_story_mode_adds_act1_and_payoff_a3_tracks() {
        let probes = vec![probe("show.mp4", 180.0, 1920, 1080)];
        let music = probe("song.wav", 60.0, 0, 0);
        let sheet = ClipSheet {
            total_source_sec: 180.0,
            source_count: 1,
            candidates: (0..12).map(|i| cand(i, i as f64 * 12.0 + 3.0, 0.5, 0.5)).collect(),
        };
        let beats: Vec<f64> = (0..120).map(|i| i as f64 * 0.5).collect();
        let analysis = AudioAnalysis {
            bpm: 120.0,
            beats_sec: beats,
            strong_onsets_sec: vec![],
            speech_segments: vec![],
            silence_segments: vec![],
            duration_sec: 60.0,
        };
        let story = vec![
            DialogueBeat {
                start_sec: 19.0,
                end_sec: 22.8,
                duration_sec: 3.8,
                text: "Am I dead? You're wearing my ring.".into(),
                score: 8.5,
                is_exchange: true,
            },
            DialogueBeat {
                start_sec: 104.0,
                end_sec: 107.0,
                duration_sec: 3.0,
                text: "Well, he's trust. I'm arrogance.".into(),
                score: 7.9,
                is_exchange: false,
            },
        ];
        let style = style_by_id("velocity");
        let tl = plan_edit(PlanInputs {
            sheet: &sheet,
            probes: &probes,
            music: Some(MusicBed { probe: &music, offset_sec: 0.0, drop_song_sec: Some(4.0) }),
            analysis: &analysis,
            style,
            selected: None,
            target_sec: 16.0,
            sfx: &SfxBankPaths::default(),
            name: "StoryTest".into(),
            dialogue_hook: true,
            framing_override: None,
            animation_level: None,
            top_title: None,
            bottom_tag: None,
            caption_anim: None,
            story_beats: &story,
        });
        let dlg_track = tl.audio_tracks.iter().find(|t| t.name.contains("Dialogue")).expect("A3 dialogue track");
        assert!(dlg_track.clips.len() >= 2, "expected Act 1 + Payoff dialogue clips, got {}", dlg_track.clips.len());
        assert!((dlg_track.clips[0].source_in_sec - 18.88).abs() < 0.75);
        assert!(dlg_track.clips[1].start_sec >= 4.0);
    }

    #[test]
    fn multi_act_60s_story_mode_allocates_three_dialogue_acts() {
        let probes = vec![probe("ep1.mp4", 900.0, 1920, 1080)];
        let music = probe("phonk_full.wav", 115.0, 0, 0);
        let sheet = ClipSheet {
            total_source_sec: 900.0,
            source_count: 1,
            candidates: (0..24).map(|i| cand(i, i as f64 * 35.0 + 5.0, 0.5, 0.5)).collect(),
        };
        let beats: Vec<f64> = (0..240).map(|i| i as f64 * 0.5).collect();
        let analysis = AudioAnalysis {
            bpm: 120.0,
            beats_sec: beats,
            strong_onsets_sec: vec![],
            speech_segments: vec![],
            silence_segments: vec![],
            duration_sec: 115.0,
        };
        let story = vec![
            DialogueBeat { start_sec: 42.0, end_sec: 51.0, duration_sec: 9.0, text: "Act 1 setup scene.".into(), score: 9.0, is_exchange: true },
            DialogueBeat { start_sec: 210.0, end_sec: 218.5, duration_sec: 8.5, text: "Act 2 escalation turn.".into(), score: 8.8, is_exchange: true },
            DialogueBeat { start_sec: 520.0, end_sec: 528.0, duration_sec: 8.0, text: "Act 3 climax truth.".into(), score: 9.2, is_exchange: true },
            DialogueBeat { start_sec: 760.0, end_sec: 763.0, duration_sec: 3.0, text: "Never again.".into(), score: 8.0, is_exchange: false },
        ];
        let style = style_by_id("velocity");
        let tl = plan_edit(PlanInputs {
            sheet: &sheet,
            probes: &probes,
            music: Some(MusicBed { probe: &music, offset_sec: 0.0, drop_song_sec: Some(11.0) }),
            analysis: &analysis,
            style,
            selected: None,
            target_sec: 64.0,
            sfx: &SfxBankPaths::default(),
            name: "LongStory".into(),
            dialogue_hook: true,
            framing_override: None,
            animation_level: None,
            top_title: None,
            bottom_tag: None,
            caption_anim: None,
            story_beats: &story,
        });
        assert!(tl.duration_sec >= 60.0, "expected >=60s duration, got {}", tl.duration_sec);
        let dlg_track = tl.audio_tracks.iter().find(|t| t.name.contains("Dialogue")).expect("A3 track");
        assert!(dlg_track.clips.len() >= 3, "expected >=3 dialogue acts, got {}", dlg_track.clips.len());
    }
}
