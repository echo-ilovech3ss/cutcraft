use crate::models::{ClipItem, MediaAsset, MediaType, TimelineIR, Track, TransitionKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::fs;
use std::path::Path;

pub const SFX_SAMPLE_RATE: u32 = 48_000;
pub const SFX_CHANNELS: u16 = 2;

const WHOOSH_DUR_SEC: f64 = 0.35;
const BASS_DROP_DUR_SEC: f64 = 0.85;
const RISER_DUR_SEC: f64 = 1.40;
const HORROR_STING_DUR_SEC: f64 = 1.20;

/// Paths to the local SFX bank assets (real studio/harvested WAVs in `assets/sfx/`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SfxBankPaths {
    pub whoosh: Option<String>,
    pub bass_drop: Option<String>,
    pub riser: Option<String>,
    pub horror_sting: Option<String>,
    #[serde(default)]
    pub whoosh_2: Option<String>,
    #[serde(default)]
    pub whoosh_3: Option<String>,
    #[serde(default)]
    pub whoosh_deep: Option<String>,
    #[serde(default)]
    pub punch: Option<String>,
    #[serde(default)]
    pub punch_2: Option<String>,
    #[serde(default)]
    pub sub_boom_ref: Option<String>,
    #[serde(default)]
    pub glitch: Option<String>,
    #[serde(default)]
    pub shutter: Option<String>,
    #[serde(default)]
    pub pop: Option<String>,
}

/// Logical SFX type used when planning automatic sound design cues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfxKind {
    Whoosh,
    BassDrop,
    Riser,
    HorrorSting,
}

impl SfxKind {
    pub fn asset_id(self) -> &'static str {
        match self {
            SfxKind::Whoosh => "sfx-whoosh",
            SfxKind::BassDrop => "sfx-bass-drop",
            SfxKind::Riser => "sfx-riser",
            SfxKind::HorrorSting => "sfx-horror-sting",
        }
    }

    pub fn filename(self) -> &'static str {
        match self {
            SfxKind::Whoosh => "whoosh.wav",
            SfxKind::BassDrop => "bass_drop.wav",
            SfxKind::Riser => "riser.wav",
            SfxKind::HorrorSting => "horror_sting.wav",
        }
    }

    pub fn default_duration_sec(self) -> f64 {
        match self {
            SfxKind::Whoosh => WHOOSH_DUR_SEC,
            SfxKind::BassDrop => BASS_DROP_DUR_SEC,
            SfxKind::Riser => RISER_DUR_SEC,
            SfxKind::HorrorSting => HORROR_STING_DUR_SEC,
        }
    }

    pub fn path_from<'a>(self, bank: &'a SfxBankPaths) -> Option<&'a str> {
        match self {
            SfxKind::Whoosh => bank.whoosh.as_deref(),
            SfxKind::BassDrop => bank.bass_drop.as_deref(),
            SfxKind::Riser => bank.riser.as_deref(),
            SfxKind::HorrorSting => bank.horror_sting.as_deref(),
        }
    }

    fn priority(self) -> u8 {
        match self {
            SfxKind::HorrorSting => 4,
            SfxKind::BassDrop => 3,
            SfxKind::Riser => 2,
            SfxKind::Whoosh => 1,
        }
    }
}

/// Planned SFX placement shared by both Premiere FCP7 XML (`build_sfx_audio_track`)
/// and After Effects ExtendScript (`export_after_effects_jsx`).
#[derive(Debug, Clone)]
pub struct PlannedSfxCue {
    pub kind: SfxKind,
    pub path: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub source_in_sec: f64,
    pub source_out_sec: f64,
    pub volume_db: f64,
    pub label: String,
    pub reason: String,
}

/// Ensures `project_root/assets/sfx/` contains usable 48kHz 16-bit stereo WAV SFX files.
/// Preserves real studio / harvested `.wav` files on disk (`whoosh*.wav`, `bass_drop.wav`,
/// `punch*.wav`, `glitch.wav`, `shutter.wav`, `pop.wav`, `sub_boom_ref.wav`, etc.) and only
/// generates offline test fallbacks inside temp test dirs without assets.
pub fn ensure_sfx_bank(project_root: &Path) -> SfxBankPaths {
    let sfx_dir = project_root.join("assets").join("sfx");
    if let Err(err) = fs::create_dir_all(&sfx_dir) {
        tracing::warn!("Failed to create SFX directory {:?}: {}", sfx_dir, err);
        return SfxBankPaths::default();
    }

    let existing = |name: &str| -> Option<String> {
        let p = sfx_dir.join(name);
        if let Ok(meta) = fs::metadata(&p) {
            if meta.is_file() && meta.len() > 44 {
                return Some(p.to_string_lossy().to_string());
            }
        }
        None
    };

    let whoosh = ensure_single_sfx(&sfx_dir, "whoosh.wav", synth_whoosh);
    let bass_drop = ensure_single_sfx(&sfx_dir, "bass_drop.wav", synth_bass_drop);
    let riser = ensure_single_sfx(&sfx_dir, "riser.wav", synth_riser);
    let horror_sting = ensure_single_sfx(&sfx_dir, "horror_sting.wav", synth_horror_sting);

    SfxBankPaths {
        whoosh,
        bass_drop,
        riser,
        horror_sting,
        whoosh_2: existing("whoosh_2.wav"),
        whoosh_3: existing("whoosh_3.wav"),
        whoosh_deep: existing("whoosh_deep.wav"),
        punch: existing("punch.wav"),
        punch_2: existing("punch_2.wav"),
        sub_boom_ref: existing("sub_boom_ref.wav"),
        glitch: existing("glitch.wav"),
        shutter: existing("shutter.wav"),
        pop: existing("pop.wav"),
    }
}

fn ensure_single_sfx<F>(sfx_dir: &Path, filename: &str, synth_fn: F) -> Option<String>
where
    F: FnOnce() -> Vec<(f32, f32)>,
{
    let file_path = sfx_dir.join(filename);
    if let Ok(meta) = fs::metadata(&file_path) {
        if meta.is_file() && meta.len() > 44 {
            return Some(file_path.to_string_lossy().to_string());
        }
    }

    let samples = synth_fn();
    match write_wav_stereo_16bit(&file_path, SFX_SAMPLE_RATE, &samples) {
        Ok(()) => Some(file_path.to_string_lossy().to_string()),
        Err(err) => {
            tracing::warn!("Failed to synthesize SFX {:?}: {}", file_path, err);
            None
        }
    }
}

