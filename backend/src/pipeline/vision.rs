use crate::models::{ShotSegment, VideoProbe};
use anyhow::{Context, Result};
use std::path::Path;
use tokio::process::Command;

const ANALYSIS_W: usize = 96;
const ANALYSIS_H: usize = 160;
const ANALYSIS_FPS: f64 = 12.0;

/// Pure-Rust scene/cut boundary detector + framing & motion classifier.
/// Streams downscaled RGB24 frames directly from ffmpeg stdout into zero-overhead Rust loops.
pub async fn analyze_video_shots(
    video_path: &Path,
    probe: &VideoProbe,
    keyframes_dir: Option<&Path>,
) -> Result<Vec<ShotSegment>> {
    let w = if probe.width >= probe.height {
        160usize
    } else {
        ANALYSIS_W
    };
    let h = if probe.width >= probe.height {
        96usize
    } else {
        ANALYSIS_H
    };
    let scale_arg = format!("fps={},scale={}:{}", ANALYSIS_FPS, w, h);

    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &video_path.to_string_lossy(),
            "-vf",
            &scale_arg,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ])
        .output()
        .await
        .context("Failed to spawn ffmpeg for video frame analysis")?;

    if !output.status.success() || output.stdout.is_empty() {
        return Ok(vec![ShotSegment {
            index: 0,
            start_sec: 0.0,
            end_sec: probe.duration_sec,
            duration_sec: probe.duration_sec,
            motion_type: "static".to_string(),
            avg_motion: 0.0,
            framing: detect_default_framing(probe),
            keyframe_path: None,
            description: None,
        }]);
    }

    let raw = output.stdout;
    let duration = probe.duration_sec;
    let default_framing = detect_default_framing(probe);

    let mut shots = tokio::task::spawn_blocking(move || {
        detect_shots_from_rgb(&raw, w, h, ANALYSIS_FPS, duration, &default_framing)
    })
    .await?;

    // Extract keyframes for up to 16 shots (fast seek) so UI & optional VLM can inspect them
    if let Some(dir) = keyframes_dir {
        tokio::fs::create_dir_all(dir).await?;
        for shot in shots.iter_mut().take(16) {
            let mid = (shot.start_sec + shot.end_sec) * 0.5;
            let kf_path = dir.join(format!("shot_{:03}.jpg", shot.index));
            let res = Command::new("ffmpeg")
                .args([
                    "-y",
                    "-v",
                    "error",
                    "-ss",
                    &format!("{:.3}", mid),
                    "-i",
                    &video_path.to_string_lossy(),
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=360:-2",
                    "-q:v",
                    "5",
                    &kf_path.to_string_lossy(),
                ])
                .output()
                .await;
            if let Ok(o) = res {
                if o.status.success() && kf_path.exists() {
                    shot.keyframe_path = Some(kf_path.to_string_lossy().to_string());
                }
            }
        }

        // Also build a 4x4 multi-frame motion/transition burst sheet (`motion_sheet.jpg`)
        // across key cut boundaries so vision models can see intra-frame animations & transitions.
        let cut_anchors: Vec<f64> = shots
            .iter()
            .skip(1)
            .take(4)
            .map(|s| s.start_sec)
            .collect();
        let motion_sheet_path = dir.join("motion_sheet.jpg");
        let _ = crate::pipeline::subtitles::generate_video_burst_sheet(
            video_path,
            probe.duration_sec,
            &cut_anchors,
            &motion_sheet_path,
        )
        .await;
    }

    Ok(shots)
}

fn detect_default_framing(probe: &VideoProbe) -> String {
    if probe.height > probe.width {
        "full_9x16".to_string()
    } else {
        "full_16x9".to_string()
    }
}

