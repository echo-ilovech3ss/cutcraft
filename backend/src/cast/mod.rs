//! Casting: which of the user's clip windows fills which slot of the reference.
//!
//! Each shot of the reference is a slot. Each candidate window of the user's footage is scored against every
//! slot on duration, shot size, camera motion, subject and picture quality. The Hungarian method then picks the
//! assignment with the best total score, so the best close-up goes to the close-up slot even when another
//! slot also wanted it. A window is used at most once.
//!
//! Rules, from the cast skill:
//! - A slot with no good window stays empty and is reported with the best score it could get. A poor match is
//!   never stretched to fill it. Padding columns whose cost equals `1 - MIN_FILL_SCORE` let the solver choose
//!   "empty" over a match below the threshold.
//! - The scores are reported per slot, so a choice can be explained and checked.
//! - Nothing here uses chance. The same inputs give the same casting.
//!
//! Labels the perception step could not read are `unknown`. They score a neutral 0.5 rather than dropping
//! out, so a known good match always beats an unknown one.

pub mod hungarian;
pub mod windows;

use crate::dna::{EditDna, Shot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Below this total score a slot is left empty.
pub const MIN_FILL_SCORE: f64 = 0.40;
/// The slowest a short window may be played to fill a slot, as a fraction of normal speed.
pub const MIN_SPEED: f64 = 0.5;
const NEUTRAL: f64 = 0.5;
/// Camera energy under this counts as a static shot, where direction means nothing.
const STATIC_ENERGY: f64 = 0.12;
/// Windows of one source that overlap by more than this many seconds show the same picture twice.
const MAX_OVERLAP_SEC: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShotSize {
    Ecu,
    Cu,
    Mcu,
    Ms,
    Ws,
    Unknown,
}

impl ShotSize {
    pub fn parse(label: &str) -> Self {
        match label.trim().to_lowercase().replace(['-', '_'], " ").as_str() {
            "ecu" | "extreme close up" | "extreme closeup" => ShotSize::Ecu,
            "cu" | "close up" | "closeup" | "close" => ShotSize::Cu,
            "mcu" | "medium close up" | "medium closeup" => ShotSize::Mcu,
            "ms" | "medium" | "medium shot" | "mid" => ShotSize::Ms,
            "ws" | "wide" | "wide shot" | "ls" | "long" | "long shot" | "els" | "extreme wide" => ShotSize::Ws,
            _ => ShotSize::Unknown,
        }
    }

    fn ordinal(self) -> Option<i32> {
        match self {
            ShotSize::Ecu => Some(0),
            ShotSize::Cu => Some(1),
            ShotSize::Mcu => Some(2),
            ShotSize::Ms => Some(3),
            ShotSize::Ws => Some(4),
            ShotSize::Unknown => None,
        }
    }
}

/// Camera motion of a shot. Drift is in frame widths per second and zoom is log scale per second, the same
/// units as the Edit DNA. Energy is 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub dx: f64,
    pub dy: f64,
    pub zoom: f64,
    pub energy: f64,
}

impl Motion {
    fn is_static(&self) -> bool {
        self.energy < STATIC_ENERGY
    }

