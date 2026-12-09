//! Casting windows from the clip miner's candidates.
//!
//! `clip_miner` cuts the user's footage into stretches that hold together (no cut inside, some motion, a
//! readable picture) and scores them. The casting needs each stretch as a `ClipWindow` with a shot size, a
//! camera motion and a quality. The sizes come from the face and person measurements of the hero gate when
//! it ran, and are `Unknown` when it did not, which the casting scores as neutral instead of guessing.

use super::{ClipWindow, Motion, ShotSize};
use crate::pipeline::clip_miner::{ClipSheet, HeroCandidate};

/// The id the compiler uses for the source file of a probe at `index`.
pub fn source_id(index: usize) -> String {
    format!("src-{index}")
}

fn size_of(c: &HeroCandidate) -> ShotSize {
    // face height as a share of the frame height, from the face detector
    if c.face_h > 0.0 {
        return match c.face_h {
            h if h >= 0.40 => ShotSize::Ecu,
            h if h >= 0.22 => ShotSize::Cu,
            h if h >= 0.11 => ShotSize::Mcu,
            h if h >= 0.05 => ShotSize::Ms,
            _ => ShotSize::Ws,
        };
    }
    if c.person_area > 0.0 {
        return match c.person_area {
            a if a >= 0.35 => ShotSize::Ms,
            a if a >= 0.05 => ShotSize::Ws,
            _ => ShotSize::Ws,
        };
    }
    ShotSize::Unknown
}

fn subject_of(c: &HeroCandidate) -> &'static str {
    if c.face_h > 0.0 {
        "face"
    } else if c.person_area > 0.02 {
        "person"
    } else {
        "unknown"
    }
}

/// One window per candidate. Candidates the hero gate flagged as generated-video artifacts are left out.
pub fn windows_from_sheet(sheet: &ClipSheet) -> Vec<ClipWindow> {
    sheet
        .candidates
        .iter()
        .filter(|c| c.slop_prob < 0.5 && c.end_sec - c.start_sec >= 0.3)
        .map(|c| ClipWindow {
            id: format!("{}@{:.2}", c.filename, c.start_sec),
            source_id: source_id(c.asset_index),
            origin: "user_library".into(),
            start_sec: c.start_sec,
            end_sec: c.end_sec,
            size: size_of(c),
            motion: Some(Motion { dx: 0.0, dy: 0.0, zoom: 0.0, energy: c.motion_score.clamp(0.0, 1.0) }),
            subject: subject_of(c).into(),
            action: if c.motion_score > 0.5 { "run".into() } else if c.motion_score < 0.12 { "static".into() } else { "unknown".into() },
            emotion: "unknown".into(),
            // sharpness and exposure stand in for the quality: contrast and not a flat or burnt picture
            quality: Some(((c.contrast_score * 0.6 + (1.0 - (c.avg_luma / 255.0 - 0.5).abs() * 2.0).clamp(0.0, 1.0) * 0.4) * (1.0 - c.slop_prob as f64)).clamp(0.0, 1.0)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(asset: usize, start: f64, end: f64) -> HeroCandidate {
        HeroCandidate { asset_index: asset, filename: format!("clip{asset}.mp4"), start_sec: start, end_sec: end, duration_sec: end - start, motion_score: 0.4, contrast_score: 0.6, avg_luma: 128.0, ..Default::default() }
    }

    fn sheet(c: Vec<HeroCandidate>) -> ClipSheet {
        ClipSheet { total_source_sec: 60.0, source_count: 2, candidates: c }
    }

    #[test]
    fn a_window_keeps_its_source_and_span() {
        let w = windows_from_sheet(&sheet(vec![cand(1, 2.0, 5.5)]));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].source_id, "src-1");
        assert_eq!((w[0].start_sec, w[0].end_sec), (2.0, 5.5));
        assert_eq!(w[0].id, "clip1.mp4@2.00");
        assert!((w[0].motion.unwrap().energy - 0.4).abs() < 1e-9);
    }

    #[test]
    fn shot_size_follows_the_face_then_the_person_and_is_unknown_without_either() {
        let mut face = cand(0, 0.0, 3.0);
        face.face_h = 0.3;
        let mut tiny = cand(0, 3.0, 6.0);
        tiny.face_h = 0.02;
        let mut person = cand(0, 6.0, 9.0);
        person.person_area = 0.5;
        let none = cand(0, 9.0, 12.0);
        let w = windows_from_sheet(&sheet(vec![face, tiny, person, none]));
        assert_eq!(w[0].size, ShotSize::Cu);
        assert_eq!(w[0].subject, "face");
        assert_eq!(w[1].size, ShotSize::Ws);
        assert_eq!(w[2].size, ShotSize::Ms);
        assert_eq!(w[2].subject, "person");
        assert_eq!(w[3].size, ShotSize::Unknown);
    }

    #[test]
    fn generated_video_artifacts_and_slivers_are_left_out() {
        let mut slop = cand(0, 0.0, 3.0);
        slop.slop_prob = 0.8;
        let sliver = cand(0, 3.0, 3.2);
        let ok = cand(0, 4.0, 7.0);
        let w = windows_from_sheet(&sheet(vec![slop, sliver, ok]));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].start_sec, 4.0);
    }

    #[test]
    fn quality_is_between_zero_and_one_and_lower_for_a_burnt_or_flat_picture() {
        let good = cand(0, 0.0, 3.0);
        let mut burnt = cand(0, 3.0, 6.0);
        burnt.avg_luma = 250.0;
        burnt.contrast_score = 0.1;
        let w = windows_from_sheet(&sheet(vec![good, burnt]));
        let (a, b) = (w[0].quality.unwrap(), w[1].quality.unwrap());
        assert!((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b));
        assert!(a > b + 0.3, "{a} vs {b}");
    }
}
