//! Edit-channel grammar: deterministic HOOK -> BUILD -> DROP -> MAIN -> OUTRO editor.
//!
//! The model only does *perception* (what happens where, who matters, how intense). This
//! module owns the editing grammar from `docs/edit-channel-dna.json`: the cut grid locked to the
//! song's beats and drop, which moment plays in which section, per-shot velocity ramp knots,
//! and a per-beat effect timeline (`fx.events`) rendered by `scripts/beat_fx.py`.

use crate::models::{
    AudioAnalysis, ClipItem, MediaAsset, MediaType, MotionTransform, ScalarKeyframe, TimelineIR, TimelineMarker, Track,
    VideoProbe,
};
use crate::pipeline::clip_miner::HeroCandidate;
use crate::pipeline::edit_planner::{canvas_dims_for_probes, wav_peak_offset_sec};
use crate::pipeline::sfx::SfxBankPaths;
use crate::pipeline::show_brief::IconicLine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

const SEQ_FPS: f64 = 60.0;
pub const MOMENT_KINDS: &[&str] = &[
    "fight", "transformation", "iconic_line", "emotional_peak", "reveal", "establishing", "reaction", "chase",
];

/// Archetype ids in `docs/edit-channel-dna.json`, keyed by EditStyle id.
pub fn archetype_for_style(style_id: &str) -> Option<&'static str> {
    match style_id {
        "edit_velocity" => Some("velocity"),
        "edit_badass" => Some("badass"),
        "edit_emotional" => Some("emotional"),
        "edit_flow" => Some("flow"),
        _ => None,
    }
}

pub fn load_dna(project_root: &Path) -> Value {
    let p = project_root.join("docs").join("edit-channel-dna.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::from_str(include_str!("../../../docs/edit-channel-dna.json")).unwrap_or(Value::Null))
}

// ---------------------------------------------------------------------------------------
// Perception schema (what the vision model is allowed to say) + validation
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Moment {
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub intensity: f64,
    #[serde(default)]
    pub character: Option<String>,
    #[serde(default)]
    pub face_visible: bool,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShotTag {
    pub index: usize,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub intensity: f64,
    #[serde(default)]
    pub focus: bool,
    /// Credits / logos / title cards / burned-in text / screens / object-only shots.
    #[serde(default)]
    pub reject: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HookPick {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Perception {
    #[serde(default)]
    pub focus_character: Option<String>,
    #[serde(default)]
    pub edit_thesis: Option<String>,
    #[serde(default)]
    pub hook: Option<HookPick>,
    #[serde(default)]
    pub moments: Vec<Moment>,
    #[serde(default)]
    pub shot_tags: Vec<ShotTag>,
    #[serde(default)]
    pub climax_index: Option<usize>,
    #[serde(default)]
    pub outro_index: Option<usize>,
}

impl Perception {
    /// Clamps every number, drops unknown kinds / out-of-range indices / inverted spans, so a
    /// sloppy model answer can never produce an invalid edit.
    pub fn validated(mut self, src_dur: f64, n_cands: usize) -> Perception {
        let dur = src_dur.max(1.0);
        self.moments.retain_mut(|m| {
            m.kind = m.kind.trim().to_lowercase().replace(' ', "_");
            if !MOMENT_KINDS.contains(&m.kind.as_str()) {
                m.kind = "reaction".into();
            }
            m.start_sec = m.start_sec.clamp(0.0, dur);
            m.end_sec = m.end_sec.clamp(0.0, dur);
            m.intensity = if m.intensity.is_finite() { m.intensity.clamp(0.0, 1.0) } else { 0.5 };
            m.end_sec - m.start_sec >= 0.3 && m.end_sec - m.start_sec <= 60.0
        });
        self.moments.truncate(40);
        let mut seen = std::collections::HashSet::new();
        self.shot_tags.retain_mut(|t| {
            t.kind = t.kind.trim().to_lowercase().replace(' ', "_");
            if !MOMENT_KINDS.contains(&t.kind.as_str()) {
                t.kind = "reaction".into();
            }
            t.intensity = if t.intensity.is_finite() { t.intensity.clamp(0.0, 1.0) } else { 0.5 };
            t.index < n_cands && seen.insert(t.index)
        });
        if self.climax_index.map(|i| i >= n_cands).unwrap_or(false) {
            self.climax_index = None;
        }
        if self.outro_index.map(|i| i >= n_cands).unwrap_or(false) {
            self.outro_index = None;
        }
        if let Some(h) = &self.hook {
            if !(h.end_sec > h.start_sec + 0.6 && h.end_sec - h.start_sec <= 9.0 && h.start_sec >= 0.0 && h.end_sec <= dur) {
                self.hook = None;
            }
        }
        if let Some(f) = &self.focus_character {
            if f.trim().is_empty() || f.len() > 48 {
                self.focus_character = None;
            }
        }
        self
    }
}

// ---------------------------------------------------------------------------------------
// Grammar
// ---------------------------------------------------------------------------------------

pub struct GrammarInputs<'a> {
    pub dna: &'a Value,
    pub archetype: &'a str,
    pub probes: &'a [VideoProbe],
    pub cands: &'a [HeroCandidate],
    pub perception: &'a Perception,
    pub hook: Option<IconicLine>,
    pub music: Option<&'a VideoProbe>,
    pub drop_song_sec: Option<f64>,
    pub analysis: &'a AudioAnalysis,
    pub target_sec: Option<f64>,
    pub sfx: &'a SfxBankPaths,
    pub name: String,
    pub focus_character: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Hook,
    Establish,
    Climax,
    Action,
    Emotional,
    Close,
}

fn role_for(source: &str) -> Role {
    match source {
        "iconic_line" => Role::Hook,
        "establish" => Role::Establish,
        "climax" => Role::Climax,
        "emotional" => Role::Emotional,
        "emotional_close" => Role::Close,
        _ => Role::Action,
    }
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Mean speed of a [u, v] knot curve (trapezoid integral over u in 0..1).
pub fn knots_mean(k: &[(f64, f64)]) -> f64 {
    if k.len() < 2 {
        return k.first().map(|x| x.1).unwrap_or(1.0);
    }
    k.windows(2).map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) * 0.5).sum::<f64>().max(0.05)
}

fn knots_from(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .map(|a| a.iter().filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?))).collect())
        .unwrap_or_else(|| vec![(0.0, 1.0), (1.0, 1.0)])
}

