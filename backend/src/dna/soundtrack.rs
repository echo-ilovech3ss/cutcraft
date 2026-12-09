//! Mixes the soundtrack of a compiled edit from an `AudioPlan`.
//!
//! The plan says which section of which track plays, at what rate and level, and where each sound effect
//! lands. This module turns that into one ffmpeg filter graph and writes a single WAV. The renderer then
//! muxes the WAV as the timeline's music clip, so the pitch, tempo and effect placement of the plan come
//! through unchanged. The graph is plain text, so the unit tests read it without running ffmpeg.

use crate::pipeline::audio_id::{AudioPlan, MusicSource};
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

const MIX_TIMEOUT: Duration = Duration::from_secs(300);
pub const SAMPLE_RATE: u32 = 48_000;

#[derive(Debug, Clone, PartialEq)]
pub struct SoundtrackFile {
    pub path: String,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    /// Input files in the order ffmpeg gets them.
    pub inputs: Vec<String>,
    pub filter_complex: String,
    /// Effects left out because they start after the edit ends.
    pub skipped_effects: usize,
}

const FORMAT: &str = "aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo";

/// The graph for an edit of `duration_sec`, or `None` when the plan has no sound to play.
pub fn graph(plan: &AudioPlan, duration_sec: f64) -> Option<Graph> {
    let mut inputs: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let d = duration_sec.max(0.1);

    if plan.music.source != MusicSource::None {
        if let Some(p) = plan.music.path.as_deref().filter(|p| !p.is_empty()) {
            inputs.push(p.to_string());
            let mut chain: Vec<String> = Vec::new();
            if plan.music.source == MusicSource::ReferenceAudio {
                chain.push("asetpts=PTS-STARTPTS".into());
            }
            chain.extend(plan.music.ffmpeg_filters(SAMPLE_RATE, d));
            chain.push(FORMAT.into());
            chain.push(format!("apad=whole_dur={d:.4}"));
            chain.push(format!("atrim=end={d:.4}"));
            chain.push("asetpts=PTS-STARTPTS".into());
            parts.push(format!("[0:a]{}[mus]", chain.join(",")));
            labels.push("[mus]".into());
        }
    }

    let mut skipped = 0usize;
    for fx in &plan.effects {
        if fx.t_sec >= d - 0.02 {
            skipped += 1;
            continue;
        }
        // an effect that starts before the edit does is cut at the front instead of delayed
        let (t, src_in) = if fx.t_sec < 0.0 { (0.0, fx.source_in_sec - fx.t_sec) } else { (fx.t_sec, fx.source_in_sec) };
        let k = inputs.len();
        inputs.push(fx.file.clone());
        let mut chain = vec![format!("atrim=start={:.4}", src_in.max(0.0)), "asetpts=PTS-STARTPTS".into(), FORMAT.into()];
        if fx.gain_db.abs() > 0.05 {
            chain.push(format!("volume={:.2}dB", fx.gain_db));
        }
        let ms = (t * 1000.0).round() as i64;
        if ms > 0 {
            chain.push(format!("adelay={ms}|{ms}"));
        }
        let label = format!("[e{}]", labels.len());
        parts.push(format!("[{k}:a]{}{label}", chain.join(",")));
        labels.push(label);
    }

    if labels.is_empty() {
        return None;
    }
    let tail = if labels.len() == 1 {
        format!("{}atrim=end={d:.4},asetpts=PTS-STARTPTS[aout]", labels[0])
    } else {
        format!(
            "{}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95:attack=2:release=40:level=disabled,atrim=end={d:.4},asetpts=PTS-STARTPTS[aout]",
            labels.concat(),
            labels.len()
        )
    };
    parts.push(tail);
    Some(Graph { inputs, filter_complex: parts.join(";"), skipped_effects: skipped })
}

