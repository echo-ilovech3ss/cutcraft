//! The fidelity loop: render the compiled edit, measure the render the way the reference was measured,
//! compare the two Edit DNA documents, and correct what can be corrected.
//!
//! Measuring the output with the same deconstructor that measured the reference closes the loop on what a
//! viewer sees, not on what the spec asked for. If a shake of 2% width reads as 1.4% on the user's footage,
//! the next round asks for more.
//!
//! What the loop can correct is strength: shake amplitude, zoom scale, flash alpha, RGB split size, flicker
//! depth and bar height. Each round multiplies those by the ratio of the reference's measured value to the
//! output's, limited to 0.5x to 2x overall. What it cannot correct is reported as a problem with its cause:
//! cut times (they come from the casting and the clips, not from a strength), missing footage, a copied
//! watermark, or frames that match the reference.
//!
//! The visual check is part of the verdict. An edit that passes every number but reproduces the reference's
//! pixels still fails.

use super::ir::{FxKind, FxSpec};
use super::{EditDna, Effect, Transition};
use anyhow::Result;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const GAIN_MIN: f64 = 0.5;
const GAIN_MAX: f64 = 2.0;
/// A kind with misses and no matches gets this much stronger each round.
const MISS_BOOST: f64 = 1.25;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Thresholds {
    /// Largest cut error in frames. The deconstructor places a cut next to a flash or an impact frame within
    /// two frames, so two is the tightest value that does not fail correct renders.
    pub cut_frames: u32,
    /// Event match window in frames.
    pub event_frames: u32,
    /// F1 over flash, zoom punch and RGB split. The deconstructor reads these on the reference's clean slates
    /// almost perfectly, but on drifting footage it misses punches in the middle of a shot, so 0.65 is the
    /// floor that a render with every effect present still reaches (0.71 on the end to end test, where an
    /// independent frame analysis confirmed each punch). See `docs/fidelity.md`.
    pub key_f1: f64,
    /// Largest bias of a strength parameter: the median ratio of reference to output on matched events must lie
    /// within 1 / (1 + x) and 1 + x. Scatter between single events does not fail a kind.
    pub strength_err: f64,
    /// Largest normalised difference between the two grades.
    pub grade_delta: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds { cut_frames: 2, event_frames: 2, key_f1: 0.65, strength_err: 0.25, grade_delta: 0.12 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CutScore {
    pub expected: usize,
    pub found: usize,
    pub missed: usize,
    pub extra: usize,
    pub max_err_frames: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct KindScore {
    pub expected: usize,
    pub found: usize,
    pub matched: usize,
    pub f1: f64,
    /// Mean relative error of the strength parameter over the matches. `None` for kinds without one.
    pub strength_err: Option<f64>,
    /// Median of reference strength over output strength on the matches. 1.0 is exact.
    pub strength_ratio: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Comparison {
    pub cuts: CutScore,
    pub kinds: BTreeMap<String, KindScore>,
    pub key_f1: f64,
    pub grade_delta: Option<f64>,
    pub duration_delta_sec: f64,
    pub text_expected: usize,
    pub text_found: usize,
    /// `Some(false)` when frames of the output match the reference. `None` when the check did not run.
    pub original: Option<bool>,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Comparison {
    pub fn passed(&self) -> bool {
        self.problems.is_empty()
    }

    /// Fewer problems first, then the better F1. Used to keep the best round.
    fn rank(&self) -> (usize, i64) {
        (self.problems.len(), -((self.key_f1 * 1000.0).round() as i64))
    }
}

/// The reference's value of the one strength parameter that the loop corrects.
fn strength(e: &Effect) -> Option<f64> {
    match e {
        Effect::ZoomPunch { scale, .. } => Some(scale - 1.0),
        Effect::Shake { amp, .. } => Some(*amp),
        Effect::Flash { alpha, .. } => Some(*alpha),
        Effect::RgbSplit { frac, .. } => Some(*frac),
        Effect::Flicker { alpha, .. } => Some(*alpha),
        Effect::Letterbox { frac, .. } => Some(*frac),
        _ => None,
    }
}

fn f1(tp: usize, fp: usize, fn_: usize) -> f64 {
    let p = if tp + fp > 0 { tp as f64 / (tp + fp) as f64 } else { 1.0 };
    let r = if tp + fn_ > 0 { tp as f64 / (tp + fn_) as f64 } else { 1.0 };
    if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// How far two grades are apart, each parameter divided by its range, the worst one reported.
pub fn grade_delta(a: &super::GradeParams, b: &super::GradeParams) -> f64 {
    let tint = |x: Option<[f64; 3]>, y: Option<[f64; 3]>| -> f64 {
        let (x, y) = (x.unwrap_or([0.0; 3]), y.unwrap_or([0.0; 3]));
        (0..3).map(|i| (x[i] - y[i]).abs() / 0.3).fold(0.0, f64::max)
    };
    [
        (a.contrast - b.contrast).abs() / 1.0,
        (a.crush - b.crush).abs() / 0.2,
        (a.lift - b.lift).abs() / 0.2,
        (a.saturation - b.saturation).abs() / 2.0,
        tint(a.shadow_tint, b.shadow_tint),
        tint(a.highlight_tint, b.highlight_tint),
    ]
    .into_iter()
    .fold(0.0, f64::max)
}

/// Compares the output's DNA with the reference's. `text_expected` is how many text layers the spec asked for.
pub fn compare(reference: &EditDna, output: &EditDna, text_expected: usize, th: &Thresholds) -> Comparison {
    let mut c = Comparison::default();
    let fps = reference.source.fps;

    // ---- cuts
    let want = reference.cut_frames();
    let got = output.cut_frames();
    let mut used = vec![false; got.len()];
    let mut max_err = 0u32;
    let mut missed = 0usize;
    for (k, w) in want.iter().enumerate() {
        // a dissolve has no single frame, so it gets a window as wide as the blend
        let dissolve = reference.shots.iter().skip(1).nth(k).filter(|s| s.transition_in == Transition::Dissolve).and_then(|s| s.dissolve_frames).unwrap_or(0);
        let tol = th.cut_frames.max(dissolve / 2 + 1);
        let best = got.iter().enumerate().filter(|(j, _)| !used[*j]).min_by_key(|(_, g)| (**g as i64 - *w as i64).abs());
        match best {
            Some((j, g)) if ((*g as i64 - *w as i64).unsigned_abs() as u32) <= tol => {
                used[j] = true;
                max_err = max_err.max((*g as i64 - *w as i64).unsigned_abs() as u32);
            }
            _ => missed += 1,
        }
    }
    // A flash or an impact frame fades back like a dissolve, so the dissolve finder reads a blend that is not
    // there. A boundary that appears just after such an effect is the effect, not a cut.
    let after_flash = |g: u32| reference.events.iter().any(|e| matches!(e.effect.kind(), "flash" | "impact_frame") && g >= e.frame && g <= e.frame + 8);
    let unmatched: Vec<u32> = got.iter().enumerate().filter(|(j, _)| !used[*j]).map(|(_, g)| *g).collect();
    let excused = unmatched.iter().filter(|g| after_flash(**g)).count();
    if excused > 0 {
        c.warnings.push(format!("{excused} extra cut(s) right after a flash or impact frame were not counted, because the effect fading back reads as a dissolve."));
    }
    c.cuts = CutScore { expected: want.len(), found: got.len(), missed, extra: unmatched.len() - excused, max_err_frames: max_err };
    if c.cuts.missed > 0 || c.cuts.extra > 0 || c.cuts.max_err_frames > th.cut_frames {
        c.problems.push(format!(
            "cuts: {} of {} reference cuts missed, {} extra, worst error {} frame(s). Cut times come from the casting and the clips, so strengths cannot fix this.",
            c.cuts.missed, c.cuts.expected, c.cuts.extra, c.cuts.max_err_frames
        ));
    }

    // ---- effects
    let tol = th.event_frames as i64;
    let mut kinds: Vec<&str> = reference.events.iter().map(|e| e.effect.kind()).chain(output.events.iter().map(|e| e.effect.kind())).collect();
    kinds.sort();
    kinds.dedup();
    let (mut ktp, mut kfp, mut kfn) = (0usize, 0usize, 0usize);
    for kind in kinds {
        let r: Vec<&super::Event> = reference.events_of(kind).collect();
        let o: Vec<&super::Event> = output.events_of(kind).collect();
        let mut taken = vec![false; o.len()];
        let mut pairs: Vec<(&super::Event, &super::Event)> = Vec::new();
        for re in &r {
            let best = o.iter().enumerate().filter(|(j, _)| !taken[*j]).min_by_key(|(_, oe)| (oe.frame as i64 - re.frame as i64).abs());
            if let Some((j, oe)) = best {
                if (oe.frame as i64 - re.frame as i64).abs() <= tol {
                    taken[j] = true;
                    pairs.push((re, oe));
                }
            }
        }
        let (tp, fp, fn_) = (pairs.len(), o.len() - pairs.len(), r.len() - pairs.len());
        let mut ratios: Vec<f64> = Vec::new();
        let mut errs: Vec<f64> = Vec::new();
        for (re, oe) in &pairs {
            if let (Some(rs), Some(os)) = (strength(&re.effect), strength(&oe.effect)) {
                if rs > 1e-9 && os > 1e-9 {
                    ratios.push(rs / os);
                    errs.push((os - rs).abs() / rs);
                }
            }
        }
        let has_strength = r.first().and_then(|e| strength(&e.effect)).is_some();
        // The bar height is read from the frame edge inward and stops at the first row that is not black. The
        // user's watermark sits inside the bottom bar, so the bar reads far shorter than it is. Without a
        // trustworthy reading the strength is left alone, so the loop cannot double a bar that is already right.
        let bars_hidden = kind == "letterbox" && !errs.is_empty() && (!output.branding.is_empty() || output.overlays.iter().any(|o| o.kind == "watermark"));
        if bars_hidden {
            c.warnings.push("letterbox strength was not compared: a watermark crosses the bars, so their height cannot be read from the output.".into());
            errs.clear();
            ratios.clear();
        }
        c.kinds.insert(
            kind.to_string(),
            KindScore {
                expected: r.len(),
                found: o.len(),
                matched: tp,
                f1: f1(tp, fp, fn_),
                strength_err: (has_strength && !errs.is_empty()).then(|| median(&mut errs)),
                strength_ratio: (!ratios.is_empty()).then(|| median(&mut ratios)),
            },
        );
        if matches!(kind, "flash" | "zoom_punch" | "rgb_split") {
            ktp += tp;
            kfp += fp;
            kfn += fn_;
        }
    }
    c.key_f1 = f1(ktp, kfp, kfn);
    if c.key_f1 < th.key_f1 {
        c.problems.push(format!("effects: flash, zoom punch and RGB split score F1 {:.2}, below {:.2}.", c.key_f1, th.key_f1));
    }
    // Only a bias fails a kind. The loop corrects the median ratio, but the strength of a single event scatters
    // on footage that moves by itself (a shake measured 0.25x to 4x of what was drawn), and a gain cannot
    // remove scatter. `strength_err` still reports it.
    for (kind, s) in &c.kinds {
        if let Some(ratio) = s.strength_ratio {
            let (lo, hi) = (1.0 / (1.0 + th.strength_err), 1.0 + th.strength_err);
            if ratio < lo || ratio > hi {
                c.problems.push(format!("{kind}: strength is biased, the output reads {:.2}x of the reference (allowed {:.2}x to {:.2}x).", 1.0 / ratio, 1.0 / hi, 1.0 / lo));
            }
        }
    }

    // ---- grade
    if reference.grade.graded && output.grade.graded {
        // The grade is read off the picture by fitting it against what neutral content looks like. On footage
        // that is far from neutral (saturated scenes, a night shot against a day reference) the fit says so
        // with a low confidence, and two such fits cannot be compared. The renderer and the fitter share one
        // grade function and a test recovers a known grade on neutral footage, so the grade is checked there.
        let low = |g: &super::Grade| g.fit.confidence.eq_ignore_ascii_case("low");
        if low(&reference.grade) || low(&output.grade) {
            let who = match (low(&reference.grade), low(&output.grade)) {
                (true, true) => "the reference and the output",
                (true, false) => "the reference",
                _ => "the output",
            };
            c.warnings.push(format!("grade was not compared: the fit on {who} has low confidence, because a grade can only be read reliably off footage close to neutral."));
        } else {
            let d = grade_delta(&reference.grade.params, &output.grade.params);
            c.grade_delta = Some(d);
            if d > th.grade_delta {
                c.problems.push(format!("grade: the output's look is {:.0}% of a parameter range away from the reference's, above {:.0}%.", d * 100.0, th.grade_delta * 100.0));
            }
        }
    } else if reference.grade.graded != output.grade.graded {
        c.problems.push(format!("grade: the reference is {}graded and the output is {}graded.", if reference.grade.graded { "" } else { "not " }, if output.grade.graded { "" } else { "not " }));
    }

    // ---- length, text, branding
    c.duration_delta_sec = output.source.duration_sec - reference.source.duration_sec;
    if c.duration_delta_sec.abs() > 2.0 / fps {
        c.warnings.push(format!("length differs by {:+.2} s from the reference.", c.duration_delta_sec));
    }
    c.text_expected = text_expected;
    c.text_found = output.text_layers.iter().filter(|l| !l.branding).count();
    if text_expected > 0 && c.text_found == 0 {
        c.warnings.push("no text was read in the output. Text that pops in and out quickly is sometimes missed by OCR.".into());
    }
    let ref_handles = reference.branding_handles();
    let leaked: Vec<String> = output.branding_handles().into_iter().filter(|h| ref_handles.contains(h)).collect();
    if !leaked.is_empty() {
        c.problems.push(format!("the output carries the reference creator's handle {}.", leaked.join(", ")));
    }
    c
}

/// Per-kind multipliers on the strength parameters.
pub type Gains = BTreeMap<String, f64>;

/// The spec with each kind's strength scaled by its gain.
pub fn apply_gains(base: &FxSpec, gains: &Gains) -> FxSpec {
    let mut fx = base.clone();
    for e in &mut fx.events {
        let g = gains.get(e.name.as_str()).copied().unwrap_or(1.0);
        if (g - 1.0).abs() < 1e-9 {
            continue;
        }
        match &mut e.kind {
            FxKind::ZoomPunch { scale, .. } => *scale = (1.0 + (*scale - 1.0) * g).min(2.0),
            FxKind::Shake { amp, rot_deg, .. } => {
                *amp = (*amp * g).min(0.12);
                *rot_deg = (*rot_deg * g).min(8.0);
            }
            FxKind::Flash { alpha, .. } => *alpha = (*alpha * g).min(1.0),
            FxKind::RgbSplit { px, .. } => *px = (*px * g).min(0.08),
            FxKind::Flicker { alpha, .. } => *alpha = (*alpha * g).min(0.95),
            FxKind::Letterbox { frac, .. } => *frac = (*frac * g).min(0.45),
            _ => {}
        }
    }
    fx
}

/// The gains for the next round, from what this round measured.
pub fn next_gains(prev: &Gains, cmp: &Comparison) -> Gains {
    let mut next = prev.clone();
    for (kind, s) in &cmp.kinds {
        let cur = prev.get(kind).copied().unwrap_or(1.0);
        let want = match (s.strength_ratio, s.matched, s.expected) {
            (Some(ratio), m, _) if m > 0 => Some(cur * ratio),
            // nothing was read for a kind the reference has: make it stronger, within the same limit
            (_, 0, e) if e > 0 && s.found == 0 && strength_kind(kind) => Some(cur * MISS_BOOST),
            _ => None,
        };
        if let Some(g) = want {
            next.insert(kind.clone(), g.clamp(GAIN_MIN, GAIN_MAX));
        }
    }
    next
}

fn strength_kind(kind: &str) -> bool {
    matches!(kind, "zoom_punch" | "shake" | "flash" | "rgb_split" | "flicker" | "letterbox")
}

/// What the loop needs from the outside world. Real runs use the renderer and the deconstructor. The tests
/// use a stand-in that returns a DNA with known errors.
pub trait Stage: Send + Sync {
    /// Renders the edit with `fx` and returns the video.
    fn render<'a>(&'a self, fx: &'a FxSpec, round: usize) -> BoxFuture<'a, Result<PathBuf>>;
    /// Measures a rendered video.
    fn measure<'a>(&'a self, video: &'a Path) -> BoxFuture<'a, Result<EditDna>>;
    /// `Some(true)` when the video shares no frames with the reference. `None` when the check is unavailable.
    fn original<'a>(&'a self, video: &'a Path) -> BoxFuture<'a, Result<Option<bool>>>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Round {
    pub round: usize,
    pub gains: Gains,
    pub video: PathBuf,
    pub comparison: Comparison,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoopResult {
    pub rounds: Vec<Round>,
    /// Index into `rounds` of the best one.
    pub best: usize,
    pub passed: bool,
}

impl LoopResult {
    pub fn best_round(&self) -> &Round {
        &self.rounds[self.best]
    }

    /// One short paragraph for the chat.
    pub fn summary(&self) -> String {
        let b = self.best_round();
        let c = &b.comparison;
        let head = if self.passed {
            format!("The edit matches the reference after {} render(s).", self.rounds.len())
        } else {
            format!("The edit does not fully match the reference after {} render(s).", self.rounds.len())
        };
        let mut s = format!(
            "{head} Cuts: {} of {} within {} frame(s). Flash, zoom and RGB split F1 {:.2}.",
            c.cuts.expected - c.cuts.missed,
            c.cuts.expected,
            c.cuts.max_err_frames.max(1),
            c.key_f1
        );
        if let Some(g) = c.grade_delta {
            s.push_str(&format!(" Grade is {:.0}% of a range off.", g * 100.0));
        }
        for p in &c.problems {
            s.push_str(&format!(" {p}"));
        }
        for w in &c.warnings {
            s.push_str(&format!(" Note: {w}"));
        }
        s
    }
}

/// Renders, measures and corrects until the edit passes or `max_rounds` renders are done. Returns the best
/// round, not necessarily the last.
pub async fn run_loop(reference: &EditDna, base: &FxSpec, stage: &dyn Stage, max_rounds: usize, th: &Thresholds) -> Result<LoopResult> {
    let mut rounds: Vec<Round> = Vec::new();
    let mut gains: Gains = Gains::new();
    for round in 0..max_rounds.max(1) {
        let fx = apply_gains(base, &gains);
        let video = stage.render(&fx, round).await?;
        let measured = stage.measure(&video).await?;
        let mut comparison = compare(reference, &measured, base.text_layers.len(), th);
        comparison.original = stage.original(&video).await?;
        if comparison.original == Some(false) {
            comparison.problems.push("frames of the output match the reference. Use your own footage.".into());
        }
        let next = next_gains(&gains, &comparison);
        let done = comparison.passed();
        // corrections that move a gain by under 3% are noise and end the loop
        let settled = next.iter().all(|(k, v)| (v - gains.get(k).copied().unwrap_or(1.0)).abs() < 0.03);
        rounds.push(Round { round, gains: gains.clone(), video, comparison });
        if done || settled {
            break;
        }
        gains = next;
    }
    let best = rounds.iter().enumerate().min_by_key(|(_, r)| r.comparison.rank()).map(|(i, _)| i).unwrap_or(0);
    let passed = rounds[best].comparison.passed();
    Ok(LoopResult { rounds, best, passed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dna::ir::FxEvent;
    use std::sync::Mutex;

    const FIXTURE: &str = include_str!("fixtures/slate30.dna.json");

    fn dna() -> EditDna {
        EditDna::from_json(FIXTURE).unwrap()
    }

    fn th() -> Thresholds {
        Thresholds::default()
    }

    /// What a correct output looks like to the deconstructor: the reference's measurements without its creator's mark.
    fn clean(d: &EditDna) -> EditDna {
        let mut o = d.clone();
        o.branding.clear();
        o.overlays.retain(|x| x.kind != "watermark");
        o
    }

    #[test]
    fn a_document_matches_itself() {
        // the fixture's own grade fit is low confidence, which would skip the grade check, so say it is confident
        let d = with_confidence(&dna(), "high");
        let c = compare(&d, &clean(&d), 0, &th());
        assert!(c.passed(), "{:?}", c.problems);
        assert_eq!(c.cuts.missed, 0);
        assert_eq!(c.cuts.extra, 0);
        assert!((c.key_f1 - 1.0).abs() < 1e-9);
        assert_eq!(c.grade_delta, Some(0.0));
        for s in c.kinds.values() {
            assert!((s.f1 - 1.0).abs() < 1e-9);
            if let Some(r) = s.strength_ratio {
                assert!((r - 1.0).abs() < 1e-9);
            }
        }
    }

    /// The reference with every strength multiplied, as if the render came out weaker or stronger.
    fn scaled(d: &EditDna, k: f64) -> EditDna {
        let mut o = clean(d);
        for e in &mut o.events {
            match &mut e.effect {
                Effect::ZoomPunch { scale, .. } => *scale = 1.0 + (*scale - 1.0) * k,
                Effect::Shake { amp, .. } => *amp *= k,
                Effect::Flash { alpha, .. } => *alpha *= k,
                Effect::RgbSplit { frac, .. } => *frac *= k,
                _ => {}
            }
        }
        o
    }

    #[test]
    fn a_weak_render_is_reported_with_its_ratio() {
        let d = dna();
        let c = compare(&d, &scaled(&d, 0.6), 0, &th());
        let z = &c.kinds["zoom_punch"];
        assert!((z.strength_ratio.unwrap() - 1.0 / 0.6).abs() < 1e-6);
        assert!(!c.passed());
        assert!(c.problems.iter().any(|p| p.starts_with("zoom_punch")), "{:?}", c.problems);
    }

    #[test]
    fn one_mismeasured_event_does_not_fail_a_kind_whose_other_events_are_right() {
        let d = dna();
        let mut o = clean(&d);
        let mut hit = false;
        for e in &mut o.events {
            if let Effect::Flash { alpha, .. } = &mut e.effect {
                if !hit {
                    *alpha *= 6.0;
                    hit = true;
                }
            }
        }
        assert!(hit, "the fixture has flashes");
        let c = compare(&d, &o, 0, &th());
        assert!(!c.problems.iter().any(|p| p.starts_with("flash: strength")), "{:?}", c.problems);
        assert!((c.kinds["flash"].strength_ratio.unwrap() - 1.0).abs() < 1e-9, "the median ignores the outlier");
    }

    #[test]
    fn a_watermark_over_the_bars_leaves_the_letterbox_strength_alone() {
        let d = dna();
        assert!(d.events_of("letterbox").next().is_some(), "the fixture has a letterbox");
        let mut o = clean(&d);
        for e in &mut o.events {
            if let Effect::Letterbox { frac, .. } = &mut e.effect {
                *frac *= 0.25;
            }
        }
        // without a watermark the short bar is reported and corrected
        let plain = compare(&d, &o, 0, &th());
        assert!(plain.kinds["letterbox"].strength_ratio.is_some());
        // with the user's mark in the output, the reading cannot be trusted, so nothing is corrected
        assert!(!d.branding.is_empty(), "the fixture carries a watermark");
        o.branding = d.branding.clone();
        let marked = compare(&d, &o, 0, &th());
        let lb = &marked.kinds["letterbox"];
        assert!(lb.strength_ratio.is_none() && lb.strength_err.is_none());
        assert!(marked.warnings.iter().any(|w| w.contains("letterbox strength was not compared")), "{:?}", marked.warnings);
        assert!(!next_gains(&Gains::new(), &marked).contains_key("letterbox"));
    }

    #[test]
    fn scatter_without_bias_passes_and_a_systematic_error_fails() {
        let d = dna();
        // every flash twice as strong is a bias
        let c = compare(&d, &scaled(&d, 2.0), 0, &th());
        assert!(c.problems.iter().any(|p| p.starts_with("flash: strength is biased")), "{:?}", c.problems);
        // alternate flashes 3x too strong and 3x too weak: the median ratio is still near 1, the scatter is large
        let mut o = clean(&d);
        let mut up = true;
        for e in &mut o.events {
            if let Effect::Flash { alpha, .. } = &mut e.effect {
                *alpha *= if up { 3.0 } else { 1.0 / 3.0 };
                up = !up;
            }
        }
        let c2 = compare(&d, &o, 0, &th());
        assert!(c2.kinds["flash"].strength_err.unwrap() > 0.5, "the scatter is reported");
        let ratio = c2.kinds["flash"].strength_ratio.unwrap();
        // five flashes alternate 3, 1/3, 3, 1/3, 3 so the median ratio (ref/out) is 3 or 1/3, which is a bias.
        // The point of the rule is the unbiased case, checked next.
        assert!(ratio > 1.25 || ratio < 0.8);
        let mut balanced = clean(&d);
        let mut k = 0;
        for e in &mut balanced.events {
            if let Effect::Flash { alpha, .. } = &mut e.effect {
                *alpha *= [1.0, 2.0, 1.0, 0.5, 1.0, 1.0][k % 6];
                k += 1;
            }
        }
        let c3 = compare(&d, &balanced, 0, &th());
        assert!(!c3.problems.iter().any(|p| p.starts_with("flash: strength")), "{:?}", c3.problems);
        assert!(c3.kinds["flash"].strength_err.unwrap() >= 0.0);
    }

    #[test]
    fn a_boundary_right_after_a_flash_or_impact_frame_is_not_an_extra_cut() {
        let d = dna();
        let flash = d.events.iter().find(|e| e.effect.kind() == "flash" || e.effect.kind() == "impact_frame").expect("the fixture has a flash").frame;
        let mut o = clean(&d);
        // a dissolve that the effect's fade-back causes, 4 frames after the effect, and nowhere near a reference cut
        let mut extra = o.shots[2].clone();
        extra.start_frame = flash + 4;
        extra.transition_in = crate::dna::Transition::Dissolve;
        extra.dissolve_frames = Some(3);
        let near_cut = d.cut_frames().iter().any(|c| (*c as i64 - extra.start_frame as i64).abs() <= 2);
        assert!(!near_cut, "pick an effect that is not on a cut so the test is about the excuse");
        o.shots.insert(3, extra);
        let c = compare(&d, &o, 0, &th());
        assert_eq!(c.cuts.extra, 0, "{:?}", c.problems);
        assert!(c.warnings.iter().any(|w| w.contains("right after a flash")), "{:?}", c.warnings);
    }

    #[test]
    fn a_missed_cut_and_an_extra_cut_are_problems() {
        let d = dna();
        let mut o = clean(&d);
        // drop the shot that starts at frame 84 by merging it into the previous one
        o.shots[2].end_frame = o.shots[3].end_frame;
        o.shots.remove(3);
        for (i, s) in o.shots.iter_mut().enumerate() {
            s.index = i;
        }
        let c = compare(&d, &o, 0, &th());
        assert_eq!(c.cuts.missed, 1);
        assert!(c.problems.iter().any(|p| p.starts_with("cuts:")));
    }

    #[test]
    fn an_event_one_frame_late_still_matches_and_ten_frames_late_does_not() {
        let d = dna();
        let mut o = clean(&d);
        for e in o.events.iter_mut().filter(|e| e.effect.kind() == "flash") {
            e.frame += 1;
            e.t += 1.0 / 30.0;
        }
        assert_eq!(compare(&d, &o, 0, &th()).kinds["flash"].matched, d.events_of("flash").count());
        for e in o.events.iter_mut().filter(|e| e.effect.kind() == "flash") {
            e.frame += 10;
            e.t += 10.0 / 30.0;
        }
        let c = compare(&d, &o, 0, &th());
        assert_eq!(c.kinds["flash"].matched, 0);
        assert!(c.key_f1 < 0.9);
    }

    #[test]
    fn the_creators_handle_in_the_output_is_a_problem() {
        let d = dna();
        assert!(compare(&d, &clean(&d), 0, &th()).problems.is_empty());
        // the output still shows the same watermark
        let leaked = compare(&d, &d, 0, &th());
        assert!(leaked.problems.iter().any(|p| p.contains("creator's handle")), "{:?}", leaked.problems);
    }

    fn with_confidence(d: &EditDna, conf: &str) -> EditDna {
        let mut o = d.clone();
        o.grade.fit.confidence = conf.into();
        o
    }

    #[test]
    fn two_grades_are_not_compared_when_a_fit_has_low_confidence() {
        let d = dna();
        let mut out = clean(&d);
        out.grade.params.contrast += 0.6;
        let c = compare(&with_confidence(&d, "high"), &with_confidence(&out, "low"), 0, &th());
        assert_eq!(c.grade_delta, None);
        assert!(!c.problems.iter().any(|p| p.starts_with("grade")), "{:?}", c.problems);
        assert!(c.warnings.iter().any(|w| w.contains("grade was not compared") && w.contains("the output")), "{:?}", c.warnings);
    }

    #[test]
    fn two_confident_grades_that_differ_still_fail() {
        let d = dna();
        let mut out = clean(&d);
        out.grade.params.contrast += 0.6;
        let c = compare(&with_confidence(&d, "high"), &with_confidence(&out, "medium"), 0, &th());
        assert!(c.grade_delta.unwrap() > 0.12);
        assert!(c.problems.iter().any(|p| p.starts_with("grade")));
    }

    #[test]
    fn the_summary_lists_what_was_not_compared() {
        let d = dna();
        let c = compare(&with_confidence(&d, "low"), &clean(&d), 0, &th());
        let r = LoopResult { rounds: vec![Round { round: 0, gains: Gains::new(), video: std::path::PathBuf::new(), comparison: c }], best: 0, passed: true };
        assert!(r.summary().contains("Note: grade was not compared"), "{}", r.summary());
    }

    #[test]
    fn grade_distance_is_normalised_by_range() {
        let mut a = crate::dna::GradeParams::default();
        a.saturation = 1.0;
        let mut b = a.clone();
        b.saturation = 1.2;
        assert!((grade_delta(&a, &b) - 0.1).abs() < 1e-9);
        b.crush = 0.1;
        assert!((grade_delta(&a, &b) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn gains_scale_the_strength_of_one_kind_and_respect_the_ranges() {
        let d = dna();
        let b = crate::dna::compile::tests_support::fx_of(&d);
        let mut g = Gains::new();
        g.insert("flash".into(), 2.0);
        g.insert("zoom_punch".into(), 2.0);
        let out = apply_gains(&b, &g);
        for (a, c) in b.events.iter().zip(&out.events) {
            match (&a.kind, &c.kind) {
                (FxKind::Flash { alpha: x, .. }, FxKind::Flash { alpha: y, .. }) => assert!((*y - (*x * 2.0).min(1.0)).abs() < 1e-9),
                (FxKind::ZoomPunch { scale: x, .. }, FxKind::ZoomPunch { scale: y, .. }) => assert!((*y - (1.0 + (x - 1.0) * 2.0).min(2.0)).abs() < 1e-9),
                (x, y) => assert_eq!(x, y, "a kind without a gain is untouched"),
            }
        }
        assert_eq!(apply_gains(&b, &Gains::new()), b);
    }

    #[test]
    fn next_gains_follow_the_measured_ratio_within_limits() {
        let d = dna();
        let c = compare(&d, &scaled(&d, 0.6), 0, &th());
        let g = next_gains(&Gains::new(), &c);
        assert!((g["flash"] - 1.0 / 0.6).abs() < 1e-6);
        let c2 = compare(&d, &scaled(&d, 0.2), 0, &th());
        assert_eq!(next_gains(&Gains::new(), &c2)["flash"], GAIN_MAX);
        let c3 = compare(&d, &scaled(&d, 3.0), 0, &th());
        assert_eq!(next_gains(&Gains::new(), &c3)["flash"], GAIN_MIN);
    }

    /// A stand-in for the renderer and the deconstructor. The output reads at `ratio` of what the spec asked
    /// for, a fixed loss like a low-texture clip hiding some of an effect.
    struct Lossy {
        reference: EditDna,
        ratio: f64,
        renders: Mutex<Vec<FxSpec>>,
        original: Option<bool>,
    }

    impl Stage for Lossy {
        fn render<'a>(&'a self, fx: &'a FxSpec, round: usize) -> BoxFuture<'a, Result<PathBuf>> {
            Box::pin(async move {
                self.renders.lock().unwrap().push(fx.clone());
                Ok(PathBuf::from(format!("round{round}.mp4")))
            })
        }
        fn measure<'a>(&'a self, _video: &'a Path) -> BoxFuture<'a, Result<EditDna>> {
            Box::pin(async move {
                let fx = self.renders.lock().unwrap().last().cloned().unwrap();
                let mut o = clean(&self.reference);
                // read the spec back as the deconstructor would: the strengths it asked for, times the loss
                for e in &mut o.events {
                    let hit: Option<&FxEvent> = fx.events.iter().find(|x| x.name == e.effect.kind() && (x.t - e.t).abs() < 1e-3);
                    let Some(hit) = hit else { continue };
                    match (&mut e.effect, &hit.kind) {
                        (Effect::ZoomPunch { scale, .. }, FxKind::ZoomPunch { scale: s, .. }) => *scale = 1.0 + (s - 1.0) * self.ratio,
                        (Effect::Shake { amp, .. }, FxKind::Shake { amp: a, .. }) => *amp = a * self.ratio,
                        (Effect::Flash { alpha, .. }, FxKind::Flash { alpha: a, .. }) => *alpha = a * self.ratio,
                        (Effect::RgbSplit { frac, .. }, FxKind::RgbSplit { px, .. }) => *frac = px * self.ratio,
                        _ => {}
                    }
                }
                Ok(o)
            })
        }
        fn original<'a>(&'a self, _video: &'a Path) -> BoxFuture<'a, Result<Option<bool>>> {
            Box::pin(async move { Ok(self.original) })
        }
    }

    #[tokio::test]
    async fn the_loop_corrects_a_fixed_loss_in_one_extra_round() {
        let d = dna();
        let base = crate::dna::compile::tests_support::fx_of(&d);
        let stage = Lossy { reference: d.clone(), ratio: 0.7, renders: Mutex::new(vec![]), original: Some(true) };
        let r = run_loop(&d, &base, &stage, 4, &th()).await.unwrap();
        assert!(r.passed, "{}", r.summary());
        assert_eq!(r.rounds.len(), 2, "the first render is 30% weak, the second is corrected");
        assert!(!r.rounds[0].comparison.passed());
        assert!(r.rounds[1].comparison.passed());
        assert_eq!(r.best, 1);
        let g = &r.rounds[1].gains;
        assert!((g["flash"] - 1.0 / 0.7).abs() < 1e-6, "{g:?}");
    }

    #[tokio::test]
    async fn a_loss_beyond_the_gain_limit_stops_and_reports() {
        let d = dna();
        let base = crate::dna::compile::tests_support::fx_of(&d);
        let stage = Lossy { reference: d.clone(), ratio: 0.2, renders: Mutex::new(vec![]), original: Some(true) };
        let r = run_loop(&d, &base, &stage, 5, &th()).await.unwrap();
        assert!(!r.passed);
        assert!(r.rounds.len() <= 3, "it stops once the gains hit their limit: {}", r.rounds.len());
        assert!(r.summary().contains("does not fully match"));
    }

    #[tokio::test]
    async fn pixels_of_the_reference_fail_the_edit_whatever_the_numbers_say() {
        let d = dna();
        let base = crate::dna::compile::tests_support::fx_of(&d);
        let stage = Lossy { reference: d.clone(), ratio: 1.0, renders: Mutex::new(vec![]), original: Some(false) };
        let r = run_loop(&d, &base, &stage, 2, &th()).await.unwrap();
        assert!(!r.passed);
        assert!(r.best_round().comparison.problems.iter().any(|p| p.contains("match the reference")), "{:?}", r.best_round().comparison.problems);
    }

    #[tokio::test]
    async fn the_best_round_is_kept_not_the_last() {
        let d = dna();
        let base = crate::dna::compile::tests_support::fx_of(&d);
        let stage = Lossy { reference: d.clone(), ratio: 1.0, renders: Mutex::new(vec![]), original: None };
        let r = run_loop(&d, &base, &stage, 3, &th()).await.unwrap();
        assert!(r.passed);
        assert_eq!(r.rounds.len(), 1, "a passing first render ends the loop");
    }
}