#[derive(Clone, Debug)]
struct CandFeat {
    intensity: f64,
    motion: f64,
    face: f64,
    focus: bool,
    kind: String,
    mid: f64,
}

struct Seg {
    start: f64,
    end: f64,
    section: String,
}

pub fn build_channel_edit(inp: GrammarInputs) -> TimelineIR {
    let dna = inp.dna;
    let arch = dna["archetypes"].get(inp.archetype).unwrap_or(&dna["archetypes"]["velocity"]);
    let empty = vec![];
    let sections = arch["sections"].as_array().unwrap_or(&empty);
    let sec = |name: &str| sections.iter().find(|s| s["name"].as_str() == Some(name)).cloned().unwrap_or(Value::Null);
    let (hook_s, build_s, drop_s, main_s, outro_s) = (sec("hook"), sec("build"), sec("drop"), sec("main"), sec("outro"));
    let bpc = |s: &Value, d: usize| s["beats_per_cut"].as_u64().map(|x| x as usize).unwrap_or(d);

    // ---- beat grid (song time) -------------------------------------------------------
    let bpm = if inp.analysis.bpm > 40.0 { inp.analysis.bpm } else { 120.0 };
    let mut song_beats: Vec<f64> = inp.analysis.beats_sec.clone();
    if song_beats.len() < 16 {
        let step = 60.0 / bpm;
        let dur = inp.music.map(|m| m.duration_sec).unwrap_or(120.0);
        song_beats = (0..).map(|i| 0.2 + i as f64 * step).take_while(|t| *t < dur - 0.2).collect();
    }
    let mut bl = {
        let mut d: Vec<f64> = song_beats.windows(2).map(|w| w[1] - w[0]).filter(|x| *x > 0.15).collect();
        d.sort_by(|a, b| a.total_cmp(b));
        d.get(d.len() / 2).copied().unwrap_or(60.0 / bpm).clamp(0.25, 1.2)
    };
    // Very fast grids (> ~165 BPM) cut on every other beat (half-time feel), as editors do.
    if bl < 0.36 {
        song_beats = song_beats.iter().step_by(2).copied().collect();
        bl *= 2.0;
    }
    let song_dur = inp.music.map(|m| m.duration_sec).unwrap_or(song_beats.last().copied().unwrap_or(60.0) + 1.0);
    let drop_song = inp.drop_song_sec.filter(|d| *d > 2.0 && *d < song_dur - 8.0).unwrap_or(song_dur * 0.3);
    let kd_song = song_beats
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - drop_song).abs().total_cmp(&(b.1 - drop_song).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);

    // ---- section lengths ----------------------------------------------------------------
    let hook_max = hook_s["max_sec"].as_f64().unwrap_or(6.0);
    let src0_audio = inp.probes.first().map(|p| p.has_audio).unwrap_or(false);
    let hook_line = inp.hook.clone().filter(|_| src0_audio);
    let mut hook_dur = hook_line
        .as_ref()
        .map(|h| (h.end_sec - h.start_sec + 0.35).clamp(1.2, hook_max))
        .unwrap_or((bl * 4.0).min(hook_max));
    let mut build_beats = build_s["bars"].as_u64().unwrap_or(1) as usize * 4;
    let mut d_tl = hook_dur + build_beats as f64 * bl;
    let mut offset = song_beats[kd_song] - d_tl;
    if offset < 0.0 {
        let avail = song_beats[kd_song];
        build_beats = (((avail - hook_dur) / bl).floor().max(0.0)) as usize;
        d_tl = hook_dur + build_beats as f64 * bl;
        offset = song_beats[kd_song] - d_tl;
        if offset < 0.0 {
            offset = 0.0;
            d_tl = song_beats[kd_song];
            hook_dur = hook_dur.min(d_tl);
        }
    }
    let tb: Vec<f64> = song_beats.iter().map(|b| b - offset).filter(|b| *b > 0.05).collect();
    let kd = tb
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - d_tl).abs().total_cmp(&(b.1 - d_tl).abs()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let drop_t = tb[kd];
    let dur_rng = (
        arch["duration_sec"][0].as_f64().unwrap_or(20.0),
        arch["duration_sec"][1].as_f64().unwrap_or(30.0),
    );
    let target = inp.target_sec.unwrap_or((dur_rng.0 + dur_rng.1) * 0.5).clamp(dur_rng.0 * 0.6, dur_rng.1 * 2.0);
    let drop_bpc = bpc(&drop_s, 2).max(1);
    // Shots must be long enough for a ramp to read (DNA `min_shot_sec`), and with a small pool of
    // distinct hero shots we cut slower instead of repeating the same shot.
    let mut main_bpc = bpc(&main_s, 1).max(1);
    let min_shot = main_s["min_shot_sec"].as_f64().unwrap_or(0.0);
    while (main_bpc as f64) * bl < min_shot - 0.05 && main_bpc < 8 {
        main_bpc *= 2;
    }
    let main_bpc_base = main_bpc;
    let n_pool = inp.cands.iter().filter(|c| c.slop_prob < 0.6).count().max(1);
    let outro_beats = outro_s["beats"].as_u64().unwrap_or(4) as usize;
    let outro_bpc = bpc(&outro_s, 4).max(1);
    // Small pools (short sources, dark footage) make a shorter edit rather than a sluggish one.
    let n_reject = inp.perception.shot_tags.iter().filter(|t| t.reject).count();
    let pool_main = (n_pool.saturating_sub(n_reject) as f64 - 3.0).max(3.0);
    let max_main_beats = (pool_main * 1.3 * main_bpc_base as f64).max(8.0);
    let target = target.min(d_tl + (drop_bpc as f64 + max_main_beats + outro_beats as f64) * bl).max(dur_rng.0 * 0.6);
    let est_main_beats = ((target - d_tl) / bl).max(8.0);
    // never slow below 2x the style's natural rate: reuse sub-windows instead of sluggish holds
    while est_main_beats / (main_bpc as f64) > pool_main * 1.8 && main_bpc < (main_bpc_base * 2).min(4) {
        main_bpc *= 2;
    }
    let min_end = kd + drop_bpc + 8 + outro_beats;
    let mut end_idx = tb
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - target).abs().total_cmp(&(b.1 - target).abs()))
        .map(|(i, _)| i)
        .unwrap_or(min_end)
        .max(min_end);
    end_idx = end_idx.min(tb.len().saturating_sub(1));
    // keep the main section a whole number of bars so the last downbeat lands before the outro
    while end_idx > min_end && (end_idx - outro_beats - kd - drop_bpc) % 4 != 0 {
        end_idx -= 1;
    }
    let total = tb[end_idx];
    let outro_idx = end_idx.saturating_sub(outro_beats).max(kd + drop_bpc);
    let outro_t = tb[outro_idx];
    let drop_end = tb[(kd + drop_bpc).min(end_idx)];

    // ---- cut grid -----------------------------------------------------------------------
    let mut segs_raw: Vec<(f64, String)> = vec![(0.0, "hook".into())];
    if build_beats > 0 && drop_t - hook_dur > 0.35 {
        segs_raw.push((hook_dur, "build".into()));
        let step = bpc(&build_s, 2).max(1);
        let mut k = kd as isize - step as isize;
        while k >= 0 && tb[k as usize] > hook_dur + bl * 0.75 {
            segs_raw.push((tb[k as usize], "build".into()));
            k -= step as isize;
        }
    }
    segs_raw.push((drop_t, "drop".into()));
    let onsets_tl: Vec<f64> = inp.analysis.strong_onsets_sec.iter().map(|o| o - offset).filter(|o| *o > 0.0 && *o < total).collect();
    let doubles = main_s["half_beat_doubles"].as_bool().unwrap_or(false);
    let mut k = kd + drop_bpc;
    let mut bar_double_used: HashMap<usize, bool> = HashMap::new();
    while k < outro_idx {
        segs_raw.push((tb[k], "main".into()));
        if doubles && main_bpc >= 2 && k + main_bpc < outro_idx {
            let (a, b) = (tb[k], tb[k + main_bpc]);
            let bar = (k - kd) / 8;
            if !bar_double_used.get(&bar).copied().unwrap_or(false) {
                if let Some(o) = onsets_tl.iter().find(|o| **o > a + (b - a) * 0.4 && **o < a + (b - a) * 0.6) {
                    segs_raw.push((*o, "main".into()));
                    bar_double_used.insert(bar, true);
                }
            }
        }
        k += main_bpc;
    }
    let mut k = outro_idx;
    while k < end_idx {
        segs_raw.push((tb[k], "outro".into()));
        k += outro_bpc;
    }
    segs_raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    segs_raw.dedup_by(|a, b| (a.0 - b.0).abs() < 0.16);
    let segs: Vec<Seg> = segs_raw
        .iter()
        .enumerate()
        .map(|(i, (t, s))| Seg { start: *t, end: segs_raw.get(i + 1).map(|x| x.0).unwrap_or(total), section: s.clone() })
        .filter(|s| s.end - s.start > 0.05)
        .collect();

    // ---- candidate features (perception + deterministic CV) ------------------------------
    let cands = inp.cands;
    let max_motion = cands.iter().map(|c| c.motion_score).fold(1e-6, f64::max);
    let prot = {
        let mut cnt: HashMap<u8, usize> = HashMap::new();
        for c in cands {
            for id in &c.char_ids {
                *cnt.entry(*id).or_insert(0) += 1;
            }
        }
        cnt.into_iter().max_by_key(|(_, n)| *n).map(|(id, _)| id)
    };
    let feats: Vec<CandFeat> = cands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let tag = inp.perception.shot_tags.iter().find(|t| t.index == i);
            let mom = inp
                .perception
                .moments
                .iter()
                .filter(|m| c.asset_index == 0 && m.start_sec < c.end_sec && m.end_sec > c.start_sec)
                .max_by(|a, b| a.intensity.total_cmp(&b.intensity));
            let motion = (c.motion_score / max_motion).clamp(0.0, 1.0);
            let cv_int = (motion * 0.6 + if c.is_peak_action { 0.3 } else { 0.0 } + c.drama_score.clamp(0.0, 1.0) * 0.2).min(1.0);
            let intensity = tag.map(|t| t.intensity).or(mom.map(|m| m.intensity)).map(|p| p * 0.7 + cv_int * 0.3).unwrap_or(cv_int);
            let face = if c.face_h > 0.0 { (c.face_h as f64 / 0.35).min(1.0) } else if c.gate == "PASS_FACE" { 0.6 } else { 0.0 };
            let focus = tag.map(|t| t.focus).unwrap_or(false)
                || prot.map(|p| c.char_ids.contains(&p)).unwrap_or(false)
                || mom
                    .and_then(|m| m.character.as_ref())
                    .zip(inp.focus_character.as_ref())
                    .map(|(a, b)| a.to_lowercase().contains(&b.split_whitespace().next().unwrap_or(b).to_lowercase()))
                    .unwrap_or(false);
            let kind = tag
                .map(|t| t.kind.clone())
                .or(mom.map(|m| m.kind.clone()))
                .unwrap_or_else(|| if c.is_peak_action { "fight".into() } else if face > 0.3 { "reaction".into() } else { "establishing".into() });
            CandFeat { intensity, motion, face, focus, kind, mid: (c.start_sec + c.end_sec) * 0.5 }
        })
        .collect();
    // miner luma is 0..255 on most paths; normalise to 0..1
    let luma = |i: usize| -> f64 { let l = cands[i].avg_luma; if l > 1.5 { l / 255.0 } else { l } };
    let hook_window = hook_line.as_ref().map(|h| (h.start_sec - 1.0, h.end_sec + 1.0));
    let rejected: std::collections::HashSet<usize> = inp.perception.shot_tags.iter().filter(|t| t.reject).map(|t| t.index).collect();
    let usable = |i: usize| -> bool {
        let c = &cands[i];
        c.slop_prob < 0.6
            && !rejected.contains(&i)
            && !hook_window.map(|(a, b)| c.asset_index == 0 && c.start_sec < b && c.end_sec > a).unwrap_or(false)
    };
    let score = |i: usize, role: Role| -> f64 {
        let f = &feats[i];
        let fo = if f.focus { 1.0 } else { 0.0 };
        let k = f.kind.as_str();
        match role {
            Role::Establish => f.face + fo * 0.8 - f.intensity * 0.6 + if matches!(k, "establishing" | "reaction") { 0.4 } else { 0.0 },
            Role::Climax => {
                f.intensity * 2.0 + fo * 0.8 + f.face * 0.8 + luma(i).min(0.3) - if luma(i) < 0.08 { 0.6 } else { 0.0 } + if matches!(k, "fight" | "transformation" | "reveal") { 0.6 } else { 0.0 }
            }
            Role::Action => f.intensity + f.motion * 0.5 + fo * 0.5 + if matches!(k, "fight" | "chase" | "transformation") { 0.4 } else { 0.0 },
            Role::Emotional => f.face + fo + if matches!(k, "emotional_peak" | "iconic_line" | "reaction") { 0.8 } else { 0.0 } - f.motion * 0.3,
            Role::Close => f.face * 1.4 + fo * 1.2 - f.motion * 0.5 + if k == "emotional_peak" { 0.6 } else { 0.0 },
            Role::Hook => 0.0,
        }
    };

    // ---- assign shots per section --------------------------------------------------------
    // Round-robin picker: every usable shot is used once before any is reused, a shot never
    // repeats back-to-back, and reuses take a different sub-window of the source shot.
    let mut use_count: Vec<usize> = vec![0; cands.len()];
    let mut last_pick: Option<usize> = None;
    let mut pick = |role: Role, prefer: Option<usize>, use_count: &mut Vec<usize>| -> Option<usize> {
        // the model's pick must actually show something (a face, or a lit frame), else fall back to the score
        let readable = |p: usize| feats[p].face > 0.2 || luma(p) > 0.18;
        // a candidate within 3 s of the previous pick is effectively the same shot
        let near_last = |i: usize| {
            last_pick
                .map(|l| l == i || (cands[l].asset_index == cands[i].asset_index && (feats[l].mid - feats[i].mid).abs() < 3.0))
                .unwrap_or(false)
        };
        let choice = prefer
            .filter(|p| *p < cands.len() && usable(*p) && use_count[*p] == 0 && readable(*p))
            .or_else(|| {
                let min_use = (0..cands.len()).filter(|i| usable(*i) && !near_last(*i)).map(|i| use_count[i]).min()?;
                (0..cands.len())
                    .filter(|i| usable(*i) && !near_last(*i) && use_count[*i] == min_use)
                    .max_by(|a, b| score(*a, role).total_cmp(&score(*b, role)))
            });
        if let Some(c) = choice {
            use_count[c] += 1;
            last_pick = Some(c);
        }
        choice
    };
    let count = |name: &str| segs.iter().filter(|s| s.section == name).count();
    // climax first (the most important shot), then the outro close, then the rest.
    let climax = pick(Role::Climax, inp.perception.climax_index, &mut use_count);
    let close = pick(Role::Close, inp.perception.outro_index, &mut use_count);
    let mut build_pool: Vec<usize> = Vec::new();
    let build_role = role_for(build_s["source"].as_str().unwrap_or("establish"));
    for _ in 0..count("build") {
        if let Some(c) = pick(build_role, None, &mut use_count) {
            build_pool.push(c);
        }
    }
    // build shots play in story (source) order
    build_pool.sort_by(|a, b| feats[*a].mid.total_cmp(&feats[*b].mid));
    // main: escalate (low -> high intensity) with a focus-character face beat every 4th shot
    let main_role = role_for(main_s["source"].as_str().unwrap_or("action"));
    let is_face_slot = |j: usize| main_role == Role::Action && j % 4 == 3;
    let mut main_pool: Vec<usize> = Vec::new();
    for j in 0..count("main") {
        let role = if is_face_slot(j) { Role::Close } else { main_role };
        if let Some(c) = pick(role, None, &mut use_count) {
            main_pool.push(c);
        }
    }
    {
        let mut action: Vec<usize> = main_pool.iter().enumerate().filter(|(j, _)| !is_face_slot(*j)).map(|(_, c)| *c).collect();
        action.sort_by(|a, b| feats[*a].intensity.total_cmp(&feats[*b].intensity));
        // keep neighbours distinct after sorting
        for j in 1..action.len() {
            if action[j] == action[j - 1] {
                if let Some(k) = (j + 1..action.len()).find(|k| action[*k] != action[j]) {
                    action.swap(j, k);
                }
            }
        }
        let mut it = action.into_iter();
        for j in 0..main_pool.len() {
            if !is_face_slot(j) {
                if let Some(c) = it.next() {
                    main_pool[j] = c;
                }
            }
        }
    }
    let mut outro_pool: Vec<usize> = close.into_iter().collect();
    for _ in 1..count("outro") {
        if let Some(c) = pick(Role::Close, None, &mut use_count) {
            outro_pool.push(c);
        }
    }
    let mut picks: HashMap<usize, usize> = HashMap::new(); // seg index -> cand
    let (mut bi, mut mi, mut oi) = (0usize, 0usize, 0usize);
    for (si, s) in segs.iter().enumerate() {
        let c = match s.section.as_str() {
            "build" => {
                bi += 1;
                build_pool.get(bi - 1).copied()
            }
            "drop" => climax,
            "main" => {
                mi += 1;
                main_pool.get(mi - 1).copied()
            }
            "outro" => {
                oi += 1;
                outro_pool.get(oi - 1).copied()
            }
            _ => None,
        };
        if let Some(c) = c {
            picks.insert(si, c);
        }
    }
    let mut sub_use: HashMap<usize, usize> = HashMap::new();

    // ---- assets ----------------------------------------------------------------------------
    let (canvas_w, canvas_h) = canvas_dims_for_probes(inp.probes);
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
            fps: if p.fps > 1.0 { p.fps } else { 24.0 },
            width: p.width.max(16),
            height: p.height.max(16),
            has_audio: p.has_audio,
            sample_rate: p.sample_rate.max(48_000),
            audio_channels: p.audio_channels.max(2),
        })
        .collect();

    // ---- V1 clips + per-clip ramp knots -------------------------------------------------
    let curves = &dna["ramp_curves"];
    let mut clips: Vec<ClipItem> = Vec::new();
    let mut clip_fx = serde_json::Map::new();
    let mut main_counter = 0usize;
    let ramp_every = main_s["ramp_every"].as_u64().unwrap_or(1).max(1) as usize;
    for (si, s) in segs.iter().enumerate() {
        let d = s.end - s.start;
        let sec_v = match s.section.as_str() {
            "hook" => &hook_s,
            "build" => &build_s,
            "drop" => &drop_s,
            "main" => &main_s,
            _ => &outro_s,
        };
        let mut ramp_name = sec_v["ramp"].as_str().unwrap_or("realtime").to_string();
        if s.section == "main" {
            if main_counter % ramp_every != 0 {
                ramp_name = "realtime".into();
            }
            main_counter += 1;
        }
        let mut knots = knots_from(&curves[ramp_name.as_str()]);
        let (asset_idx, src_in, label);
        if s.section == "hook" && hook_line.is_some() {
            let h = hook_line.as_ref().unwrap();
            knots = vec![(0.0, 1.0), (1.0, 1.0)];
            asset_idx = 0usize;
            src_in = (h.start_sec - 0.12).max(0.0);
            label = "hook · dialogue".to_string();
        } else {
            let ci = picks.get(&si).copied().or(close).or(climax);
            match ci {
                Some(ci) => {
                    let c = &cands[ci];
                    let avail = (c.end_sec - c.start_sec).max(0.3);
                    let mut mean = knots_mean(&knots);
                    if d * mean > avail {
                        let k = (avail / (d * mean)).max(0.25);
                        for kn in &mut knots {
                            kn.1 *= k;
                        }
                        mean = knots_mean(&knots);
                    }
                    let span = d * mean;
                    let a_dur = inp.probes.get(c.asset_index).map(|p| p.duration_sec).unwrap_or(c.end_sec);
                    asset_idx = c.asset_index;
                    let k_use = *sub_use.entry(ci).and_modify(|x| *x += 1).or_insert(0);
                    let frac = [0.5, 0.05, 0.95, 0.3, 0.7][k_use % 5];
                    src_in = (c.start_sec + (avail - span).max(0.0) * frac).clamp(0.0, (a_dur - span - 0.05).max(0.0));
                    let f = &feats[ci];
                    label = format!("{} · {} · i{:.2}{}", s.section, f.kind, f.intensity, if f.focus { " · focus" } else { "" });
                }
                None => {
                    asset_idx = 0;
                    src_in = 0.0;
                    label = format!("{} · fallback", s.section);
                }
            }
        }
        let mean = knots_mean(&knots);
        let src_out = src_in + d * mean;
        let asset = &assets[asset_idx.min(assets.len() - 1)];
        let cover = (canvas_w as f64 / asset.width as f64).max(canvas_h as f64 / asset.height as f64) * 100.0;
        let id = format!("v1-{:02}", si + 1);
        let is_ramp = knots.iter().any(|k| (k.1 - 1.0).abs() > 0.05);
        clip_fx.insert(
            id.clone(),
            json!({
                "ramp": is_ramp,
                "ramp_curve": ramp_name,
                "ramp_knots": knots.iter().map(|(u, v)| json!([r3(*u), r3(*v)])).collect::<Vec<_>>(),
                "drift": if s.section == "outro" || s.section == "hook" { "push_in" } else { "none" },
                "section": s.section,
            }),
        );
        clips.push(ClipItem {
            id,
            name: format!("{} {:02}", s.section, si + 1),
            asset_id: asset.id.clone(),
            start_sec: r3(s.start),
            end_sec: r3(s.end),
            source_in_sec: r3(src_in),
            source_out_sec: r3(src_out.max(src_in + 0.05)),
            speed: r3(mean),
            motion: Some(MotionTransform {
                scale: cover,
                center_x: 0.0,
                center_y: 0.0,
                rotation: 0.0,
                scale_keyframes: vec![ScalarKeyframe { time_sec: 0.0, value: r3(cover) }],
                position_keyframes: vec![],
            }),
            opacity: Some(100.0),
            volume_db: Some(-60.0),
            label: Some(label),
            notes: Some(format!("{} · ramp {}", s.section, ramp_name)),
            linked_clip_id: None,
        });
    }

    // ---- effect timeline -------------------------------------------------------------------
    let fx_table = &dna["effects"];
    let mut events: Vec<Value> = Vec::new();
    let mut push = |name: &str, t: f64, extra: Value| {
        if let Some(base) = fx_table.get(name).and_then(|v| v.as_object()) {
            let mut e = base.clone();
            // `delay` lets one hit follow another (drop: 2 impact frames, then the white flash)
            let t = t + e.get("delay").and_then(|d| d.as_f64()).unwrap_or(0.0);
            e.insert("t".into(), json!(r3(t)));
            e.insert("name".into(), json!(name));
            if let Some(o) = extra.as_object() {
                for (k, v) in o {
                    e.insert(k.clone(), v.clone());
                }
            }
            events.push(Value::Object(e));
        }
    };
    let list = |v: &Value, key: &str| -> Vec<String> {
        v["effects"][key].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    let sec_bounds = |name: &str| -> Option<(f64, f64)> {
        let v: Vec<&Seg> = segs.iter().filter(|s| s.section == name).collect();
        Some((v.first()?.start, v.last()?.end))
    };
    let cut_times: Vec<f64> = segs.iter().map(|s| s.start).collect();
    for (name, sv) in [("build", &build_s), ("drop", &drop_s), ("main", &main_s), ("outro", &outro_s)] {
        let Some((a, b)) = sec_bounds(name) else { continue };
        for s in segs.iter().filter(|s| s.section == name) {
            for fx in list(sv, "on_cut") {
                let extra = if fx == "letterbox_slam" { json!({ "until": r3(drop_end) }) } else { json!({}) };
                push(&fx, s.start, extra);
            }
        }
        let downs = list(sv, "on_downbeat");
        if !downs.is_empty() {
            for (k, t) in tb.iter().enumerate() {
                let rel = k as isize - kd as isize;
                if *t >= a + 0.05 && *t < b - 0.05 && rel.rem_euclid(4) == 0 {
                    for fx in &downs {
                        push(fx, *t, json!({}));
                    }
                }
            }
        }
        let ons = list(sv, "on_onset");
        if !ons.is_empty() {
            let mut last = -1.0;
            for o in &onsets_tl {
                let near_cut = cut_times.iter().any(|c| (c - o).abs() < bl * 0.22);
                if *o >= a && *o < b && !near_cut && o - last > bl * 0.9 {
                    for fx in &ons {
                        push(fx, *o, json!({}));
                    }
                    last = *o;
                }
            }
        }
        if name == "build" {
            for fx in list(sv, "last_bar") {
                let st = (drop_t - 4.0 * bl).max(a);
                push(&fx, st, json!({ "dur": r3(drop_t - st) }));
            }
        }
    }
    let title_cfg = &arch["title"];
    let title_text = inp.focus_character.clone().filter(|_| title_cfg["show"].as_bool().unwrap_or(false));
    if let Some(name) = &title_text {
        let when = title_cfg["when"].as_str().unwrap_or("drop");
        let t = if when == "outro" { outro_t } else { drop_t + 0.04 };
        let dur = title_cfg["dur"].as_f64().unwrap_or(1.5).min(total - t - 0.05).max(0.6);
        events.push(json!({ "type": "title", "name": "title", "t": r3(t), "dur": r3(dur), "text": name.to_uppercase() }));
    }
    events.sort_by(|a, b| a["t"].as_f64().unwrap_or(0.0).total_cmp(&b["t"].as_f64().unwrap_or(0.0)));

    // ---- sections + grade ------------------------------------------------------------------
    let base_grade = arch["grade"].clone();
    let mut sections_json: Vec<Value> = Vec::new();
    for (name, sv) in [("hook", &hook_s), ("build", &build_s), ("drop", &drop_s), ("main", &main_s), ("outro", &outro_s)] {
        if let Some((a, b)) = sec_bounds(name) {
            let mut g = base_grade.as_object().cloned().unwrap_or_default();
            if let Some(o) = sv["grade"].as_object() {
                for (k, v) in o {
                    g.insert(k.clone(), v.clone());
                }
            }
            sections_json.push(json!({ "name": name, "start": r3(a), "end": r3(b), "grade": g }));
        }
    }

    // ---- audio -------------------------------------------------------------------------------
    let mut audio_tracks: Vec<Track> = Vec::new();
    let hook_end = segs.iter().find(|s| s.section != "hook").map(|s| s.start).unwrap_or(hook_dur);
    if let Some(m) = inp.music {
        assets.push(MediaAsset {
            id: "asset-music".into(),
            name: m.filename.clone(),
            path: m.path.clone(),
            media_type: if m.width == 0 { MediaType::Audio } else { MediaType::Video },
            duration_sec: m.duration_sec.max(0.1),
            fps: SEQ_FPS,
            width: m.width,
            height: m.height,
            has_audio: true,
            sample_rate: m.sample_rate.max(48_000),
            audio_channels: m.audio_channels.max(2),
        });
        let music_db = hook_s["music_db"].as_f64().unwrap_or(-12.0);
        let lp = hook_s["lowpass_hz"].as_f64().unwrap_or(0.0);
        let mut mc = Vec::new();
        let mk = |id: &str, a: f64, b: f64, db: f64, label: String| ClipItem {
            id: id.into(),
            name: m.filename.clone(),
            asset_id: "asset-music".into(),
            start_sec: r3(a),
            end_sec: r3(b),
            source_in_sec: r3(offset + a),
            source_out_sec: r3(offset + b),
            speed: 1.0,
            motion: None,
            opacity: None,
            volume_db: Some(db),
            label: Some(label),
            notes: Some(format!("song window offset {:.2}s, drop on {:.2}s", offset, drop_t)),
            linked_clip_id: None,
        };
        if hook_line.is_some() && hook_end > 0.5 {
            mc.push(mk("a1-music-hook", 0.0, hook_end, music_db, format!("Music bed (hook lowpass {:.0})", lp)));
            mc.push(mk("a1-music", hook_end, total, 0.0, "Music bed".into()));
        } else {
            mc.push(mk("a1-music", 0.0, total, 0.0, "Music bed".into()));
        }
        audio_tracks.push(Track { index: 1, name: "A1 - Music".into(), clips: mc, transitions: vec![] });
    }
    if let Some(h) = &hook_line {
        let src_in = (h.start_sec - 0.12).max(0.0);
        audio_tracks.push(Track {
            index: audio_tracks.len() + 1,
            name: format!("A{} - Dialogue", audio_tracks.len() + 2),
            clips: vec![ClipItem {
                id: "a3-dlg-hook".into(),
                name: "Dialogue hook".into(),
                asset_id: "asset-src-0".into(),
                start_sec: 0.0,
                end_sec: r3(hook_end),
                source_in_sec: r3(src_in),
                source_out_sec: r3(src_in + hook_end),
                speed: 1.0,
                motion: None,
                opacity: None,
                volume_db: Some(3.0),
                label: Some("Dialogue hook".into()),
                notes: Some(h.text.clone()),
                linked_clip_id: Some("v1-01".into()),
            }],
            transitions: vec![],
        });
    }
    let mut sfx_clips: Vec<ClipItem> = Vec::new();
    let mut sfx_assets: Vec<(String, String, f64)> = Vec::new();
    let mut add_sfx = |kind: &str, path: &Option<String>, peak_at: f64, vol: f64| {
        let Some(p) = path else { return };
        let (pk, len) = wav_peak_offset_sec(p).unwrap_or((0.0, 1.0));
        let start = peak_at - pk;
        let id = format!("sfx-{}", kind);
        if !sfx_assets.iter().any(|(i, _, _)| i == &id) {
            sfx_assets.push((id.clone(), p.clone(), len));
        }
        let st = start.max(0.0);
        let en = (start + len).min(total);
        if en - st < 0.05 {
            return;
        }
        sfx_clips.push(ClipItem {
            id: format!("a2-{:02}-{}", sfx_clips.len() + 1, kind),
            name: format!("SFX {}", kind),
            asset_id: id,
            start_sec: r3(st),
            end_sec: r3(en),
            source_in_sec: r3(st - start),
            source_out_sec: r3(st - start + (en - st)),
            speed: 1.0,
            motion: None,
            opacity: None,
            volume_db: Some(vol),
            label: Some(kind.into()),
            notes: None,
            linked_clip_id: None,
        });
    };
    if let Some(r) = &inp.sfx.riser {
        let (rpk, rlen) = wav_peak_offset_sec(r).unwrap_or((1.4, 1.5));
        let pk = if rpk > 0.2 { rpk } else { rlen };
        if drop_t > pk * 0.6 {
            add_sfx("riser", &inp.sfx.riser, drop_t, -9.0);
        }
    }
    if inp.archetype != "emotional" {
        add_sfx("bass_drop", &inp.sfx.bass_drop, drop_t, -4.0);
        add_sfx("sub_boom_ref", &inp.sfx.sub_boom_ref, drop_t, -6.0);
    }
    if hook_line.is_some() {
        add_sfx("whoosh_deep", &inp.sfx.whoosh_deep, hook_end, -10.0);
    }
    add_sfx("whoosh", &inp.sfx.whoosh, outro_t, -12.0);
    for (id, path, len) in &sfx_assets {
        assets.push(MediaAsset {
            id: id.clone(),
            name: Path::new(path).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
            path: path.clone(),
            media_type: MediaType::Audio,
            duration_sec: r3(*len),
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

    // ---- markers + metadata -----------------------------------------------------------------
    let mut markers: Vec<TimelineMarker> = sections_json
        .iter()
        .map(|s| TimelineMarker {
            name: s["name"].as_str().unwrap_or("").to_uppercase(),
            comment: format!("{} section", inp.archetype),
            time_sec: s["start"].as_f64().unwrap_or(0.0),
            color: if s["name"] == "drop" { "red".into() } else { "blue".into() },
        })
        .collect();
    markers.retain(|m| m.time_sec > 0.0 || m.name == "HOOK");
    let beats_out: Vec<f64> = tb.iter().copied().filter(|t| *t < total).map(r3).collect();
    let fx_cuts: Vec<Value> = segs.iter().skip(1).map(|s| json!({ "time_sec": r3(s.start), "transition": "cut", "duration_sec": 0.0 })).collect();
    let fx = json!({
        "mode": "channel",
        "style": "channel",
        "archetype": inp.archetype,
        "framing": "fill",
        "animation_level": "hyper",
        "drop_sec": r3(drop_t),
        "bpm": bpm,
        "beats_sec": beats_out,
        "cuts": fx_cuts,
        "clips": clip_fx,
        "overlays": [],
        "events": events,
        "sections": sections_json,
        "grade": base_grade,
        "focus_character": inp.focus_character,
        "edit_thesis": inp.perception.edit_thesis,
    });
    let mut metadata = HashMap::new();
    metadata.insert("fx".to_string(), fx);
    metadata.insert("edit_style".to_string(), json!(format!("edit_{}", inp.archetype)));
    metadata.insert("music_offset_sec".to_string(), json!(r3(offset)));
    TimelineIR {
        id: uuid::Uuid::new_v4().to_string(),
        name: inp.name,
        width: canvas_w,
        height: canvas_h,
        fps: SEQ_FPS,
        ntsc: false,
        sample_rate: 48_000,
        duration_sec: r3(total),
        assets,
        video_tracks: vec![Track { index: 1, name: "V1".into(), clips, transitions: vec![] }],
        audio_tracks,
        captions: vec![],
        markers,
        metadata,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(dur: f64, audio: bool) -> VideoProbe {
        VideoProbe {
            path: "src.mp4".into(),
            filename: "src.mp4".into(),
            width: 1920,
            height: 1080,
            fps: 24.0,
            duration_sec: dur,
            has_audio: audio,
            sample_rate: 48_000,
            audio_channels: 2,
            codec: "h264".into(),
        }
    }

    fn cand(i: usize, motion: f64, face: f32) -> HeroCandidate {
        HeroCandidate {
            asset_index: 0,
            filename: "src.mp4".into(),
            start_sec: 60.0 + i as f64 * 9.0,
            end_sec: 64.0 + i as f64 * 9.0,
            duration_sec: 4.0,
            drama_score: 0.5,
            motion_score: motion,
            contrast_score: 0.5,
            avg_luma: 0.4,
            mood: "x".into(),
            framing: "close".into(),
            is_peak_action: motion > 0.7,
            has_flash: false,
            face_h: face,
            person_area: 0.2,
            subject_cx: 0.5,
            char_ids: vec![1],
            slop_prob: 0.0,
            gate: "PASS_FACE".into(),
        }
    }

    fn dna() -> Value {
        serde_json::from_str(include_str!("../../../docs/edit-channel-dna.json")).unwrap()
    }

    #[test]
    fn velocity_edit_locks_drop_to_song_drop_and_emits_events() {
        let probes = vec![probe(1200.0, true)];
        let music = VideoProbe { width: 0, height: 0, duration_sec: 120.0, ..probe(120.0, true) };
        let cands: Vec<HeroCandidate> = (0..40).map(|i| cand(i, (i % 10) as f64 / 10.0, 0.1 + (i % 3) as f32 * 0.1)).collect();
        let beats: Vec<f64> = (0..240).map(|i| 0.3 + i as f64 * 0.45).collect();
        let an = AudioAnalysis {
            bpm: 133.3,
            beats_sec: beats.clone(),
            strong_onsets_sec: beats.iter().map(|b| b + 0.225).collect(),
            speech_segments: vec![],
            silence_segments: vec![],
            duration_sec: 120.0,
        };
        let d = dna();
        let hook = IconicLine { start_sec: 300.0, end_sec: 302.5, text: "I will end this.".into(), score: 2.0 };
        let tl = build_channel_edit(GrammarInputs {
            dna: &d,
            archetype: "velocity",
            probes: &probes,
            cands: &cands,
            perception: &Perception::default(),
            hook: Some(hook),
            music: Some(&music),
            drop_song_sec: Some(30.0),
            analysis: &an,
            target_sec: Some(24.0),
            sfx: &SfxBankPaths::default(),
            name: "t".into(),
            focus_character: Some("Matt Murdock".into()),
        });
        let fx = &tl.metadata["fx"];
        let drop = fx["drop_sec"].as_f64().unwrap();
        let off = tl.metadata["music_offset_sec"].as_f64().unwrap();
        // the song's drop beat lands exactly on the timeline drop
        assert!(((drop + off) - 30.15).abs() < 0.3, "drop {} off {}", drop, off);
        let v1 = &tl.video_tracks[0].clips;
        assert_eq!(v1[0].label.as_deref(), Some("hook · dialogue"));
        assert!(v1.iter().any(|c| c.start_sec == drop));
        // main shots are ~one beat long
        let main: Vec<&ClipItem> = v1.iter().filter(|c| c.name.starts_with("main")).collect();
        assert!(main.len() >= 8);
        let ev = fx["events"].as_array().unwrap();
        assert!(ev.iter().any(|e| e["type"] == "impact_frame" && (e["t"].as_f64().unwrap() - drop).abs() < 1e-3));
        assert!(ev.iter().any(|e| e["type"] == "shake"));
        assert!(ev.iter().any(|e| e["type"] == "title"));
        // ramps stay inside their source shot
        for c in v1.iter().skip(1) {
            assert!(c.source_out_sec - c.source_in_sec <= 4.01, "{:?}", c);
        }
        assert!((tl.duration_sec - 24.0).abs() < 4.0);
    }

    #[test]
    fn perception_validation_clamps_garbage() {
        let p = Perception {
            focus_character: Some(" ".into()),
            moments: vec![
                Moment { start_sec: -5.0, end_sec: 3.0, kind: "Fight".into(), intensity: 7.0, ..Default::default() },
                Moment { start_sec: 50.0, end_sec: 40.0, kind: "x".into(), intensity: 0.2, ..Default::default() },
            ],
            shot_tags: vec![ShotTag { index: 99, ..Default::default() }, ShotTag { index: 2, kind: "dance".into(), intensity: 0.4, focus: true, reject: false }],
            climax_index: Some(500),
            ..Default::default()
        }
        .validated(100.0, 10);
        assert_eq!(p.moments.len(), 1);
        assert_eq!(p.moments[0].kind, "fight");
        assert_eq!(p.moments[0].intensity, 1.0);
        assert_eq!(p.shot_tags.len(), 1);
        assert_eq!(p.shot_tags[0].kind, "reaction");
        assert!(p.climax_index.is_none());
        assert!(p.focus_character.is_none());
    }
}