/// Writes the soundtrack to `out` (a `.wav`). Returns `None` when the plan has nothing to play.
pub async fn build(plan: &AudioPlan, duration_sec: f64, out: &Path) -> Result<Option<SoundtrackFile>> {
    let Some(g) = graph(plan, duration_sec) else { return Ok(None) };
    for p in &g.inputs {
        if !Path::new(p).is_file() {
            bail!("soundtrack input {p} does not exist");
        }
    }
    if let Some(parent) = out.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    for p in &g.inputs {
        cmd.arg("-i").arg(p);
    }
    cmd.arg("-filter_complex").arg(&g.filter_complex);
    cmd.args(["-map", "[aout]", "-ac", "2", "-ar", &SAMPLE_RATE.to_string(), "-c:a", "pcm_s16le"]).arg(out);
    let run = tokio::time::timeout(MIX_TIMEOUT, cmd.output()).await.context("the soundtrack mix timed out")?.context("cannot run ffmpeg")?;
    if !run.status.success() {
        let err = String::from_utf8_lossy(&run.stderr);
        bail!("the soundtrack mix failed: {}", err.lines().rev().take(3).collect::<Vec<_>>().join(" | "));
    }
    Ok(Some(SoundtrackFile { path: out.to_string_lossy().to_string(), duration_sec }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::audio_id::{EffectOrigin, EffectPlan, MusicPlan};

    fn music(source: MusicSource, path: Option<&str>, start: f64, rate: f64, semis: f64, gain: Option<f64>) -> MusicPlan {
        MusicPlan { source, path: path.map(String::from), title: None, start_sec: start, rate, pitch_semitones: semis, gain_db: gain, includes_effects: false, confidence: 0.9, reason: String::new() }
    }

    fn effect(t: f64, file: &str, src_in: f64, gain: f64) -> EffectPlan {
        EffectPlan { t_sec: t, file: file.into(), source_in_sec: src_in, kind: "whoosh".into(), origin: EffectOrigin::Library, gain_db: gain, score: 0.9 }
    }

    fn plan(m: MusicPlan, e: Vec<EffectPlan>) -> AudioPlan {
        AudioPlan { music: m, effects: e, notes: vec![] }
    }

    #[test]
    fn a_plan_with_no_sound_makes_no_graph() {
        assert!(graph(&plan(music(MusicSource::None, None, 0.0, 1.0, 0.0, None), vec![]), 10.0).is_none());
    }

    #[test]
    fn the_track_section_rate_and_level_come_from_the_plan() {
        let g = graph(&plan(music(MusicSource::ReferenceTrack, Some("t.m4a"), 42.5, 1.1, 1.65, Some(-3.0)), vec![]), 10.0).unwrap();
        assert_eq!(g.inputs, vec!["t.m4a"]);
        let f = &g.filter_complex;
        assert!(f.contains("atrim=start=42.5000:duration=11.0000"), "{f}");
        assert!(f.contains("asetrate=52800.0,aresample=48000"), "pitch moves with the tempo: {f}");
        assert!(f.contains("volume=-3.00dB"), "{f}");
        assert!(f.ends_with("atrim=end=10.0000,asetpts=PTS-STARTPTS[aout]"), "{f}");
        assert!(!f.contains("amix"), "one stream needs no mix: {f}");
    }

    #[test]
    fn a_tempo_change_without_a_pitch_change_stretches() {
        let g = graph(&plan(music(MusicSource::UserTrack, Some("u.mp3"), 0.0, 0.9, 0.0, None), vec![]), 8.0).unwrap();
        assert!(g.filter_complex.contains("atempo=0.90000"), "{}", g.filter_complex);
        assert!(!g.filter_complex.contains("asetrate"));
    }

    #[test]
    fn the_reels_own_audio_is_not_trimmed_to_a_track_section() {
        let g = graph(&plan(music(MusicSource::ReferenceAudio, Some("reel.m4a"), 0.0, 1.0, 0.0, None), vec![]), 6.0).unwrap();
        assert!(!g.filter_complex.contains("atrim=start"), "{}", g.filter_complex);
    }

    #[test]
    fn effects_land_at_their_reference_times() {
        let g = graph(
            &plan(music(MusicSource::ReferenceTrack, Some("t.m4a"), 0.0, 1.0, 0.0, None), vec![effect(1.25, "whoosh.wav", 0.0, -6.0), effect(4.0, "boom.wav", 0.1, 0.0)]),
            10.0,
        )
        .unwrap();
        assert_eq!(g.inputs, vec!["t.m4a", "whoosh.wav", "boom.wav"]);
        let f = &g.filter_complex;
        assert!(f.contains("[1:a]atrim=start=0.0000,asetpts=PTS-STARTPTS"), "{f}");
        assert!(f.contains("volume=-6.00dB,adelay=1250|1250[e1]"), "{f}");
        assert!(f.contains("[2:a]atrim=start=0.1000") && f.contains("adelay=4000|4000[e2]"), "{f}");
        assert!(f.contains("[mus][e1][e2]amix=inputs=3:duration=longest:dropout_transition=0:normalize=0"), "{f}");
    }

    #[test]
    fn an_effect_that_starts_before_the_edit_is_cut_not_delayed() {
        let g = graph(&plan(music(MusicSource::None, None, 0.0, 1.0, 0.0, None), vec![effect(-0.4, "riser.wav", 0.0, 0.0)]), 5.0).unwrap();
        assert!(g.filter_complex.contains("atrim=start=0.4000"), "{}", g.filter_complex);
        assert!(!g.filter_complex.contains("adelay"), "{}", g.filter_complex);
    }

    #[test]
    fn an_effect_after_the_end_is_skipped_and_counted() {
        let g = graph(&plan(music(MusicSource::UserTrack, Some("u.mp3"), 0.0, 1.0, 0.0, None), vec![effect(12.0, "late.wav", 0.0, 0.0)]), 10.0).unwrap();
        assert_eq!(g.inputs, vec!["u.mp3"]);
        assert_eq!(g.skipped_effects, 1);
    }

    fn have_ffmpeg() -> bool {
        std::process::Command::new("ffmpeg").arg("-version").output().map(|o| o.status.success()).unwrap_or(false)
    }

    fn tone(dir: &Path, name: &str, hz: u32, secs: f64, volume: f64) -> String {
        let p = dir.join(name);
        let ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", &format!("sine=frequency={hz}:duration={secs}:sample_rate=48000"), "-af", &format!("volume={volume}"), "-ac", "2"])
            .arg(&p)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        p.to_string_lossy().to_string()
    }

    /// Mean absolute sample in `[a, b)` seconds of a 48 kHz stereo 16-bit WAV.
    fn level(wav: &[u8], a: f64, b: f64) -> f64 {
        let body = &wav[44..];
        let (i, j) = ((a * 48_000.0) as usize * 4, (b * 48_000.0) as usize * 4);
        let s: Vec<i16> = body[i..j.min(body.len())].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        s.iter().map(|v| (*v as f64).abs()).sum::<f64>() / s.len().max(1) as f64
    }

    #[tokio::test]
    async fn the_mix_has_the_music_and_the_effect_at_the_planned_time() {
        if !have_ffmpeg() {
            return;
        }
        let d = std::env::temp_dir().join(format!("cutcraft-soundtrack-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let bed = tone(&d, "bed.wav", 220, 6.0, 0.1);
        let hit = tone(&d, "hit.wav", 1000, 0.3, 0.6);
        let p = plan(music(MusicSource::UserTrack, Some(&bed), 0.0, 1.0, 0.0, None), vec![effect(2.0, &hit, 0.0, 0.0)]);
        let out = d.join("soundtrack.wav");
        let f = build(&p, 4.0, &out).await.unwrap().unwrap();
        assert_eq!(f.duration_sec, 4.0);
        let wav = std::fs::read(&out).unwrap();
        // 4 s of 48 kHz stereo 16-bit plus a 44 byte header, give or take a header chunk
        let secs = (wav.len() as f64 - 44.0) / (48_000.0 * 4.0);
        assert!((secs - 4.0).abs() < 0.05, "{secs}");
        let before = level(&wav, 1.5, 1.9);
        let during = level(&wav, 2.05, 2.25);
        let after = level(&wav, 2.6, 3.0);
        assert!(before > 100.0, "the bed plays: {before}");
        assert!(during > before * 3.0, "the effect is louder than the bed: {during} vs {before}");
        assert!((after - before).abs() < before * 0.25, "the bed continues after it: {after} vs {before}");
    }

    #[tokio::test]
    async fn a_missing_input_is_an_error_not_silence() {
        let p = plan(music(MusicSource::UserTrack, Some("/no/such/track.mp3"), 0.0, 1.0, 0.0, None), vec![]);
        let err = build(&p, 4.0, &std::env::temp_dir().join("x.wav")).await.unwrap_err();
        assert!(err.to_string().contains("does not exist"), "{err}");
    }
}