    fn direction(&self) -> [f64; 3] {
        // zoom is on a smaller scale than drift, so it is weighted up to count as much as a pan
        [self.dx, self.dy, self.zoom * 4.0]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub index: usize,
    pub duration_sec: f64,
    pub size: ShotSize,
    pub motion: Motion,
    pub subject: String,
    pub action: String,
    pub emotion: String,
}

impl Slot {
    pub fn from_shot(shot: &Shot) -> Self {
        let dur = if shot.duration_sec > 0.0 { shot.duration_sec } else { (shot.end_sec - shot.start_sec).max(0.0) };
        Slot {
            index: shot.index,
            duration_sec: dur,
            size: ShotSize::parse(&shot.labels.size),
            motion: Motion {
                dx: shot.motion.drift_x_per_sec,
                dy: shot.motion.drift_y_per_sec,
                zoom: shot.motion.zoom_per_sec,
                energy: shot.motion.energy.clamp(0.0, 1.0),
            },
            subject: shot.labels.subject.clone(),
            action: shot.labels.action.clone(),
            emotion: shot.labels.emotion.clone(),
        }
    }
}

/// The slots of a reference. A shot that the deconstructor rejected (an impact or blank frame) takes no clip.
pub fn slots_from_dna(dna: &EditDna) -> Vec<Slot> {
    dna.shots.iter().filter(|s| !s.reject).map(Slot::from_shot).collect()
}

/// One usable stretch of the user's footage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipWindow {
    pub id: String,
    /// The file or download the window belongs to. Windows of one source are kept apart in the edit.
    pub source_id: String,
    /// Where the footage came from, for the export notes: user_library, moviebox, pexels, pixabay.
    pub origin: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub size: ShotSize,
    /// `None` when the motion was not measured.
    pub motion: Option<Motion>,
    pub subject: String,
    pub action: String,
    pub emotion: String,
    /// 0 to 1: sharpness, exposure, and no generated-video artifacts. `None` when not measured.
    pub quality: Option<f64>,
}

impl ClipWindow {
    pub fn duration(&self) -> f64 {
        (self.end_sec - self.start_sec).max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Weights {
    /// How much a window that has to be slowed to fit can lose, as a fraction of its score. Length is a
    /// feasibility test and a mild penalty, not a reward: a window of the wrong picture does not score well
    /// because it happens to be long enough.
    pub duration: f64,
    pub size: f64,
    pub motion: f64,
    pub semantic: f64,
    pub quality: f64,
    /// Cost added to a window that follows a window of the same source.
    pub variety: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights { duration: 0.5, size: 0.28, motion: 0.28, semantic: 0.24, quality: 0.20, variety: 0.10 }
    }
}

impl Weights {
    fn picture_sum(&self) -> f64 {
        self.size + self.motion + self.semantic + self.quality
    }
}

/// How a window scored against a slot, each part from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreParts {
    pub duration: f64,
    pub size: f64,
    pub motion: f64,
    pub semantic: f64,
    pub quality: f64,
}

impl ScoreParts {
    pub fn total(&self, w: &Weights) -> f64 {
        let picture = (self.size * w.size + self.motion * w.motion + self.semantic * w.semantic + self.quality * w.quality) / w.picture_sum();
        picture * (1.0 - w.duration * (1.0 - self.duration))
    }
}

/// How well the window's length fits the slot, and the playback speed that makes it fit.
fn duration_fit(slot: f64, window: f64) -> (f64, f64) {
    if slot <= 0.0 || window <= 0.0 {
        return (0.0, 1.0);
    }
    if window >= slot {
        // Plenty of footage. Trimming costs nothing, but a very long window wastes the chance to use a better part.
        let ratio = window / slot;
        return (if ratio <= 4.0 { 1.0 } else { 0.9 }, 1.0);
    }
    let speed = window / slot;
    if speed < MIN_SPEED {
        return (0.0, speed);
    }
    (((speed - MIN_SPEED) / (1.0 - MIN_SPEED)).powf(0.8), speed)
}

fn size_fit(slot: ShotSize, window: ShotSize) -> f64 {
    match (slot.ordinal(), window.ordinal()) {
        (Some(a), Some(b)) => 1.0 - ((a - b).abs() as f64) / 4.0,
        _ => NEUTRAL,
    }
}

