use crate::models::{AudioAnalysis, TimeInterval};
use anyhow::{Context, Result};
use rustfft::{FftPlanner, num_complex::Complex};
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use tokio::process::Command;

const ANALYSIS_SR: usize = 22_050;
const FFT_SIZE: usize = 1024;
const HOP_SIZE: usize = 512;

/// Extracts a 16kHz mono WAV file for speech transcription or downstream audio tools.
pub async fn extract_audio_wav(video_path: &Path, out_wav: &Path) -> Result<PathBuf> {
    if let Some(p) = out_wav.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    let output = Command::new("ffmpeg")
        .args([
            "-y",
            "-i",
            &video_path.to_string_lossy(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            &out_wav.to_string_lossy(),
        ])
        .output()
        .await
        .context("Failed to spawn ffmpeg for audio extraction")?;

    if !output.status.success() {
        anyhow::bail!(
            "ffmpeg audio extraction failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(out_wav.to_path_buf())
}

/// Pure-Rust high-speed audio DSP:
/// Pipes f32le PCM from ffmpeg, computes Hann-windowed STFT spectral flux via rustfft,
/// detects strong musical onsets, estimates BPM via autocorrelation, builds a phase-locked beat grid,
/// and detects speech vs silence intervals via adaptive RMS dB VAD.
pub async fn analyze_audio(video_path: &Path, fallback_duration: f64) -> Result<AudioAnalysis> {
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &video_path.to_string_lossy(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            &ANALYSIS_SR.to_string(),
            "-f",
            "f32le",
            "pipe:1",
        ])
        .output()
        .await
        .context("Failed to spawn ffmpeg for PCM analysis")?;

    if !output.status.success() || output.stdout.len() < FFT_SIZE * 4 {
        return Ok(AudioAnalysis {
            bpm: 120.0,
            beats_sec: generate_uniform_beats(120.0, 0.0, fallback_duration),
            strong_onsets_sec: Vec::new(),
            speech_segments: vec![TimeInterval {
                start_sec: 0.0,
                end_sec: fallback_duration,
            }],
            silence_segments: Vec::new(),
            duration_sec: fallback_duration,
        });
    }

    let raw = output.stdout;
    // Offload heavy FFT / DSP math to blocking threadpool
    let analysis = tokio::task::spawn_blocking(move || run_dsp_analysis(&raw, fallback_duration))
        .await?;
    Ok(analysis)
}

fn run_dsp_analysis(raw_bytes: &[u8], fallback_duration: f64) -> AudioAnalysis {
    let sample_count = raw_bytes.len() / 4;
    let mut samples = Vec::with_capacity(sample_count);
    for chunk in raw_bytes.chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }

    let duration_sec = if sample_count > 0 {
        sample_count as f64 / ANALYSIS_SR as f64
    } else {
        fallback_duration
    };

    if samples.len() < FFT_SIZE * 2 {
        return AudioAnalysis {
            bpm: 120.0,
            beats_sec: generate_uniform_beats(120.0, 0.0, duration_sec),
            strong_onsets_sec: Vec::new(),
            speech_segments: vec![TimeInterval {
                start_sec: 0.0,
                end_sec: duration_sec,
            }],
            silence_segments: Vec::new(),
            duration_sec,
        };
    }

    // 1. Hann window
    let window: Vec<f32> = (0..FFT_SIZE)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos()))
        .collect();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    let num_frames = (samples.len() - FFT_SIZE) / HOP_SIZE + 1;
    let half_bins = FFT_SIZE / 2 + 1;
    let mut prev_log_mag = vec![0.0f32; half_bins];
    let mut flux = Vec::with_capacity(num_frames);
    let mut rms_db = Vec::with_capacity(num_frames);
    let mut buf = vec![Complex { re: 0.0f32, im: 0.0f32 }; FFT_SIZE];

    for frame_idx in 0..num_frames {
        let start = frame_idx * HOP_SIZE;
        let mut energy = 0.0f32;
        for i in 0..FFT_SIZE {
            let s = samples[start + i];
            energy += s * s;
            buf[i] = Complex {
                re: s * window[i],
                im: 0.0,
            };
        }
        let rms = (energy / FFT_SIZE as f32).sqrt().max(1e-7);
        rms_db.push(20.0 * rms.log10());

        fft.process(&mut buf);

        let mut frame_flux = 0.0f32;
        for k in 1..half_bins {
            let mag = (buf[k].re * buf[k].re + buf[k].im * buf[k].im).sqrt();
            let log_mag = (1.0 + 10.0 * mag).ln();
            let diff = log_mag - prev_log_mag[k];
            if diff > 0.0 {
                frame_flux += diff;
            }
            prev_log_mag[k] = log_mag;
        }
        flux.push(frame_flux);
    }

    let hop_sec = HOP_SIZE as f64 / ANALYSIS_SR as f64;
    let fps_env = 1.0 / hop_sec; // ~43.066 Hz

    // 2. Normalize onset flux
    let mean_flux = flux.iter().sum::<f32>() / (flux.len().max(1) as f32);
    let std_flux = (flux
        .iter()
        .map(|v| (v - mean_flux).powi(2))
        .sum::<f32>()
        / (flux.len().max(1) as f32))
        .sqrt()
        .max(1e-6);
    let norm_flux: Vec<f32> = flux
        .iter()
        .map(|v| ((v - mean_flux) / std_flux).max(0.0))
        .collect();

    // 3. Peak-pick strong onsets (min separation 180ms)
    let min_sep_frames = (0.18 * fps_env).round() as usize;
    let mut strong_onsets_sec = Vec::new();
    let mut last_peak: isize = -(min_sep_frames as isize);
    for i in 2..norm_flux.len().saturating_sub(2) {
        let local_mean = (norm_flux[i - 2]
            + norm_flux[i - 1]
            + norm_flux[i]
            + norm_flux[i + 1]
            + norm_flux[i + 2])
            / 5.0;
        let is_max = norm_flux[i] > norm_flux[i - 1] && norm_flux[i] >= norm_flux[i + 1];
        if is_max
            && norm_flux[i] > 1.15
            && norm_flux[i] > local_mean + 0.35
            && (i as isize - last_peak) >= min_sep_frames as isize
        {
            strong_onsets_sec.push((i as f64 * hop_sec * 1000.0).round() / 1000.0);
            last_peak = i as isize;
        }
    }

    // 4. Autocorrelation BPM estimator (75..175 BPM)
    let min_lag = ((60.0 / 175.0) * fps_env).floor() as usize;
    let max_lag = (((60.0 / 75.0) * fps_env).ceil() as usize).min(norm_flux.len() / 2);

    let mut best_lag = ((60.0 / 120.0) * fps_env).round() as usize;
    let mut best_score = -1.0f64;

    if max_lag > min_lag + 2 {
        for lag in min_lag..=max_lag {
            let mut sum = 0.0f64;
            let count = norm_flux.len() - lag;
            for i in 0..count {
                sum += (norm_flux[i] as f64) * (norm_flux[i + lag] as f64);
            }
            // Slight Gaussian prior around 115 BPM so we avoid half/double-time errors
            let cand_bpm = 60.0 * fps_env / (lag as f64);
            let prior = (-0.5 * ((cand_bpm - 115.0) / 38.0).powi(2)).exp();
            let score = (sum / (count as f64)) * (0.75 + 0.25 * prior);
            if score > best_score {
                best_score = score;
                best_lag = lag;
            }
        }
    }

    let bpm = ((60.0 * fps_env / (best_lag.max(1) as f64)) * 10.0).round() / 10.0;
    let beat_period = 60.0 / bpm.clamp(60.0, 200.0);

    // 5. Phase-lock beat grid to maximum onset energy
    let phase_steps = 24;
    let mut best_phase = 0.0f64;
    let mut best_phase_score = -1.0f64;
    for p in 0..phase_steps {
        let phase = (p as f64 / phase_steps as f64) * beat_period;
        let mut t = phase;
        let mut score = 0.0f64;
        while t < duration_sec {
            let idx = ((t * fps_env).round() as usize).min(norm_flux.len().saturating_sub(1));
            score += norm_flux[idx] as f64;
            t += beat_period;
        }
        if score > best_phase_score {
            best_phase_score = score;
            best_phase = phase;
        }
    }

    let beats_sec = generate_uniform_beats(bpm, best_phase, duration_sec);

    // 6. Adaptive VAD for speech & silence segments (Smart Clean + fallback captions)
    let mut sorted_db = rms_db.clone();
    sorted_db.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p25 = sorted_db[(sorted_db.len() as f32 * 0.25) as usize];
    let p85 = sorted_db[((sorted_db.len() as f32 * 0.85) as usize).min(sorted_db.len() - 1)];
    let threshold_db = (p25 + (p85 - p25) * 0.35).clamp(-46.0, -18.0);

    let (speech_segments, silence_segments) =
        extract_vad_intervals(&rms_db, hop_sec, threshold_db, duration_sec);

    AudioAnalysis {
        bpm,
        beats_sec,
        strong_onsets_sec,
        speech_segments,
        silence_segments,
        duration_sec,
    }
}

