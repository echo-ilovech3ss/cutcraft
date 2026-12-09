use crate::models::VideoProbe;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// Downloads a video URL (Instagram Reel, YouTube Short, TikTok, etc.) via yt-dlp into `out_dir`.
pub async fn download_url(url: &str, out_dir: &Path) -> Result<PathBuf> {
    tokio::fs::create_dir_all(out_dir).await?;
    let template = out_dir.join("source.%(ext)s");
    let template_str = template.to_string_lossy().to_string();

    let output = Command::new("yt-dlp")
        .args([
            "--no-playlist",
            "--merge-output-format",
            "mp4",
            "-o",
            &template_str,
            url,
        ])
        .output()
        .await
        .context("Failed to spawn yt-dlp — ensure yt-dlp is installed and on PATH")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("yt-dlp failed: {}", stderr.trim());
    }

    let mp4 = out_dir.join("source.mp4");
    if mp4.exists() {
        return Ok(mp4);
    }

    // Fallback: pick first video file produced in out_dir
    let mut entries = tokio::fs::read_dir(out_dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let p = entry.path();
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            let ext_l = ext.to_lowercase();
            if matches!(ext_l.as_str(), "mp4" | "mov" | "mkv" | "webm") {
                return Ok(p);
            }
        }
    }

    bail!("yt-dlp finished but no video file was found in {:?}", out_dir)
}

/// Who posted a video. Used to keep the creator's handle and watermark out of the output.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SourceMeta {
    pub title: Option<String>,
    pub uploader: Option<String>,
    pub uploader_id: Option<String>,
    pub channel: Option<String>,
    /// The music the platform lists for the video. Not part of `branding`: a song title is not the creator.
    pub track: Option<String>,
    pub artist: Option<String>,
}

impl SourceMeta {
    /// Handles and names that must not appear in the output.
    pub fn branding(&self) -> Vec<String> {
        [&self.uploader, &self.uploader_id, &self.channel]
            .into_iter()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

/// Reads uploader metadata for a URL through yt-dlp without downloading the video.
/// Returns `None` when yt-dlp fails or times out, so callers can carry on without it.
pub async fn fetch_source_meta(url: &str) -> Option<SourceMeta> {
    let run = Command::new("yt-dlp")
        .args(["--no-playlist", "--skip-download", "--dump-single-json", "--no-warnings", url])
        .output();
    let output = tokio::time::timeout(std::time::Duration::from_secs(45), run)
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&output.stdout).ok()?;
    let pick = |key: &str| v[key].as_str().map(str::to_string).filter(|s| !s.trim().is_empty());
    Some(SourceMeta {
        title: pick("title"),
        uploader: pick("uploader"),
        uploader_id: pick("uploader_id"),
        channel: pick("channel"),
        track: pick("track"),
        artist: pick("artist").or_else(|| {
            v["artists"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty())
        }),
    })
}

/// Probes a video or audio file via ffprobe to extract exact timing, FPS, dimensions, and audio info.
pub async fn probe_media(path: &Path) -> Result<VideoProbe> {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Strip Windows extended path prefix \\?\ if canonicalize adds it
    let clean_path = strip_win_prefix(&abs);

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            &clean_path,
        ])
        .output()
        .await
        .context("Failed to spawn ffprobe — ensure ffmpeg/ffprobe is on PATH")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("ffprobe failed on {}: {}", clean_path, stderr.trim());
    }

    let json: Value = serde_json::from_slice(&output.stdout)?;
    let streams = json["streams"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let mut width = 1080u32;
    let mut height = 1920u32;
    let mut fps = 30.0f64;
    let mut codec = "h264".to_string();
    let mut has_audio = false;
    let mut sample_rate = 48000u32;
    let mut audio_channels = 2u32;
    let mut stream_duration = 0.0f64;

    for s in &streams {
        match s["codec_type"].as_str() {
            Some("video") => {
                width = s["width"].as_u64().unwrap_or(1080) as u32;
                height = s["height"].as_u64().unwrap_or(1920) as u32;
                codec = s["codec_name"].as_str().unwrap_or("h264").to_string();
                let fr_str = s["avg_frame_rate"]
                    .as_str()
                    .filter(|v| *v != "0/0")
                    .or_else(|| s["r_frame_rate"].as_str())
                    .unwrap_or("30/1");
                fps = parse_rational_fps(fr_str).unwrap_or(30.0);
                if let Some(d) = s["duration"].as_str().and_then(|v| v.parse::<f64>().ok()) {
                    stream_duration = stream_duration.max(d);
                }
            }
            Some("audio") => {
                has_audio = true;
                sample_rate = s["sample_rate"]
                    .as_str()
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(48000);
                audio_channels = s["channels"].as_u64().unwrap_or(2) as u32;
                if let Some(d) = s["duration"].as_str().and_then(|v| v.parse::<f64>().ok()) {
                    stream_duration = stream_duration.max(d);
                }
            }
            _ => {}
        }
    }

    let format_duration = json["format"]["duration"]
        .as_str()
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(stream_duration);

    let duration_sec = if format_duration > 0.0 {
        format_duration
    } else {
        stream_duration.max(1.0)
    };

    let filename = Path::new(&clean_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "media.mp4".to_string());

    Ok(VideoProbe {
        path: clean_path,
        filename,
        width,
        height,
        fps,
        duration_sec,
        has_audio,
        sample_rate,
        audio_channels,
        codec,
    })
}

pub fn strip_win_prefix(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s
    }
}

fn parse_rational_fps(s: &str) -> Option<f64> {
    if let Some((num, den)) = s.split_once('/') {
        let n: f64 = num.parse().ok()?;
        let d: f64 = den.parse().ok()?;
        if d > 0.0 && n > 0.0 {
            return Some(n / d);
        }
    }
    s.parse::<f64>().ok().filter(|&v| v > 0.0)
}