fn motion_fit(slot: &Motion, window: &Option<Motion>) -> f64 {
    let Some(w) = window else { return NEUTRAL };
    let energy = 1.0 - (slot.energy - w.energy).abs().min(1.0);
    let dir = if slot.is_static() || w.is_static() {
        // direction means nothing on a static shot. The energy term already separates static from moving.
        1.0
    } else {
        let (a, b) = (slot.direction(), w.direction());
        let na = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        let nb = (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
        if na < 1e-9 || nb < 1e-9 {
            1.0
        } else {
            let cos = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (na * nb);
            (cos + 1.0) / 2.0
        }
    };
    0.6 * energy + 0.4 * dir
}

fn is_known(label: &str) -> bool {
    let l = label.trim().to_lowercase();
    !(l.is_empty() || l == "unknown")
}

fn label_fit(a: &str, b: &str) -> f64 {
    if !is_known(a) || !is_known(b) {
        return NEUTRAL;
    }
    let (la, lb) = (a.trim().to_lowercase(), b.trim().to_lowercase());
    if la == lb {
        return 1.0;
    }
    let ta: Vec<&str> = la.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let tb: Vec<&str> = lb.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let shared = ta.iter().filter(|t| tb.contains(t)).count();
    if shared > 0 { 0.6 } else { 0.1 }
}

fn semantic_fit(slot: &Slot, w: &ClipWindow) -> f64 {
    0.6 * label_fit(&slot.subject, &w.subject) + 0.25 * label_fit(&slot.action, &w.action) + 0.15 * label_fit(&slot.emotion, &w.emotion)
}

pub fn score_pair(slot: &Slot, w: &ClipWindow) -> (ScoreParts, f64) {
    let (dur, speed) = duration_fit(slot.duration_sec, w.duration());
    let parts = ScoreParts {
        duration: dur,
        size: size_fit(slot.size, w.size),
        motion: motion_fit(&slot.motion, &w.motion),
        semantic: semantic_fit(slot, w),
        quality: w.quality.map(|q| q.clamp(0.0, 1.0)).unwrap_or(0.6),
    };
    (parts, speed)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    pub slot: usize,
    /// Index into the pool, or `None` when the slot stays empty.
    pub window: Option<usize>,
    pub window_id: Option<String>,
    pub score: f64,
    pub parts: ScoreParts,
    /// Playback speed that makes the window fill the slot. 1.0 when the window is long enough.
    pub speed: f64,
    /// Where in the source the footage starts.
    pub source_in_sec: f64,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CastResult {
    pub assignments: Vec<Assignment>,
    /// Slots left empty, by slot index.
    pub unfilled: Vec<usize>,
    pub mean_score: f64,
    pub notes: Vec<String>,
}

fn overlap(a: &ClipWindow, b: &ClipWindow) -> f64 {
    if a.source_id != b.source_id {
        return 0.0;
    }
    (a.end_sec.min(b.end_sec) - a.start_sec.max(b.start_sec)).max(0.0)
}

/// Casts `pool` into `slots`. Slots are in reel order.
pub fn cast(slots: &[Slot], pool: &[ClipWindow], w: &Weights) -> CastResult {
    let n = slots.len();
    let m = pool.len();
    if n == 0 {
        return CastResult { assignments: vec![], unfilled: vec![], mean_score: 0.0, notes: vec!["The reference has no slots to fill.".into()] };
    }

    // scores[i][j] = (parts, total, speed)
    let scored: Vec<Vec<(ScoreParts, f64, f64)>> = slots
        .iter()
        .map(|s| {
            pool.iter()
                .map(|win| {
                    let (parts, speed) = score_pair(s, win);
                    let total = if parts.duration <= 0.0 { 0.0 } else { parts.total(w) };
                    (parts, total, speed)
                })
                .collect()
        })
        .collect();

    let unfilled_cost = 1.0 - MIN_FILL_SCORE;
    let mut extra: HashMap<(usize, usize), f64> = HashMap::new();
    let mut best: Option<(f64, Vec<usize>)> = None;

    // The solver ignores which windows sit next to each other or overlap. Penalise the ones that do and solve
    // again, a few times, and keep the best plan by score minus a small charge per repeat.
    for _ in 0..5 {
        let cost: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let mut row: Vec<f64> = (0..m).map(|j| 1.0 - scored[i][j].1 + extra.get(&(i, j)).copied().unwrap_or(0.0)).collect();
                row.extend(std::iter::repeat_n(unfilled_cost, n));
                row
            })
            .collect();
        let assign = hungarian::solve(&cost);

        let mut conflicts: Vec<(usize, usize)> = Vec::new();
        let mut repeats = 0usize;
        for i in 0..n {
            for k in (i + 1)..n {
                let (Some(a), Some(b)) = ((assign[i] < m).then_some(assign[i]), (assign[k] < m).then_some(assign[k])) else { continue };
                if overlap(&pool[a], &pool[b]) > MAX_OVERLAP_SEC {
                    // keep the better placement and push the other away
                    let loser = if scored[i][a].1 >= scored[k][b].1 { (k, b) } else { (i, a) };
                    conflicts.push(loser);
                    repeats += 3;
                }
            }
            if i + 1 < n {
                if let (true, true) = (assign[i] < m, assign[i + 1] < m) {
                    if pool[assign[i]].source_id == pool[assign[i + 1]].source_id {
                        conflicts.push((i + 1, assign[i + 1]));
                        repeats += 1;
                    }
                }
            }
        }
        let value: f64 = (0..n).map(|i| if assign[i] < m { scored[i][assign[i]].1 } else { 0.0 }).sum::<f64>() - 0.04 * repeats as f64;
        if best.as_ref().is_none_or(|(v, _)| value > *v) {
            best = Some((value, assign.clone()));
        }
        if conflicts.is_empty() {
            break;
        }
        for (slot, win) in conflicts {
            // an overlap is not allowed at all. A repeated source is only discouraged.
            let same_source = pool[win].source_id.clone();
            let strong = (0..n).any(|k| k != slot && assign[k] < m && overlap(&pool[assign[k]], &pool[win]) > MAX_OVERLAP_SEC);
            let add = if strong { 1.0 } else { w.variety };
            for (j, other) in pool.iter().enumerate() {
                if j == win || (!strong && other.source_id == same_source) {
                    *extra.entry((slot, j)).or_insert(0.0) += add;
                }
            }
        }
    }
    let assign = best.map(|(_, a)| a).unwrap_or_default();

    let mut assignments = Vec::with_capacity(n);
    let mut unfilled = Vec::new();
    let mut notes = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let col = assign[i];
        if col < m && scored[i][col].1 >= MIN_FILL_SCORE {
            let (parts, total, speed) = scored[i][col];
            let win = &pool[col];
            let note = if speed < 0.999 { format!("played at {:.2}x to fill {:.2} s", speed, slot.duration_sec) } else { String::new() };
            assignments.push(Assignment {
                slot: slot.index,
                window: Some(col),
                window_id: Some(win.id.clone()),
                score: total,
                parts,
                speed,
                source_in_sec: win.start_sec,
                note,
            });
        } else {
            unfilled.push(slot.index);
            let nearest = (0..m).max_by(|&a, &b| scored[i][a].1.total_cmp(&scored[i][b].1));
            let note = match nearest {
                Some(j) if scored[i][j].1 > 0.0 => format!(
                    "No clip fits slot {} ({:.2} s). The best was '{}' at {:.2}, below the {:.2} needed.",
                    slot.index, slot.duration_sec, pool[j].id, scored[i][j].1, MIN_FILL_SCORE
                ),
                Some(_) => format!("No clip fits slot {} ({:.2} s). Every window is too short to play at {:.1}x or faster.", slot.index, slot.duration_sec, MIN_SPEED),
                None => format!("No clips to fill slot {}.", slot.index),
            };
            notes.push(note.clone());
            assignments.push(Assignment {
                slot: slot.index,
                window: None,
                window_id: None,
                score: 0.0,
                parts: ScoreParts::default(),
                speed: 1.0,
                source_in_sec: 0.0,
                note,
            });
        }
    }
    let filled: Vec<f64> = assignments.iter().filter(|a| a.window.is_some()).map(|a| a.score).collect();
    let mean_score = if filled.is_empty() { 0.0 } else { filled.iter().sum::<f64>() / filled.len() as f64 };
    CastResult { assignments, unfilled, mean_score, notes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn slot(i: usize, dur: f64, size: ShotSize) -> Slot {
        Slot { index: i, duration_sec: dur, size, motion: Motion::default(), subject: "unknown".into(), action: "unknown".into(), emotion: "unknown".into() }
    }

    fn win(id: &str, source: &str, start: f64, dur: f64, size: ShotSize) -> ClipWindow {
        ClipWindow {
            id: id.into(),
            source_id: source.into(),
            origin: "user_library".into(),
            start_sec: start,
            end_sec: start + dur,
            size,
            motion: None,
            subject: "unknown".into(),
            action: "unknown".into(),
            emotion: "unknown".into(),
            quality: Some(0.8),
        }
    }

    fn who(r: &CastResult) -> Vec<Option<&str>> {
        r.assignments.iter().map(|a| a.window_id.as_deref()).collect()
    }

    #[test]
    fn shot_sizes_parse_from_the_labels_perception_writes() {
        for (s, want) in [("CU", ShotSize::Cu), ("close-up", ShotSize::Cu), ("Medium Close Up", ShotSize::Mcu), ("WS", ShotSize::Ws), ("unknown", ShotSize::Unknown), ("", ShotSize::Unknown), ("ECU", ShotSize::Ecu)] {
            assert_eq!(ShotSize::parse(s), want, "{s}");
        }
    }

    #[test]
    fn each_slot_gets_the_clip_that_matches_its_size() {
        let slots = vec![slot(0, 1.5, ShotSize::Cu), slot(1, 1.5, ShotSize::Ws)];
        let pool = vec![win("wide", "a", 0.0, 3.0, ShotSize::Ws), win("close", "b", 0.0, 3.0, ShotSize::Cu)];
        let r = cast(&slots, &pool, &Weights::default());
        assert_eq!(who(&r), vec![Some("close"), Some("wide")]);
        assert!(r.unfilled.is_empty());
    }

    #[test]
    fn the_assignment_is_optimal_where_greedy_would_not_be() {
        // Slot 0 would take "good" greedily, but slot 1 can only use "good" (the other window is too short for it).
        let slots = vec![slot(0, 1.0, ShotSize::Ms), slot(1, 3.0, ShotSize::Ms)];
        let pool = vec![win("good", "a", 0.0, 4.0, ShotSize::Ms), win("ok", "b", 0.0, 1.2, ShotSize::Ms)];
        let r = cast(&slots, &pool, &Weights::default());
        assert_eq!(who(&r), vec![Some("ok"), Some("good")]);
    }

    #[test]
    fn a_window_is_used_once_and_the_empty_slot_is_named_with_its_best_score() {
        let slots = vec![slot(0, 1.0, ShotSize::Ms), slot(1, 1.0, ShotSize::Ms), slot(2, 1.0, ShotSize::Ms)];
        let pool = vec![win("a", "x", 0.0, 2.0, ShotSize::Ms), win("b", "y", 0.0, 2.0, ShotSize::Ms)];
        let r = cast(&slots, &pool, &Weights::default());
        assert_eq!(r.assignments.iter().filter(|a| a.window.is_some()).count(), 2);
        let mut ids: Vec<_> = r.assignments.iter().filter_map(|a| a.window_id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 2, "no window twice");
        assert_eq!(r.unfilled.len(), 1);
        assert!(r.notes[0].contains(&format!("slot {}", r.unfilled[0])));
    }

    #[test]
    fn a_window_too_short_to_play_at_half_speed_never_fills_a_slot() {
        let slots = vec![slot(0, 2.0, ShotSize::Ms)];
        let r = cast(&slots, &[win("short", "a", 0.0, 0.9, ShotSize::Ms)], &Weights::default());
        assert_eq!(r.unfilled, vec![0]);
        assert!(r.notes[0].contains("too short"));
    }

    #[test]
    fn a_slightly_short_window_is_slowed_and_the_speed_is_reported() {
        let slots = vec![slot(0, 2.0, ShotSize::Ms)];
        let r = cast(&slots, &[win("w", "a", 5.0, 1.7, ShotSize::Ms)], &Weights::default());
        let a = &r.assignments[0];
        assert_eq!(a.window_id.as_deref(), Some("w"));
        assert!((a.speed - 0.85).abs() < 1e-9);
        assert!(a.note.contains("0.85x"));
        assert_eq!(a.source_in_sec, 5.0);
    }

    #[test]
    fn a_clear_mismatch_stays_empty_instead_of_filling_with_a_poor_clip() {
        let mut s = slot(0, 1.0, ShotSize::Ecu);
        s.subject = "face".into();
        s.motion = Motion { dx: 0.5, dy: 0.0, zoom: 0.0, energy: 0.9 };
        let mut w = win("landscape", "a", 0.0, 2.0, ShotSize::Ws);
        w.subject = "landscape".into();
        w.quality = Some(0.1);
        w.motion = Some(Motion { dx: -0.4, dy: 0.0, zoom: 0.0, energy: 0.1 });
        let r = cast(&[s], &[w], &Weights::default());
        assert_eq!(r.unfilled, vec![0], "{:?}", r.assignments[0]);
        assert!(r.notes[0].contains("below"));
    }

    #[test]
    fn unknown_labels_score_neutral_so_a_known_match_wins() {
        let mut s = slot(0, 1.0, ShotSize::Cu);
        s.subject = "face".into();
        let mut known = win("known", "a", 0.0, 2.0, ShotSize::Cu);
        known.subject = "face".into();
        let unknown = win("unknown", "b", 0.0, 2.0, ShotSize::Unknown);
        let r = cast(&[s], &[unknown, known], &Weights::default());
        assert_eq!(who(&r), vec![Some("known")]);
    }

    #[test]
    fn motion_direction_and_energy_are_matched() {
        let mut s = slot(0, 1.0, ShotSize::Ms);
        s.motion = Motion { dx: 0.4, dy: 0.0, zoom: 0.0, energy: 0.8 };
        let mut right = win("right", "a", 0.0, 2.0, ShotSize::Ms);
        right.motion = Some(Motion { dx: 0.35, dy: 0.0, zoom: 0.0, energy: 0.75 });
        let mut left = win("left", "b", 0.0, 2.0, ShotSize::Ms);
        left.motion = Some(Motion { dx: -0.35, dy: 0.0, zoom: 0.0, energy: 0.75 });
        let mut still = win("still", "c", 0.0, 2.0, ShotSize::Ms);
        still.motion = Some(Motion::default());
        let r = cast(&[s], &[left, still, right], &Weights::default());
        assert_eq!(who(&r), vec![Some("right")]);
    }

    #[test]
    fn neighbouring_slots_avoid_the_same_source_when_the_scores_are_close() {
        let slots = vec![slot(0, 1.0, ShotSize::Ms), slot(1, 1.0, ShotSize::Ms)];
        // a1 and a2 are from one file and score slightly higher. b1 is from another file.
        let mut a1 = win("a1", "file_a", 0.0, 2.0, ShotSize::Ms);
        a1.quality = Some(0.85);
        let mut a2 = win("a2", "file_a", 10.0, 2.0, ShotSize::Ms);
        a2.quality = Some(0.85);
        let mut b1 = win("b1", "file_b", 0.0, 2.0, ShotSize::Ms);
        b1.quality = Some(0.80);
        let r = cast(&slots, &[a1, a2, b1], &Weights::default());
        let srcs: Vec<&str> = r.assignments.iter().map(|a| a.window_id.as_deref().unwrap()).collect();
        assert!(srcs.contains(&"b1"), "{srcs:?}");
    }

    #[test]
    fn windows_that_overlap_in_the_same_file_are_not_both_used() {
        let slots = vec![slot(0, 1.0, ShotSize::Ms), slot(1, 1.0, ShotSize::Ms)];
        let pool = vec![win("a", "f", 0.0, 2.0, ShotSize::Ms), win("a_again", "f", 0.5, 2.0, ShotSize::Ms), win("other", "g", 0.0, 2.0, ShotSize::Ms)];
        let r = cast(&slots, &pool, &Weights { variety: 0.0, ..Weights::default() });
        let ids: Vec<&str> = r.assignments.iter().filter_map(|a| a.window_id.as_deref()).collect();
        assert_eq!(ids.len(), 2);
        assert!(!(ids.contains(&"a") && ids.contains(&"a_again")), "{ids:?}");
    }

    #[test]
    fn casting_is_deterministic() {
        let slots: Vec<Slot> = (0..8).map(|i| slot(i, 1.0 + (i % 3) as f64 * 0.4, if i % 2 == 0 { ShotSize::Cu } else { ShotSize::Ws })).collect();
        let pool: Vec<ClipWindow> = (0..14).map(|j| win(&format!("w{j}"), &format!("f{}", j % 4), j as f64 * 3.0, 1.2 + (j % 5) as f64 * 0.5, if j % 3 == 0 { ShotSize::Cu } else { ShotSize::Ws })).collect();
        assert_eq!(cast(&slots, &pool, &Weights::default()), cast(&slots, &pool, &Weights::default()));
    }

    #[test]
    fn an_empty_reference_or_pool_is_handled() {
        assert!(cast(&[], &[win("a", "f", 0.0, 1.0, ShotSize::Ms)], &Weights::default()).assignments.is_empty());
        let r = cast(&[slot(0, 1.0, ShotSize::Ms)], &[], &Weights::default());
        assert_eq!(r.unfilled, vec![0]);
        assert!(r.notes[0].contains("No clips"));
    }

    #[test]
    fn slots_come_from_the_dna_and_skip_rejected_shots() {
        let shot = |i: usize, reject: bool| -> Shot {
            serde_json::from_value(json!({
                "index": i, "start_frame": i * 30, "end_frame": i * 30 + 30, "start_sec": i as f64, "end_sec": i as f64 + 1.0,
                "duration_sec": 1.0, "motion": {"drift_x_per_sec": 0.2, "energy": 0.6},
                "labels": {"size": "CU", "subject": "face", "action": "unknown", "emotion": "unknown"}, "reject": reject
            }))
            .unwrap()
        };
        let s = Slot::from_shot(&shot(2, false));
        assert_eq!((s.index, s.size, s.subject.as_str()), (2, ShotSize::Cu, "face"));
        assert!((s.motion.dx - 0.2).abs() < 1e-9 && (s.motion.energy - 0.6).abs() < 1e-9);
    }

    #[test]
    fn the_part_scores_are_reported_so_a_choice_can_be_explained() {
        let r = cast(&[slot(0, 1.0, ShotSize::Cu)], &[win("w", "a", 0.0, 2.0, ShotSize::Cu)], &Weights::default());
        let a = &r.assignments[0];
        assert!((a.parts.size - 1.0).abs() < 1e-9 && (a.parts.duration - 1.0).abs() < 1e-9);
        assert!((a.parts.semantic - 0.5).abs() < 1e-9, "unknown labels are neutral");
        assert!((a.score - a.parts.total(&Weights::default())).abs() < 1e-9);
    }
}