fn generate_uniform_beats(bpm: f64, phase_sec: f64, duration_sec: f64) -> Vec<f64> {
    let period = 60.0 / bpm.clamp(60.0, 200.0);
    let mut beats = Vec::new();
    let mut t = phase_sec.max(0.0);
    while t < duration_sec {
        beats.push((t * 1000.0).round() / 1000.0);
        t += period;
    }
    beats
}

fn extract_vad_intervals(
    rms_db: &[f32],
    hop_sec: f64,
    threshold_db: f32,
    duration_sec: f64,
) -> (Vec<TimeInterval>, Vec<TimeInterval>) {
    let mut active = vec![false; rms_db.len()];
    for (i, &db) in rms_db.iter().enumerate() {
        active[i] = db >= threshold_db;
    }

    // Bridge short silence gaps < 0.28s inside speech
    let bridge_frames = (0.28 / hop_sec).round() as usize;
    let mut i = 0;
    while i < active.len() {
        if !active[i] {
            let start = i;
            while i < active.len() && !active[i] {
                i += 1;
            }
            if start > 0 && i < active.len() && (i - start) <= bridge_frames {
                for slot in &mut active[start..i] {
                    *slot = true;
                }
            }
        } else {
            i += 1;
        }
    }

    let mut speech = Vec::new();
    let mut silence = Vec::new();
    let mut idx = 0;
    while idx < active.len() {
        let state = active[idx];
        let start = idx;
        while idx < active.len() && active[idx] == state {
            idx += 1;
        }
        let t0 = ((start as f64 * hop_sec) * 1000.0).round() / 1000.0;
        let t1 = ((idx as f64 * hop_sec).min(duration_sec) * 1000.0).round() / 1000.0;
        if t1 - t0 >= 0.20 {
            let iv = TimeInterval {
                start_sec: t0,
                end_sec: t1,
            };
            if state {
                speech.push(iv);
            } else {
                silence.push(iv);
            }
        }
    }

    if speech.is_empty() && duration_sec > 0.0 {
        speech.push(TimeInterval {
            start_sec: 0.0,
            end_sec: duration_sec,
        });
    }

    (speech, silence)
}