/// Plans non-overlapping SFX cues on beat drops, cuts, whip transitions, and tension peaks.
pub fn plan_sfx_cues(
    tl: &TimelineIR,
    style_preset: &str,
    sfx: &SfxBankPaths,
) -> Vec<PlannedSfxCue> {
    let duration = tl.duration_sec.max(0.0);
    if duration <= 0.05 {
        return Vec::new();
    }

    let preset = normalize_preset(style_preset);

    // Pre-probe actual durations for user-supplied WAVs (falls back to built-in durations).
    let mut durations: HashMap<SfxKind, f64> = HashMap::new();
    for kind in [
        SfxKind::Whoosh,
        SfxKind::BassDrop,
        SfxKind::Riser,
        SfxKind::HorrorSting,
    ] {
        if let Some(p) = kind.path_from(sfx) {
            let d = probe_wav_duration_sec(Path::new(p)).unwrap_or_else(|| kind.default_duration_sec());
            durations.insert(kind, d.max(0.08));
        }
    }
    if durations.is_empty() {
        return Vec::new();
    }

    let v1_clips: &[ClipItem] = tl
        .video_tracks
        .first()
        .map(|t| t.clips.as_slice())
        .unwrap_or(&[]);

    // Collect strong beat/drop timestamps from markers.
    let mut beat_times: Vec<f64> = tl
        .markers
        .iter()
        .filter(|m| is_beat_or_drop_marker(&m.name, &m.comment, &m.color))
        .map(|m| m.time_sec)
        .filter(|&t| t >= 0.0 && t <= duration)
        .collect();
    beat_times.sort_by(|a, b| a.total_cmp(b));
    beat_times.dedup_by(|a, b| (*a - *b).abs() < 0.08);

    // Collect whip-flash transition timestamps.
    let mut whip_times: Vec<f64> = Vec::new();
    for track in &tl.video_tracks {
        for tr in &track.transitions {
            if tr.kind == TransitionKind::WhipFlash {
                whip_times.push((tr.start_sec + tr.end_sec) * 0.5);
            }
        }
    }

    let mut raw_cues: Vec<PlannedSfxCue> = Vec::new();
    let mut major_drop_times: Vec<f64> = Vec::new();

    // Helper closure to create a cue if the SFX asset exists.
    let make_cue = |kind: SfxKind,
                    start_sec: f64,
                    max_len: Option<f64>,
                    volume_db: f64,
                    reason: &str|
     -> Option<PlannedSfxCue> {
        let path = kind.path_from(sfx)?.to_string();
        let file_dur = *durations.get(&kind)?;
        let clamped_start = start_sec.clamp(0.0, (duration - 0.05).max(0.0));
        let desired_len = max_len.unwrap_or(file_dur).min(file_dur);
        let end_sec = (clamped_start + desired_len).min(duration);
        let actual_len = end_sec - clamped_start;
        if actual_len < 0.06 {
            return None;
        }
        Some(PlannedSfxCue {
            kind,
            path,
            start_sec: round_ms(clamped_start),
            end_sec: round_ms(end_sec),
            source_in_sec: 0.0,
            source_out_sec: round_ms(actual_len),
            volume_db,
            label: match kind {
                SfxKind::BassDrop => "Rose",
                SfxKind::HorrorSting => "Purple",
                SfxKind::Riser => "Yellow",
                SfxKind::Whoosh => "Cerulean",
            }
            .to_string(),
            reason: reason.to_string(),
        })
    };

    // Spacing rules tuned per style preset so the mix breathes and never sounds cluttered.
    let (bass_gap, whoosh_gap, sting_gap, bass_db, whoosh_db, riser_db, sting_db) = match preset {
        "horror_edit" => (2.4, 0.90, 2.8, -2.5, -5.0, -3.5, -2.0),
        "movie_edit" | "velocity" => (1.8, 0.65, 4.0, -2.0, -4.0, -3.0, -4.0),
        "dark_psychology" | "ai_pov" => (2.5, 1.10, 4.5, -3.5, -6.5, -4.5, -5.0),
        _ => (2.0, 0.75, 4.0, -3.0, -4.5, -3.5, -4.0),
    };

    let mut last_bass_t = -10.0_f64;
    let mut last_whoosh_t = -10.0_f64;
    let mut last_sting_t = -10.0_f64;

    // 1. Evaluate every V1 cut boundary.
    for (idx, clip) in v1_clips.iter().enumerate() {
        let cut_t = clip.start_sec;
        if idx == 0 {
            // Opening impact for dramatic presets when clip starts near 0.
            if matches!(preset, "movie_edit" | "velocity" | "dark_psychology")
                && cut_t <= 0.15
                && duration >= 1.5
            {
                if let Some(c) = make_cue(SfxKind::BassDrop, cut_t, None, bass_db - 1.5, "Opening hook impact") {
                    raw_cues.push(c);
                    last_bass_t = cut_t;
                }
            } else if preset == "horror_edit" && cut_t <= 0.15 && duration >= 1.5 {
                if let Some(c) = make_cue(SfxKind::HorrorSting, cut_t, None, sting_db - 1.0, "Opening horror shock") {
                    raw_cues.push(c);
                    last_sting_t = cut_t;
                }
            }
            continue;
        }

        let near_beat = beat_times.iter().any(|&b| (b - cut_t).abs() <= 0.12);
        let near_whip = whip_times.iter().any(|&w| (w - cut_t).abs() <= 0.15);
        let high_energy = is_high_energy_clip(clip);

        if preset == "horror_edit" && (high_energy || near_beat) && (cut_t - last_sting_t) >= sting_gap {
            if let Some(c) = make_cue(SfxKind::HorrorSting, cut_t, None, sting_db, "Horror cut sting") {
                raw_cues.push(c);
                last_sting_t = cut_t;
                major_drop_times.push(cut_t);
            }
        } else if (near_beat || high_energy) && (cut_t - last_bass_t) >= bass_gap {
            if let Some(c) = make_cue(SfxKind::BassDrop, cut_t, None, bass_db, "Beat-drop cut impact") {
                raw_cues.push(c);
                last_bass_t = cut_t;
                major_drop_times.push(cut_t);
            }
        } else if (near_whip || high_energy || (clip.end_sec - clip.start_sec) <= 1.2)
            && (cut_t - last_whoosh_t) >= whoosh_gap
        {
            // Center the whoosh sweep slightly across the cut boundary for natural motion feel.
            let whoosh_start = (cut_t - 0.14).max(0.0);
            if let Some(c) = make_cue(SfxKind::Whoosh, whoosh_start, None, whoosh_db, "Cut motion whoosh") {
                raw_cues.push(c);
                last_whoosh_t = cut_t;
            }
        }
    }

    // 2. If there were no V1 cuts (e.g. single continuous clip), place hits directly on strong beat markers.
    if v1_clips.len() <= 1 && !beat_times.is_empty() {
        for &bt in &beat_times {
            if preset == "horror_edit" && (bt - last_sting_t) >= sting_gap {
                if let Some(c) = make_cue(SfxKind::HorrorSting, bt, None, sting_db, "Beat marker horror sting") {
                    raw_cues.push(c);
                    last_sting_t = bt;
                    major_drop_times.push(bt);
                }
            } else if (bt - last_bass_t) >= bass_gap {
                if let Some(c) = make_cue(SfxKind::BassDrop, bt, None, bass_db, "Beat marker bass drop") {
                    raw_cues.push(c);
                    last_bass_t = bt;
                    major_drop_times.push(bt);
                }
            }
        }
    }

    // 3. Place a tension riser leading right into the first major drop >= 1.2s in.
    if let Some(&drop_t) = major_drop_times.iter().find(|&&t| t >= 1.2) {
        if let Some(&riser_dur) = durations.get(&SfxKind::Riser) {
            let lead_len = riser_dur.min(drop_t);
            let riser_start = (drop_t - lead_len).max(0.0);
            if let Some(mut c) = make_cue(SfxKind::Riser, riser_start, Some(lead_len), riser_db, "Pre-drop tension riser") {
                // Align source_out to the climax end of the riser if trimmed from front.
                if lead_len < riser_dur {
                    c.source_in_sec = round_ms(riser_dur - lead_len);
                    c.source_out_sec = round_ms(riser_dur);
                }
                raw_cues.push(c);
            }
        }
    }

    resolve_non_overlapping_cues(raw_cues)
}