fn detect_shots_from_rgb(
    raw: &[u8],
    w: usize,
    h: usize,
    fps: f64,
    duration_sec: f64,
    default_framing: &str,
) -> Vec<ShotSegment> {
    let frame_bytes = w * h * 3;
    let num_frames = raw.len() / frame_bytes;
    if num_frames < 2 {
        return vec![ShotSegment {
            index: 0,
            start_sec: 0.0,
            end_sec: duration_sec,
            duration_sec,
            motion_type: "static".to_string(),
            avg_motion: 0.0,
            framing: default_framing.to_string(),
            keyframe_path: None,
            description: None,
        }];
    }

    let mut scores = vec![0.0f64; num_frames];
    let mut mad_series = vec![0.0f64; num_frames];
    let mut edge_vs_center = vec![0.0f64; num_frames];
    let mut prev_hist = compute_rgb_hist(&raw[0..frame_bytes]);

    for f in 1..num_frames {
        let cur = &raw[f * frame_bytes..(f + 1) * frame_bytes];
        let prev = &raw[(f - 1) * frame_bytes..f * frame_bytes];
        let hist = compute_rgb_hist(cur);

        // L1 histogram distance (0..2)
        let mut hist_diff = 0.0f64;
        for i in 0..hist.len() {
            hist_diff += (hist[i] - prev_hist[i]).abs();
        }

        // Mean absolute pixel diff + border vs center motion ratio (zoom detector)
        let mut mad_sum = 0.0f64;
        let mut edge_diff = 0.0f64;
        let mut center_diff = 0.0f64;
        let mut edge_cnt = 0usize;
        let mut center_cnt = 0usize;

        for y in 0..h {
            let is_y_center = y >= h / 4 && y < (3 * h) / 4;
            for x in 0..w {
                let idx = (y * w + x) * 3;
                let dr = (cur[idx] as i32 - prev[idx] as i32).abs();
                let dg = (cur[idx + 1] as i32 - prev[idx + 1] as i32).abs();
                let db = (cur[idx + 2] as i32 - prev[idx + 2] as i32).abs();
                let d = (dr + dg + db) as f64 / (3.0 * 255.0);
                mad_sum += d;
                let is_center = is_y_center && x >= w / 4 && x < (3 * w) / 4;
                if is_center {
                    center_diff += d;
                    center_cnt += 1;
                } else {
                    edge_diff += d;
                    edge_cnt += 1;
                }
            }
        }

        let mad = mad_sum / ((w * h) as f64);
        mad_series[f] = mad;
        let ec_ratio = (edge_diff / edge_cnt.max(1) as f64)
            / ((center_diff / center_cnt.max(1) as f64) + 0.005);
        edge_vs_center[f] = ec_ratio;

        // Weighted cut score combining color distribution shift and pixel jump
        scores[f] = hist_diff * 0.62 + mad * 2.2;
        prev_hist = hist;
    }

    // Adaptive local thresholding to pick true shot boundaries
    let min_shot_frames = (0.35 * fps).round() as usize;
    let mut cut_frames = vec![0usize];
    let window = 10usize;

    for f in 2..num_frames.saturating_sub(2) {
        let lo = f.saturating_sub(window);
        let hi = (f + window).min(num_frames);
        let local_avg = scores[lo..hi].iter().sum::<f64>() / ((hi - lo).max(1) as f64);
        let is_peak = scores[f] > scores[f - 1] && scores[f] >= scores[f + 1];
        let last_cut = *cut_frames.last().unwrap_or(&0);

        if is_peak
            && scores[f] > 0.34
            && scores[f] > local_avg * 2.05
            && (f - last_cut) >= min_shot_frames
        {
            cut_frames.push(f);
        }
    }

    let mut shots = Vec::new();
    for (idx, &start_f) in cut_frames.iter().enumerate() {
        let end_f = cut_frames.get(idx + 1).copied().unwrap_or(num_frames);
        let start_sec = ((start_f as f64 / fps) * 1000.0).round() / 1000.0;
        let end_sec = if idx + 1 == cut_frames.len() {
            duration_sec
        } else {
            ((end_f as f64 / fps).min(duration_sec) * 1000.0).round() / 1000.0
        };
        let dur = (end_sec - start_sec).max(0.05);

        let mid_f = ((start_f + end_f) / 2).min(num_frames - 1);
        let mid_frame = &raw[mid_f * frame_bytes..(mid_f + 1) * frame_bytes];
        let framing = detect_frame_letterbox(mid_frame, w, h, default_framing);

        let slice_start = (start_f + 1).min(num_frames - 1);
        let slice_end = end_f.max(slice_start + 1).min(num_frames);
        let avg_motion = mad_series[slice_start..slice_end].iter().sum::<f64>()
            / ((slice_end - slice_start).max(1) as f64);
        let avg_ec = edge_vs_center[slice_start..slice_end].iter().sum::<f64>()
            / ((slice_end - slice_start).max(1) as f64);

        let motion_type = if avg_motion > 0.11 {
            "high_energy"
        } else if avg_motion > 0.035 && avg_ec > 1.35 {
            "zoom_in"
        } else if avg_motion > 0.045 {
            "pan"
        } else {
            "static"
        }
        .to_string();

        shots.push(ShotSegment {
            index: idx,
            start_sec,
            end_sec,
            duration_sec: (dur * 1000.0).round() / 1000.0,
            motion_type,
            avg_motion: (avg_motion * 1000.0).round() / 1000.0,
            framing,
            keyframe_path: None,
            description: None,
        });
    }

    shots
}

/// 48-bin normalized RGB histogram (16 bins per channel).
fn compute_rgb_hist(frame: &[u8]) -> [f64; 48] {
    let mut hist = [0.0f64; 48];
    let pixels = (frame.len() / 3).max(1) as f64;
    for px in frame.chunks_exact(3) {
        hist[(px[0] >> 4) as usize] += 1.0;
        hist[16 + (px[1] >> 4) as usize] += 1.0;
        hist[32 + (px[2] >> 4) as usize] += 1.0;
    }
    for v in &mut hist {
        *v /= pixels * 3.0;
    }
    hist
}

/// Detects horizontal letterbox framing inside vertical 9:16 reels (e.g. dark top/bottom bars).
fn detect_frame_letterbox(frame: &[u8], w: usize, h: usize, default_framing: &str) -> String {
    if h <= w {
        return default_framing.to_string();
    }
    let band = h / 5;
    let avg_luma = |y_start: usize, y_end: usize| -> f64 {
        let mut sum = 0.0f64;
        let mut cnt = 0usize;
        for y in y_start..y_end {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let l = 0.299 * frame[i] as f64
                    + 0.587 * frame[i + 1] as f64
                    + 0.114 * frame[i + 2] as f64;
                sum += l;
                cnt += 1;
            }
        }
        sum / cnt.max(1) as f64
    };

    let top = avg_luma(0, band);
    let bottom = avg_luma(h - band, h);
    let mid = avg_luma(h / 3, (2 * h) / 3);

    if top < 18.0 && bottom < 18.0 && mid > 32.0 {
        "letterbox_16x9".to_string()
    } else {
        default_framing.to_string()
    }
}
