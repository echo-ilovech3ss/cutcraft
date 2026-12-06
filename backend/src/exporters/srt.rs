use crate::models::CaptionCue;
use std::fmt::Write as _;

/// Exports captions as standard SubRip (.srt) for instant import into Premiere Pro's Text/Captions panel.
pub fn export_srt(captions: &[CaptionCue]) -> String {
    let mut out = String::new();
    for (i, cue) in captions.iter().enumerate() {
        let _ = writeln!(out, "{}", i + 1);
        let _ = writeln!(
            out,
            "{} --> {}",
            format_srt_time(cue.start_sec),
            format_srt_time(cue.end_sec.max(cue.start_sec + 0.1))
        );
        let _ = writeln!(out, "{}\n", cue.text.trim());
    }
    out
}

fn format_srt_time(sec: f64) -> String {
    let total_ms = (sec.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let m = (total_s / 60) % 60;
    let h = total_s / 3600;
    format!("{:02}:{:02}:{:02},{:03}", h, m, s, ms)
}