/// Builds a Premiere Pro compatible `A2 - Auto SFX` track and its referenced `MediaAsset`s
/// so FCP7 XML exports include automatic whooshes, bass drops, risers, and horror stings.
pub fn build_sfx_audio_track(
    tl: &TimelineIR,
    style_preset: &str,
    sfx: &SfxBankPaths,
) -> (Vec<MediaAsset>, Option<Track>) {
    let cues = plan_sfx_cues(tl, style_preset, sfx);
    if cues.is_empty() {
        return (Vec::new(), None);
    }

    let mut used_kinds: HashSet<SfxKind> = HashSet::new();
    let mut assets: Vec<MediaAsset> = Vec::new();
    let mut clips: Vec<ClipItem> = Vec::new();

    for (idx, cue) in cues.iter().enumerate() {
        if used_kinds.insert(cue.kind) {
            let dur = probe_wav_duration_sec(Path::new(&cue.path))
                .unwrap_or_else(|| cue.kind.default_duration_sec());
            assets.push(MediaAsset {
                id: cue.kind.asset_id().to_string(),
                name: cue.kind.filename().to_string(),
                path: cue.path.clone(),
                media_type: MediaType::Audio,
                duration_sec: round_ms(dur),
                fps: tl.fps.max(1.0),
                width: 0,
                height: 0,
                has_audio: true,
                sample_rate: SFX_SAMPLE_RATE,
                audio_channels: SFX_CHANNELS as u32,
            });
        }

        clips.push(ClipItem {
            id: format!("a2-sfx-{:02}-{}", idx + 1, cue.kind.asset_id()),
            name: format!("SFX_{:02}_{}", idx + 1, cue.kind.filename()),
            asset_id: cue.kind.asset_id().to_string(),
            start_sec: cue.start_sec,
            end_sec: cue.end_sec,
            source_in_sec: cue.source_in_sec,
            source_out_sec: cue.source_out_sec,
            speed: 1.0,
            motion: None,
            opacity: None,
            volume_db: Some(cue.volume_db),
            label: Some(cue.label.clone()),
            notes: Some(cue.reason.clone()),
            linked_clip_id: None,
        });
    }

    let next_index = tl.audio_tracks.len() + 1;
    let track_name = if next_index <= 2 {
        "A2 - Auto SFX".to_string()
    } else {
        format!("A{} - Auto SFX", next_index)
    };

    let track = Track {
        index: next_index,
        name: track_name,
        clips,
        transitions: Vec::new(),
    };

    (assets, Some(track))
}

/// Ensures cues on a single audio track never overlap: higher-priority impacts win,
/// and preceding risers trim cleanly to the start of the impact cue.
fn resolve_non_overlapping_cues(mut cues: Vec<PlannedSfxCue>) -> Vec<PlannedSfxCue> {
    cues.sort_by(|a, b| {
        a.start_sec
            .total_cmp(&b.start_sec)
            .then_with(|| b.kind.priority().cmp(&a.kind.priority()))
    });

    let mut resolved: Vec<PlannedSfxCue> = Vec::with_capacity(cues.len());
    for mut cue in cues {
        if let Some(prev) = resolved.last_mut() {
            if cue.start_sec < prev.end_sec {
                // Allow a high-priority hit to cut off a preceding riser or low-priority tail.
                if cue.kind.priority() > prev.kind.priority() && cue.start_sec - prev.start_sec >= 0.12 {
                    let trim = prev.end_sec - cue.start_sec;
                    prev.end_sec = cue.start_sec;
                    prev.source_out_sec = round_ms((prev.source_out_sec - trim).max(prev.source_in_sec + 0.05));
                    resolved.push(cue);
                } else if cue.kind.priority() > prev.kind.priority() {
                    // Replace the overlapping lower-priority cue at virtually the same timestamp.
                    *prev = cue;
                } else if cue.kind == SfxKind::Riser && cue.end_sec - prev.end_sec >= 0.35 {
                    // Front-trim riser after preceding impact tail so its climax still hits the drop cleanly.
                    let trim = prev.end_sec - cue.start_sec;
                    cue.start_sec = prev.end_sec;
                    cue.source_in_sec = round_ms(cue.source_in_sec + trim);
                    resolved.push(cue);
                }
                // Otherwise skip lower-or-equal priority overlapping cue.
                continue;
            }
        }
        resolved.push(cue);
    }

    resolved
}

pub(crate) fn normalize_preset(style_preset: &str) -> &'static str {
    let lower = style_preset.trim().to_ascii_lowercase();
    if lower.contains("horror") || lower.contains("scary") || lower.contains("creepy") {
        "horror_edit"
    } else if lower.contains("velocity") {
        "velocity"
    } else if lower.contains("movie") || lower.contains("lantern") || lower.contains("cinema") {
        "movie_edit"
    } else if lower.contains("dark") || lower.contains("psych") {
        "dark_psychology"
    } else if lower.contains("pov") {
        "ai_pov"
    } else {
        "reel_recreate"
    }
}

pub(crate) fn is_beat_or_drop_marker(name: &str, comment: &str, color: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let c = comment.to_ascii_lowercase();
    let col = color.to_ascii_lowercase();
    n.contains("beat")
        || n.contains("drop")
        || n.contains("impact")
        || n.contains("hit")
        || n.contains("climax")
        || c.contains("onset")
        || c.contains("drop")
        || col == "magenta"
        || col == "red"
}

pub(crate) fn is_high_energy_clip(clip: &ClipItem) -> bool {
    if (clip.speed - 1.0).abs() > 0.01 {
        return true;
    }
    let haystacks = [
        clip.name.as_str(),
        clip.label.as_deref().unwrap_or(""),
        clip.notes.as_deref().unwrap_or(""),
    ];
    for h in haystacks {
        let lower = h.to_ascii_lowercase();
        if lower.contains("high_energy")
            || lower.contains("high energy")
            || lower.contains("velocity")
            || lower.contains("speed_ramp")
            || lower.contains("speed ramp")
            || lower.contains("ramp")
            || lower.contains("whip")
            || lower.contains("drop")
            || lower.contains("climax")
            || lower.contains("action")
        {
            return true;
        }
    }
    false
}

fn round_ms(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

// ============================================================
// Pure-Rust 48kHz 16-bit Stereo WAV Synthesizer & Header Probe
// ============================================================

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform white noise in [-1.0, 1.0].
    fn next_bipolar(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        let unit = (bits as f64) / ((1u64 << 53) as f64);
        unit * 2.0 - 1.0
    }
}

/// Simple 2-pole State Variable Filter (bandpass / lowpass) for smooth frequency sweeps.
struct SvfFilter {
    low: f64,
    band: f64,
}

impl SvfFilter {
    fn new() -> Self {
        Self { low: 0.0, band: 0.0 }
    }

    /// Returns `(lowpass, bandpass)` for `input` at cutoff `freq_hz` and damping `q` (>= 0.5).
    fn process(&mut self, input: f64, freq_hz: f64, q: f64, sr: f64) -> (f64, f64) {
        let f = (2.0 * (PI * freq_hz.clamp(25.0, sr * 0.42) / sr).sin()).min(1.85);
        let damp = (1.0 / q.max(0.5)).min(1.9);
        let high = input - self.low - damp * self.band;
        self.band += f * high;
        self.low += f * self.band;
        // Soft guard against numerical blowup
        self.band = self.band.clamp(-8.0, 8.0);
        self.low = self.low.clamp(-8.0, 8.0);
        (self.low, self.band)
    }
}