/// 20 Hz loudness envelopes of the full mix and the sub-bass band (<180 Hz), each
/// normalized to [0,1]. Used to find the real drop of a song so an edit can be timed
/// around it (drops are where the bass comes back in).
pub async fn energy_envelopes(path: &Path) -> Result<(Vec<f32>, Vec<f32>)> {
    const SR: usize = 8_000;
    const HOP: usize = SR / 20;
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &path.to_string_lossy(),
            "-vn",
            "-filter_complex",
            "[0:a]aformat=channel_layouts=mono,asplit[a][b];[b]lowpass=f=180,lowpass=f=180[bl];[a][bl]amerge=inputs=2",
            "-ar",
            &SR.to_string(),
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .await
        .context("Failed to spawn ffmpeg for energy envelope")?;
    if !output.status.success() || output.stdout.len() < HOP * 4 * 4 {
        anyhow::bail!("no audio for energy envelope");
    }
    let raw = output.stdout;
    let frames = raw.len() / 4;
    let mut full = Vec::with_capacity(frames / HOP + 1);
    let mut bass = Vec::with_capacity(frames / HOP + 1);
    let (mut sf, mut sb, mut n) = (0.0f64, 0.0f64, 0usize);
    for ch in raw.chunks_exact(4) {
        let l = i16::from_le_bytes([ch[0], ch[1]]) as f64 / 32768.0;
        let r = i16::from_le_bytes([ch[2], ch[3]]) as f64 / 32768.0;
        sf += l * l;
        sb += r * r;
        n += 1;
        if n == HOP {
            full.push((sf / n as f64).sqrt() as f32);
            bass.push((sb / n as f64).sqrt() as f32);
            sf = 0.0;
            sb = 0.0;
            n = 0;
        }
    }
    let norm = |v: &mut Vec<f32>| {
        let mut sorted = v.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let p98 = sorted.get(sorted.len() * 98 / 100).copied().unwrap_or(1.0).max(1e-6);
        for x in v.iter_mut() {
            *x = (*x / p98).min(1.0);
        }
    };
    norm(&mut full);
    norm(&mut bass);
    Ok((full, bass))
}

/// Finds the most likely drop (in seconds) of a track from its 20 Hz envelopes:
/// the beat where loudness after (3s) most exceeds loudness before (3s), weighted by
/// how loud the post-drop section is and how much sub-bass returns.
pub fn detect_drop_sec(full: &[f32], bass: &[f32], beats: &[f64], min_sec: f64) -> Option<f64> {
    if full.len() < 20 * 8 {
        return None;
    }
    let dur = full.len() as f64 / 20.0;
    let mean = |v: &[f32], a: f64, b: f64| -> f64 {
        let i0 = ((a * 20.0).max(0.0) as usize).min(v.len());
        let i1 = ((b * 20.0).max(0.0) as usize).min(v.len());
        if i1 <= i0 {
            return 0.0;
        }
        v[i0..i1].iter().map(|x| *x as f64).sum::<f64>() / (i1 - i0) as f64
    };
    let cands: Vec<f64> = if beats.len() >= 8 {
        beats.to_vec()
    } else {
        (0..(dur * 4.0) as usize).map(|i| i as f64 * 0.25).collect()
    };
    let mut best: Option<(f64, f64)> = None;
    for &t in &cands {
        if t < min_sec || t > dur - 4.0 {
            continue;
        }
        let pre = 0.5 * mean(full, t - 3.0, t - 0.1) + 0.5 * mean(bass, t - 3.0, t - 0.1);
        let post = 0.5 * mean(full, t + 0.05, t + 3.0) + 0.5 * mean(bass, t + 0.05, t + 3.0);
        let bass_jump = mean(bass, t + 0.05, t + 1.5) - mean(bass, t - 1.5, t - 0.05);
        let score = (post / (pre + 0.08)) * post + bass_jump.max(0.0) * 1.5;
        if best.map(|(_, s)| score > s).unwrap_or(true) {
            best = Some((t, score));
        }
    }
    best.map(|(t, _)| t)
}