/// 0.35s filtered pink/white noise sweep with smooth Hann envelope and subtle L->R stereo glide.
fn synth_whoosh() -> Vec<(f32, f32)> {
    let sr = SFX_SAMPLE_RATE as f64;
    let n = (WHOOSH_DUR_SEC * sr).round() as usize;
    let mut rng_l = XorShift64::new(0xC07C_AA11_0001);
    let mut rng_r = XorShift64::new(0xC07C_AA11_0002);
    let mut svf_l = SvfFilter::new();
    let mut svf_r = SvfFilter::new();
    let mut pink_l = 0.0_f64;
    let mut pink_r = 0.0_f64;
    let mut body_phase = 0.0_f64;

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let u = i as f64 / (n - 1).max(1) as f64;
        // Smooth Hann envelope with a slightly punchy peak near 45%
        let hann = 0.5 * (1.0 - (2.0 * PI * u).cos());
        let env = hann.powf(1.35);

        // Sweeping resonant bandpass: 220Hz -> 2400Hz -> 340Hz
        let sweep = (PI * u).sin().powf(1.2);
        let cutoff = 220.0 + 2180.0 * sweep;

        // One-pole pink-ish blend with white noise for silky air texture
        let wl = rng_l.next_bipolar();
        let wr = rng_r.next_bipolar();
        pink_l = 0.72 * pink_l + 0.28 * wl;
        pink_r = 0.72 * pink_r + 0.28 * wr;

        let (_, bp_l) = svf_l.process(0.65 * pink_l + 0.35 * wl, cutoff, 1.8, sr);
        let (_, bp_r) = svf_r.process(0.65 * pink_r + 0.35 * wr, cutoff * 1.04, 1.8, sr);

        // Subtle low-mid air thump sweeping down
        let body_f = 190.0 - 110.0 * u;
        body_phase += 2.0 * PI * body_f / sr;
        let body = body_phase.sin() * 0.22 * hann;

        // Subtle stereo pan motion from -0.35 to +0.35
        let pan = (u - 0.5) * 0.7;
        let gain_l = (1.0 - pan).clamp(0.55, 1.35);
        let gain_r = (1.0 + pan).clamp(0.55, 1.35);

        let sl = ((bp_l * 1.35 + body) * env * gain_l).tanh() * 0.84;
        let sr_sample = ((bp_r * 1.35 + body) * env * gain_r).tanh() * 0.84;
        out.push((sl as f32, sr_sample as f32));
    }
    out
}

/// 0.85s punchy sub-bass sine pitch-drop (120Hz -> 36Hz) + subtle saturation impact transient.
fn synth_bass_drop() -> Vec<(f32, f32)> {
    let sr = SFX_SAMPLE_RATE as f64;
    let n = (BASS_DROP_DUR_SEC * sr).round() as usize;
    let mut rng = XorShift64::new(0xBA55_D00B_0003);
    let mut click_svf = SvfFilter::new();
    let mut sub_phase = 0.0_f64;
    let mut punch_phase = 0.0_f64;

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / sr;
        let u = i as f64 / (n - 1).max(1) as f64;

        // Exponential pitch sweep: 120Hz -> 36Hz
        let freq = 36.0 + (120.0 - 36.0) * (-t * 6.5).exp();
        sub_phase += 2.0 * PI * freq / sr;

        // Fast 4ms anti-click attack, exponential body decay, clean tail fade
        let attack = (t / 0.004).min(1.0);
        let decay = (-t * 3.4).exp();
        let tail_fade = if u > 0.88 { (1.0 - u) / 0.12 } else { 1.0 };
        let sub_env = attack * decay * tail_fade;

        // Sub fundamental + subtle 2nd harmonic warmth
        let sub = sub_phase.sin() * 0.92 + (2.0 * sub_phase).sin() * 0.18;

        // Impact punch transient (first ~45ms) so drop translates on laptop/phone speakers
        let punch_f = 55.0 + 185.0 * (-t * 48.0).exp();
        punch_phase += 2.0 * PI * punch_f / sr;
        let punch_env = (-t * 38.0).exp();
        let (lp_noise, _) = click_svf.process(rng.next_bipolar(), 1100.0, 0.9, sr);
        let transient = (punch_phase.sin() * 0.45 + lp_noise * 0.35) * punch_env;

        // Warm soft saturation
        let mono = ((sub * sub_env + transient) * 1.45).tanh() * 0.88;
        // Very light stereo shimmer on the transient only (sub stays mono-centered)
        let stereo_spark = (lp_noise * punch_env * 0.08).clamp(-0.15, 0.15);
        let sl = (mono + stereo_spark).clamp(-0.95, 0.95);
        let sr_sample = (mono - stereo_spark).clamp(-0.95, 0.95);
        out.push((sl as f32, sr_sample as f32));
    }
    out
}

/// 1.40s rising filtered noise + harmonic tension sweep culminating right before a beat drop.
fn synth_riser() -> Vec<(f32, f32)> {
    let sr = SFX_SAMPLE_RATE as f64;
    let n = (RISER_DUR_SEC * sr).round() as usize;
    let mut rng_l = XorShift64::new(0xA15E_7777_0004);
    let mut rng_r = XorShift64::new(0xA15E_7777_0005);
    let mut svf_l = SvfFilter::new();
    let mut svf_r = SvfFilter::new();
    let mut p1 = 0.0_f64;
    let mut p2 = 0.0_f64;
    let mut p3 = 0.0_f64;

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let u = i as f64 / (n - 1).max(1) as f64;

        // Exponential rise peaking at u=0.94, then rapid 6% cutoff for clean landing on beat drop
        let swell = if u < 0.94 {
            (u / 0.94).powf(2.1)
        } else {
            ((1.0 - u) / 0.06).max(0.0)
        };

        // Resonant noise sweep 240Hz -> 4800Hz
        let cutoff = 240.0 * (20.0_f64).powf(u);
        let q = 1.4 + 2.8 * u;
        let (_, bp_l) = svf_l.process(rng_l.next_bipolar(), cutoff, q, sr);
        let (_, bp_r) = svf_r.process(rng_r.next_bipolar(), cutoff * 1.03, q, sr);

        // Harmonic rising tension stack (root + fifth + octave)
        let base_f = 110.0 * (4.0_f64).powf(u);
        p1 += 2.0 * PI * base_f / sr;
        p2 += 2.0 * PI * (base_f * 1.498) / sr;
        p3 += 2.0 * PI * (base_f * 2.01) / sr;
        let harm = 0.45 * p1.sin() + 0.30 * p2.sin() + 0.20 * p3.sin();

        let sl = ((bp_l * 0.72 + harm * 0.65) * swell * 1.15).tanh() * 0.82;
        let sr_sample = ((bp_r * 0.72 + harm * 0.65) * swell * 1.15).tanh() * 0.82;
        out.push((sl as f32, sr_sample as f32));
    }
    out
}

/// 1.20s eerie dissonant tritone + metallic bowed shimmer with feedback reverb decay.
fn synth_horror_sting() -> Vec<(f32, f32)> {
    let sr = SFX_SAMPLE_RATE as f64;
    let n = (HORROR_STING_DUR_SEC * sr).round() as usize;
    let mut rng = XorShift64::new(0xDEAD_6660_0006);
    let mut scrape_svf = SvfFilter::new();

    // Dissonant cluster: D4 (293.66Hz), D#4 (311.13Hz minor 2nd), G#4 (415.30Hz tritone)
    // plus inharmonic metallic partials for bowed metal shriek.
    let freqs = [293.66_f64, 311.13, 415.30, 879.0, 1342.0, 2195.0];
    let amps = [0.32_f64, 0.24, 0.34, 0.16, 0.12, 0.08];
    let mut phases = [0.0_f64; 6];

    // Simple stereo Schroeder-style feedback delay lines for eerie metallic reverb tail.
    let d_len_l1 = (0.0297 * sr) as usize;
    let d_len_l2 = (0.0431 * sr) as usize;
    let d_len_r1 = (0.0337 * sr) as usize;
    let d_len_r2 = (0.0479 * sr) as usize;
    let mut buf_l1 = vec![0.0_f64; d_len_l1];
    let mut buf_l2 = vec![0.0_f64; d_len_l2];
    let mut buf_r1 = vec![0.0_f64; d_len_r1];
    let mut buf_r2 = vec![0.0_f64; d_len_r2];

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / sr;
        let u = i as f64 / (n - 1).max(1) as f64;

        // Sharp shocked bow attack (18ms) + haunting slow decay + smooth tail fade
        let attack = (t / 0.018).min(1.0);
        let decay = (-t * 2.5).exp();
        let tail = if u > 0.85 { (1.0 - u) / 0.15 } else { 1.0 };
        let env = attack * decay * tail;

        // Slow unsettling pitch wobble & FM shimmer
        let vib = 1.0 + 0.012 * (2.0 * PI * 5.2 * t).sin();
        let mut dry_l = 0.0_f64;
        let mut dry_r = 0.0_f64;
        for k in 0..freqs.len() {
            let detune = if k % 2 == 0 { vib } else { 1.0 / vib };
            phases[k] += 2.0 * PI * (freqs[k] * detune) / sr;
            let fm = 0.35 * (phases[k] * 2.13).sin();
            let osc = (phases[k] + fm).sin() * amps[k];
            if k % 2 == 0 {
                dry_l += osc;
                dry_r += osc * 0.72;
            } else {
                dry_l += osc * 0.72;
                dry_r += osc;
            }
        }

        // High metallic scrape transient
        let (_, scrape) = scrape_svf.process(rng.next_bipolar(), 1950.0 + 600.0 * u, 3.2, sr);
        let scrape_sig = scrape * 0.28 * (-t * 5.5).exp();

        let in_l = (dry_l + scrape_sig) * env;
        let in_r = (dry_r - scrape_sig * 0.8) * env;

        // Feedback reverb taps
        let i_l1 = i % d_len_l1;
        let i_l2 = i % d_len_l2;
        let i_r1 = i % d_len_r1;
        let i_r2 = i % d_len_r2;

        let rev_l = 0.5 * (buf_l1[i_l1] + buf_l2[i_l2]);
        let rev_r = 0.5 * (buf_r1[i_r1] + buf_r2[i_r2]);

        buf_l1[i_l1] = in_l + buf_l1[i_l1] * 0.62;
        buf_l2[i_l2] = in_l + buf_r1[i_r1] * 0.56;
        buf_r1[i_r1] = in_r + buf_r1[i_r1] * 0.62;
        buf_r2[i_r2] = in_r + buf_l1[i_l1] * 0.56;

        let sl = ((in_l + rev_l * 0.55) * tail * 1.15).tanh() * 0.84;
        let sr_sample = ((in_r + rev_r * 0.55) * tail * 1.15).tanh() * 0.84;
        out.push((sl as f32, sr_sample as f32));
    }
    out
}

/// Returns `(wav_path, bpm, drop_sec)` for the real music bed mapped to `style_id`.
/// Prefers real songs in `assets/beats/catalog.json` and skips any track whose `seen_in_refs`
/// matches `show_hint` so CutCraft never copies a reference Short's song+show pairing.
/// Songs any analysed reference edit used (`blocked_songs` + every `song_norm` in
/// `data/research/ref_fingerprints.json`), normalised to lowercase alphanumerics + spaces.
pub fn reference_blocked_songs(project_root: &Path) -> Vec<String> {
    let p = project_root.join("data").join("research").join("ref_fingerprints.json");
    let Ok(raw) = fs::read_to_string(p) else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else { return vec![] };
    let mut out: Vec<String> = v["blocked_songs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(norm_song)).collect()).unwrap_or_default();
    if let Some(refs) = v["references"].as_array() {
        for r in refs {
            if let Some(sn) = r["song_norm"].as_str() {
                let sn = norm_song(sn);
                // titles of the Lanterns refs are show names, not songs
                if sn.len() >= 4 && !sn.contains("lantern") && !out.contains(&sn) {
                    out.push(sn);
                }
            }
        }
    }
    out
}

pub fn norm_song(s: &str) -> String {
    let l: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' }).collect();
    l.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// True when a catalog track is (or was used by) a reference edit: it lists `seen_in_refs`, or its
/// title contains a blocked song name (as whole words).
pub fn track_is_reference_blocked(t: &serde_json::Value, blocked: &[String]) -> bool {
    if t["seen_in_refs"].as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        return true;
    }
    let title = format!(" {} ", norm_song(t["title"].as_str().unwrap_or("")));
    blocked.iter().any(|b| !b.is_empty() && title.contains(&format!(" {} ", b)))
}

/// Scores a catalog track for an archetype: style tag, BPM inside the archetype range (half/double
/// time counts), mood overlap, minus a penalty for recently used tracks (rotation).
pub fn score_track(t: &serde_json::Value, style: &str, bpm_range: (f64, f64), moods: &[String], recent: &[String]) -> f64 {
    let mut sc = 0.0;
    if t["styles"].as_array().map(|a| a.iter().any(|x| x.as_str().map(|x| x.eq_ignore_ascii_case(style)).unwrap_or(false))).unwrap_or(false) {
        sc += 3.0;
    }
    let bpm = t["bpm"].as_f64().unwrap_or(0.0);
    let in_range = |b: f64| b >= bpm_range.0 - 2.0 && b <= bpm_range.1 + 2.0;
    if bpm > 0.0 {
        if in_range(bpm) {
            sc += 2.0;
        } else if in_range(bpm * 2.0) || in_range(bpm * 0.5) {
            sc += 1.0;
        } else {
            sc -= 1.5;
        }
    }
    let tm: Vec<String> = t["moods"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_lowercase())).collect()).unwrap_or_default();
    sc += moods.iter().filter(|m| tm.contains(&m.to_lowercase())).count() as f64 * 0.8;
    let id = t["id"].as_str().unwrap_or("");
    if let Some(pos) = recent.iter().position(|r| r == id) {
        // most recent use costs most; 3+ renders ago is forgotten
        sc -= [6.0, 3.5, 1.5].get(pos).copied().unwrap_or(0.0);
    }
    sc
}

/// Picks the beat bed for a channel edit by archetype, BPM and mood, rotating through the catalog
/// (recent picks are penalised, history in `data/research/beat_rotation.json`) and never returning
/// a track that a reference edit used. Returns (path, bpm, drop_sec, track id).
pub fn pick_beat_for_archetype(
    project_root: &Path,
    style: &str,
    bpm_range: (f64, f64),
    moods: &[String],
) -> Option<(String, f64, f64, String)> {
    let beats_dir = project_root.join("assets").join("beats");
    let cat: serde_json::Value = serde_json::from_str(&fs::read_to_string(beats_dir.join("catalog.json")).ok()?).ok()?;
    let blocked = reference_blocked_songs(project_root);
    let rot_path = project_root.join("data").join("research").join("beat_rotation.json");
    let mut recent: Vec<String> = fs::read_to_string(&rot_path)
        .ok()
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r).ok())
        .and_then(|v| v["recent"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .unwrap_or_default();
    let best = cat["tracks"]
        .as_array()?
        .iter()
        .filter(|t| !track_is_reference_blocked(t, &blocked))
        .filter(|t| {
            t["file"].as_str().map(|f| fs::metadata(beats_dir.join(f)).map(|m| m.len() > 44_100).unwrap_or(false)).unwrap_or(false)
        })
        .map(|t| (score_track(t, style, bpm_range, moods, &recent), t))
        .max_by(|a, b| a.0.total_cmp(&b.0))?
        .1;
    let id = best["id"].as_str().unwrap_or("").to_string();
    recent.retain(|r| r != &id);
    recent.insert(0, id.clone());
    recent.truncate(6);
    let _ = fs::create_dir_all(rot_path.parent()?);
    let _ = fs::write(&rot_path, serde_json::to_string_pretty(&serde_json::json!({ "recent": recent })).unwrap_or_default());
    Some((
        beats_dir.join(best["file"].as_str()?).to_string_lossy().to_string(),
        best["bpm"].as_f64().filter(|x| *x > 40.0).unwrap_or(120.0),
        best["drop_sec"].as_f64().filter(|x| *x > 0.5).unwrap_or(18.0),
        id,
    ))
}

pub fn ensure_beat_bed_for_style(project_root: &Path, style_id: &str) -> Option<(String, f64, f64)> {
    ensure_beat_bed_for_style_and_show(project_root, style_id, "")
}

pub fn ensure_beat_bed_for_style_and_show(
    project_root: &Path,
    style_id: &str,
    show_hint: &str,
) -> Option<(String, f64, f64)> {
    let beats_dir = project_root.join("assets").join("beats");
    fs::create_dir_all(&beats_dir).ok()?;
    let st_low = style_id.trim().to_ascii_lowercase();
    let show_low = show_hint.trim().to_ascii_lowercase();

    // First consult `catalog.json` `tracks` array with strict `seen_in_refs` originality filtering
    let cat_path = beats_dir.join("catalog.json");
    if let Ok(raw) = fs::read_to_string(&cat_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(tracks) = val.get("tracks").and_then(|v| v.as_array()) {
                let is_ref_blocked = |t: &serde_json::Value| -> bool {
                    if show_low.is_empty() {
                        return false;
                    }
                    t.get("seen_in_refs")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter().any(|s| {
                                let rs = s.as_str().unwrap_or("").to_ascii_lowercase();
                                !rs.is_empty() && (show_low.contains(&rs) || rs.contains(&show_low))
                            })
                        })
                        .unwrap_or(false)
                };
                // Pass 1: exact style match + NOT seen in reference Shorts for this show
                // Pass 2: any non-reference-blocked track matching closest mood
                for strict_style in [true, false] {
                    for t in tracks {
                        if is_ref_blocked(t) {
                            continue;
                        }
                        let style_hit = t
                            .get("styles")
                            .and_then(|v| v.as_array())
                            .map(|arr| arr.iter().any(|s| s.as_str().unwrap_or("").eq_ignore_ascii_case(&st_low)))
                            .unwrap_or(false);
                        if strict_style && !style_hit {
                            continue;
                        }
                        if let Some(fname) = t.get("file").and_then(|v| v.as_str()) {
                            let p = beats_dir.join(fname);
                            if let Ok(meta) = fs::metadata(&p) {
                                if meta.is_file() && meta.len() > 44_100 {
                                    let bpm = t.get("bpm").and_then(|v| v.as_f64()).filter(|&x| x > 40.0).unwrap_or(120.0);
                                    let drop_sec = t.get("drop_sec").and_then(|v| v.as_f64()).filter(|&x| x > 0.5).unwrap_or(18.0);
                                    return Some((p.to_string_lossy().to_string(), bpm, drop_sec));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let (kind, default_bpm, default_drop_beats): (&str, f64, usize) =
        match st_low.as_str() {
            "velocity" | "story" | "meme" | "phonk" => ("phonk_velocity", 123.0, 8),
            "hype" | "sports" | "gym" => ("hype_phonk", 129.2, 9),
            "anime" | "amv" => ("anime_overdrive", 103.4, 7),
            "dark_psych" | "dark_psychology" | "sigma" => ("dark_psych", 136.0, 9),
            "aesthetic" | "smooth" | "lofi" => ("lofi_aesthetic", 123.0, 8),
            "horror" | "horror_edit" => ("horror_dread", 92.3, 6),
            _ => ("cinema_epic", 143.6, 10),
        };

    let bpm = default_bpm;
    let drop_sec = ((default_drop_beats as f64 * (60.0 / default_bpm)) * 1000.0).round() / 1000.0;
    let file_path = beats_dir.join(format!("{}.wav", kind));
    if let Ok(meta) = fs::metadata(&file_path) {
        if meta.is_file() && meta.len() > 44_100 {
            return Some((file_path.to_string_lossy().to_string(), bpm, drop_sec));
        }
    }

    let fallback_kind = match kind {
        "hype_phonk" | "anime_overdrive" => "phonk_velocity",
        other => other,
    };
    let samples = synth_beat_bed(fallback_kind, bpm, default_drop_beats, 32.0);
    if write_wav_stereo_16bit(&file_path, SFX_SAMPLE_RATE, &samples).is_ok() {
        Some((file_path.to_string_lossy().to_string(), bpm, drop_sec))
    } else {
        None
    }
}

fn synth_beat_bed(kind: &str, bpm: f64, drop_beats: usize, dur_sec: f64) -> Vec<(f32, f32)> {
    let sr = SFX_SAMPLE_RATE as f64;
    let n = (dur_sec * sr) as usize;
    let beat_len = 60.0 / bpm;
    let drop_t = drop_beats as f64 * beat_len;
    let mut out = Vec::with_capacity(n);
    let mut rng = XorShift64::new(match kind {
        "phonk_velocity" => 0x5048_4F4E_4B31,
        "dark_psych" => 0x4441_524B_5053,
        "lofi_aesthetic" => 0x4C4F_4649_4145,
        "horror_dread" => 0x484F_5252_4F52,
        _ => 0x4349_4E45_4D41,
    });
    let mut pad_lp = SvfFilter::new();
    let mut hat_hp = SvfFilter::new();

    // Minor scale frequencies for moody hooks/cowbells/chords
    let root = match kind {
        "phonk_velocity" => 55.0,    // A1
        "dark_psych" => 49.0,        // G1
        "lofi_aesthetic" => 65.41,   // C2
        "horror_dread" => 46.25,     // F#1
        _ => 51.91,                  // G#1
    };
    let melody_ratios = [1.0, 1.1892, 1.3348, 1.4983, 1.1892, 1.0, 1.5874, 1.4983];

    for i in 0..n {
        let t = i as f64 / sr;
        let beat_f = t / beat_len;
        let beat_idx = beat_f.floor() as usize;
        let beat_phase = beat_f.fract(); // 0..1 inside current beat
        let sub_phase = (beat_f * 4.0).fract(); // 16th-note phase
        let step16 = (beat_f * 4.0).floor() as usize;
        let post_drop = t >= drop_t;

        // Global fade-in / fade-out
        let env_io = (t / 0.15).min(1.0) * ((dur_sec - t) / 0.4).clamp(0.0, 1.0);

        // 1. Atmospheric minor drone / pad
        let pad_raw = (2.0 * PI * root * 2.0 * t).sin() * 0.45
            + (2.0 * PI * root * 2.3784 * t).sin() * 0.30
            + (2.0 * PI * root * 2.9966 * t).sin() * 0.25;
        let pad_cutoff = if post_drop {
            match kind {
                "lofi_aesthetic" => 1100.0,
                "horror_dread" => 650.0,
                _ => 1400.0,
            }
        } else {
            340.0 + 500.0 * (t / drop_t.max(0.1)).powi(2)
        };
        let (pad_lpf, _) = pad_lp.process(pad_raw, pad_cutoff, 1.1, sr);
        let pad_gain = if post_drop { 0.22 } else { 0.26 };

        // 2. Kick + 808 sub-bass
        let mut kick = 0.0;
        let kick_hit = if !post_drop {
            // Sparse tension pulse in pre-drop
            beat_idx % 2 == 0 && kind != "lofi_aesthetic"
        } else {
            match kind {
                "phonk_velocity" => beat_idx % 2 == 0 || (beat_idx % 4 == 3 && beat_phase > 0.5),
                "hype_trap" => beat_idx % 2 == 0,
                _ => beat_idx % 2 == 0,
            }
        };
        if kick_hit || (post_drop && (t - drop_t) < beat_len) {
            let kt = beat_phase * beat_len;
            let f_sweep = 48.0 + 135.0 * (-kt * 28.0).exp();
            let k_env = (-kt * if post_drop { 6.5 } else { 11.0 }).exp();
            let k_raw = (2.0 * PI * f_sweep * kt).sin() * k_env;
            kick = if post_drop && kind == "phonk_velocity" {
                (k_raw * 2.2).tanh() * 0.52
            } else {
                k_raw * (if post_drop { 0.48 } else { 0.22 })
            };
        }

        // 3. Snare / Clap on backbeats (2 & 4) post-drop
        let mut snare = 0.0;
        let nz = rng.next_bipolar();
        if post_drop && beat_idx % 2 == 1 {
            let st = beat_phase * beat_len;
            let s_env = (-st * 16.0).exp();
            let body = (2.0 * PI * 190.0 * st).sin() * (-st * 26.0).exp();
            snare = (nz * 0.55 + body * 0.45) * s_env * if kind == "lofi_aesthetic" { 0.18 } else { 0.34 };
        }

        // 4. Crisp hi-hats (16ths post-drop, 8ths pre-drop riser tail)
        let mut hat = 0.0;
        let (lo_nz, _) = hat_hp.process(nz, 6500.0, 1.2, sr);
        let hi_nz = nz - lo_nz;
        if post_drop && (kind != "lofi_aesthetic" || step16 % 2 == 0) {
            let ht = sub_phase * (beat_len * 0.25);
            let h_amp = if step16 % 2 == 0 { 0.11 } else { 0.055 };
            hat = hi_nz * (-ht * 48.0).exp() * h_amp;
        } else if !post_drop && t > drop_t - 2.0 * beat_len {
            // Snare/hat roll into drop
            let ht = sub_phase * (beat_len * 0.25);
            let ramp = ((t - (drop_t - 2.0 * beat_len)) / (2.0 * beat_len)).clamp(0.0, 1.0);
            hat = hi_nz * (-ht * 35.0).exp() * 0.16 * ramp;
        }

        // 5. Style signature lead (Phonk Memphis cowbell / Dark Psych minor bell / Cinema braam)
        let mut lead = 0.0;
        if kind == "phonk_velocity" {
            let note_idx = (step16 / 2) % melody_ratios.len();
            let nt = (beat_f * 2.0).fract() * (beat_len * 0.5);
            let freq = root * 8.0 * melody_ratios[note_idx];
            let cowbell = (2.0 * PI * freq * nt).sin() * 0.6 + (2.0 * PI * freq * 1.48 * nt).sin() * 0.4;
            let env = (-nt * 11.0).exp();
            lead = (cowbell * 1.6).tanh() * env * if post_drop { 0.22 } else { 0.09 };
        } else if kind == "dark_psych" || kind == "lofi_aesthetic" {
            let note_idx = (beat_idx / 2) % melody_ratios.len();
            let nt = ((beat_f * 0.5).fract()) * (beat_len * 2.0);
            let freq = root * 4.0 * melody_ratios[note_idx];
            let bell = (2.0 * PI * freq * nt).sin() * 0.7 + (2.0 * PI * freq * 2.0 * nt).sin() * 0.2;
            lead = bell * (-nt * 3.5).exp() * if post_drop { 0.18 } else { 0.14 };
        } else if kind == "cinema_epic" && post_drop && (beat_idx % 8 == 0 || beat_idx == drop_beats) {
            let nt = (beat_f % 4.0) * beat_len;
            let braam = (2.0 * PI * root * nt).sin() * 0.6 + (2.0 * PI * root * 1.5 * nt).sin() * 0.35;
            lead = (braam * 1.8).tanh() * (-nt * 1.8).exp() * 0.25;
        } else if kind == "horror_dread" {
            // Dissonant tritone shimmer
            let trit = (2.0 * PI * root * 2.828 * t).sin() * 0.5 + (2.0 * PI * root * 2.95 * t).sin() * 0.5;
            lead = trit * if post_drop { 0.14 } else { 0.08 };
        }

        // Subtle stereo spread on hats & pad
        let mono = pad_lpf * pad_gain + kick + snare + lead * 0.85;
        let side = hat * 0.6 + lead * 0.15;
        let l = ((mono + side) * env_io * 0.9).tanh() as f32;
        let r = ((mono - side * 0.75) * env_io * 0.9).tanh() as f32;
        out.push((l, r));
    }
    out
}

/// Writes an uncompressed 16-bit PCM stereo WAV file in pure Rust.
fn write_wav_stereo_16bit(
    path: &Path,
    sample_rate: u32,
    samples: &[(f32, f32)],
) -> std::io::Result<()> {
    let num_channels: u16 = SFX_CHANNELS;
    let bits_per_sample: u16 = 16;
    let byte_rate: u32 = sample_rate * (num_channels as u32) * (bits_per_sample as u32 / 8);
    let block_align: u16 = num_channels * (bits_per_sample / 8);
    let data_size: u32 = (samples.len() * (block_align as usize)) as u32;
    let riff_size: u32 = 36 + data_size;

    let mut buf = Vec::with_capacity((44 + data_size) as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt chunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format = 1
    buf.extend_from_slice(&num_channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());

    // data chunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_size.to_le_bytes());

    for &(l, r) in samples {
        let li = (l.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let ri = (r.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        buf.extend_from_slice(&li.to_le_bytes());
        buf.extend_from_slice(&ri.to_le_bytes());
    }

    fs::write(path, buf)
}

/// Reads duration in seconds from a RIFF/WAVE header without external crates.
fn probe_wav_duration_sec(path: &Path) -> Option<f64> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut offset = 12usize;
    let mut byte_rate: Option<u32> = None;
    let mut data_size: Option<u32> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]);
        let body_start = offset + 8;
        if chunk_id == b"fmt " && body_start + 12 <= bytes.len() {
            let br = u32::from_le_bytes([
                bytes[body_start + 8],
                bytes[body_start + 9],
                bytes[body_start + 10],
                bytes[body_start + 11],
            ]);
            if br > 0 {
                byte_rate = Some(br);
            }
        } else if chunk_id == b"data" {
            data_size = Some(chunk_size);
        }

        if byte_rate.is_some() && data_size.is_some() {
            break;
        }
        let step = 8usize + (chunk_size as usize) + ((chunk_size as usize) & 1);
        if step == 0 {
            break;
        }
        offset = offset.saturating_add(step);
    }

    let br = byte_rate? as f64;
    let ds = data_size? as f64;
    Some(ds / br)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TimelineMarker;

    fn sample_timeline() -> TimelineIR {
        TimelineIR {
            id: "tl-sfx-test".to_string(),
            name: "SFX_Test_Edit".to_string(),
            width: 1080,
            height: 1920,
            fps: 60.0,
            ntsc: false,
            sample_rate: 48_000,
            duration_sec: 8.0,
            assets: vec![MediaAsset {
                id: "asset-v1".to_string(),
                name: "hero.mp4".to_string(),
                path: "C:\\media\\hero.mp4".to_string(),
                media_type: MediaType::Video,
                duration_sec: 10.0,
                fps: 60.0,
                width: 1080,
                height: 1920,
                has_audio: true,
                sample_rate: 48_000,
                audio_channels: 2,
            }],
            video_tracks: vec![Track {
                index: 1,
                name: "V1".to_string(),
                clips: vec![
                    ClipItem {
                        id: "c1".to_string(),
                        name: "Opening".to_string(),
                        asset_id: "asset-v1".to_string(),
                        start_sec: 0.0,
                        end_sec: 2.0,
                        source_in_sec: 0.0,
                        source_out_sec: 2.0,
                        speed: 1.0,
                        motion: None,
                        opacity: Some(100.0),
                        volume_db: None,
                        label: Some("Mango".to_string()),
                        notes: Some("motion=zoom_in".to_string()),
                        linked_clip_id: None,
                    },
                    ClipItem {
                        id: "c2".to_string(),
                        name: "Drop_Shot".to_string(),
                        asset_id: "asset-v1".to_string(),
                        start_sec: 2.0,
                        end_sec: 4.5,
                        source_in_sec: 2.0,
                        source_out_sec: 4.5,
                        speed: 1.0,
                        motion: None,
                        opacity: Some(100.0),
                        volume_db: None,
                        label: Some("Violet".to_string()),
                        notes: Some("motion=high_energy velocity".to_string()),
                        linked_clip_id: None,
                    },
                    ClipItem {
                        id: "c3".to_string(),
                        name: "Fast_Cut".to_string(),
                        asset_id: "asset-v1".to_string(),
                        start_sec: 4.5,
                        end_sec: 5.4,
                        source_in_sec: 4.5,
                        source_out_sec: 5.4,
                        speed: 1.0,
                        motion: None,
                        opacity: Some(100.0),
                        volume_db: None,
                        label: Some("Caribbean".to_string()),
                        notes: Some("motion=pan".to_string()),
                        linked_clip_id: None,
                    },
                    ClipItem {
                        id: "c4".to_string(),
                        name: "Outro_Drop".to_string(),
                        asset_id: "asset-v1".to_string(),
                        start_sec: 5.4,
                        end_sec: 8.0,
                        source_in_sec: 5.4,
                        source_out_sec: 8.0,
                        speed: 1.25,
                        motion: None,
                        opacity: Some(100.0),
                        volume_db: None,
                        label: Some("Mango".to_string()),
                        notes: Some("climax beat drop".to_string()),
                        linked_clip_id: None,
                    },
                ],
                transitions: Vec::new(),
            }],
            audio_tracks: vec![Track {
                index: 1,
                name: "A1 - Music".to_string(),
                clips: vec![],
                transitions: Vec::new(),
            }],
            captions: Vec::new(),
            markers: vec![
                TimelineMarker {
                    name: "Beat 1".to_string(),
                    comment: "Onset @ 2.00s".to_string(),
                    time_sec: 2.0,
                    color: "magenta".to_string(),
                },
                TimelineMarker {
                    name: "Beat 2".to_string(),
                    comment: "Onset @ 5.40s".to_string(),
                    time_sec: 5.4,
                    color: "magenta".to_string(),
                },
            ],
            metadata: HashMap::new(),
        }
    }

    #[test]
    fn synthesizes_valid_48k_stereo_wav_sfx_bank_and_preserves_custom_files() {
        let tmp = std::env::temp_dir().join(format!(
            "cutcraft_sfx_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);

        let bank = ensure_sfx_bank(&tmp);
        assert!(bank.whoosh.is_some());
        assert!(bank.bass_drop.is_some());
        assert!(bank.riser.is_some());
        assert!(bank.horror_sting.is_some());

        // Verify valid RIFF/WAVE 48kHz 16-bit stereo headers & expected durations
        for (path_opt, expected_dur) in [
            (&bank.whoosh, WHOOSH_DUR_SEC),
            (&bank.bass_drop, BASS_DROP_DUR_SEC),
            (&bank.riser, RISER_DUR_SEC),
            (&bank.horror_sting, HORROR_STING_DUR_SEC),
        ] {
            let p = Path::new(path_opt.as_deref().unwrap());
            let bytes = fs::read(p).unwrap();
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            let channels = u16::from_le_bytes([bytes[22], bytes[23]]);
            let sample_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
            let bits = u16::from_le_bytes([bytes[34], bytes[35]]);
            assert_eq!(channels, 2);
            assert_eq!(sample_rate, 48_000);
            assert_eq!(bits, 16);

            let probed = probe_wav_duration_sec(p).unwrap();
            assert!(
                (probed - expected_dur).abs() < 0.02,
                "Expected ~{}s for {:?}, got {}s",
                expected_dur,
                p,
                probed
            );
        }

        // Overwrite whoosh.wav with custom marker bytes (>44 bytes) and ensure it is preserved
        let custom_whoosh = Path::new(bank.whoosh.as_deref().unwrap());
        let sentinel = vec![0x5Au8; 128];
        fs::write(custom_whoosh, &sentinel).unwrap();

        let bank2 = ensure_sfx_bank(&tmp);
        assert_eq!(bank2.whoosh, bank.whoosh);
        assert_eq!(fs::read(custom_whoosh).unwrap(), sentinel);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn builds_non_overlapping_a2_sfx_track_for_movie_and_horror_presets() {
        let tmp = std::env::temp_dir().join(format!(
            "cutcraft_sfx_track_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let bank = ensure_sfx_bank(&tmp);
        let tl = sample_timeline();

        // Movie edit preset should include bass drops, riser, and whoosh on A2
        let (assets, track_opt) = build_sfx_audio_track(&tl, "movie_edit", &bank);
        let track = track_opt.expect("Expected A2 Auto SFX track");
        assert_eq!(track.index, 2);
        assert_eq!(track.name, "A2 - Auto SFX");
        assert!(!track.clips.is_empty());
        assert!(!assets.is_empty());

        // Verify strictly non-overlapping clips on the track
        for pair in track.clips.windows(2) {
            assert!(
                pair[0].end_sec <= pair[1].start_sec + 1e-6,
                "Overlapping SFX clips: {:?} vs {:?}",
                pair[0],
                pair[1]
            );
        }
        assert!(track.clips.iter().any(|c| c.asset_id == "sfx-bass-drop"));
        assert!(track.clips.iter().any(|c| c.asset_id == "sfx-riser"));

        // Horror preset should place horror_sting cues
        let (_h_assets, h_track_opt) = build_sfx_audio_track(&tl, "horror_edit", &bank);
        let h_track = h_track_opt.expect("Expected horror SFX track");
        assert!(h_track.clips.iter().any(|c| c.asset_id == "sfx-horror-sting"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn beat_picker_skips_reference_songs_and_rotates() {
        let blocked = vec![norm_song("Money Trees"), norm_song("FE!N")];
        let t = |id: &str, title: &str, styles: &[&str], bpm: f64, moods: &[&str], refs: &[&str]| {
            serde_json::json!({ "id": id, "title": title, "styles": styles, "bpm": bpm, "moods": moods, "seen_in_refs": refs })
        };
        assert!(track_is_reference_blocked(&t("a", "Kendrick - Money Trees (slowed)", &["velocity"], 140.0, &[], &[]), &blocked));
        assert!(track_is_reference_blocked(&t("b", "Some Track", &["velocity"], 140.0, &[], &["lanterns"]), &blocked));
        assert!(!track_is_reference_blocked(&t("c", "Moneytree Drive", &["velocity"], 140.0, &[], &[]), &blocked));
        let moods = vec!["menace".to_string()];
        let x = t("x", "X", &["velocity"], 143.0, &["menace"], &[]);
        let y = t("y", "Y", &["dark_psych"], 143.0, &["menace", "tension"], &[]);
        // fresh: the style-tagged track wins
        assert!(score_track(&x, "velocity", (120.0, 165.0), &moods, &[]) > score_track(&y, "velocity", (120.0, 165.0), &moods, &[]));
        // right after x was used, rotation hands the next render to y
        let recent = vec!["x".to_string()];
        assert!(score_track(&x, "velocity", (120.0, 165.0), &moods, &recent) < score_track(&y, "velocity", (120.0, 165.0), &moods, &recent));
        // out-of-range BPM is penalised (half/double time counts as in range)
        let slow = t("s", "S", &["velocity"], 70.0, &[], &[]);
        let off = t("o", "O", &["velocity"], 100.0, &[], &[]);
        assert!(score_track(&slow, "velocity", (120.0, 165.0), &[], &[]) > score_track(&off, "velocity", (120.0, 165.0), &[], &[]));
    }
}
