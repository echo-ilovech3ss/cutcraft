//! Media inbox: clips from the built-in MovieBox browser, pasted links, browser
//! extensions or scripts are downloaded here and become one-click edit sources.

use crate::models::VideoProbe;
use crate::pipeline::downloader;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LibraryStatus {
    Queued,
    Downloading,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryItem {
    pub id: String,
    pub title: String,
    pub source: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    pub status: LibraryStatus,
    pub progress_pct: f32,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub subtitle_path: Option<String>,
    #[serde(default)]
    pub thumb_path: Option<String>,
    #[serde(default)]
    pub probe: Option<VideoProbe>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub start_sec: Option<f64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    pub created_at: DateTime<Utc>,
}

/// Headers may arrive as `[["Referer","..."]]` (MovieBox-TUI) or `{"Referer":"..."}`.
fn de_headers<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, String)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum H {
        Pairs(Vec<(String, String)>),
        Map(HashMap<String, String>),
        None,
    }
    Ok(match Option::<H>::deserialize(d)? {
        Some(H::Pairs(v)) => v,
        Some(H::Map(m)) => m.into_iter().collect(),
        _ => Vec::new(),
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct IngestRequest {
    pub url: String,
    #[serde(default, deserialize_with = "de_headers")]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub subtitle_url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// Optional range: only grab [start_sec, start_sec + duration_sec).
    #[serde(default)]
    pub start_sec: Option<f64>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    /// Highlight reel mode: grab several `(start_sec, duration_sec)` windows and
    /// stitch them into one source, so a 2-hour movie becomes a ~2-minute pool of
    /// moments without downloading gigabytes. Overrides `start_sec`/`duration_sec`.
    #[serde(default)]
    pub segments: Vec<(f64, f64)>,
    /// Decode + re-encode instead of stream copy. Needed for frame-accurate cuts
    /// out of long-GOP / open-GOP HEVC sources (copy leaves broken leading frames).
    #[serde(default)]
    pub reencode: bool,
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
    items: Arc<RwLock<Vec<LibraryItem>>>,
}

impl Library {
    pub fn load(project_root: &Path) -> Self {
        let root = project_root.join("data").join("library");
        let _ = std::fs::create_dir_all(&root);
        let mut items: Vec<LibraryItem> = std::fs::read_to_string(root.join("index.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // Anything mid-download when we last exited is stale.
        for it in &mut items {
            if matches!(it.status, LibraryStatus::Queued | LibraryStatus::Downloading) {
                it.status = LibraryStatus::Failed;
                it.error = Some("Interrupted (CutCraft restarted)".into());
            }
        }
        Self { root, items: Arc::new(RwLock::new(items)) }
    }

    pub async fn list(&self) -> Vec<LibraryItem> {
        let mut v = self.items.read().await.clone();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub async fn get(&self, id: &str) -> Option<LibraryItem> {
        self.items.read().await.iter().find(|i| i.id == id).cloned()
    }

    async fn persist(&self) {
        let snapshot = self.items.read().await.clone();
        if let Ok(s) = serde_json::to_string_pretty(&snapshot) {
            let _ = tokio::fs::write(self.root.join("index.json"), s).await;
        }
    }

    async fn update<F: FnOnce(&mut LibraryItem)>(&self, id: &str, f: F, persist: bool) {
        {
            let mut w = self.items.write().await;
            if let Some(it) = w.iter_mut().find(|i| i.id == id) {
                f(it);
            }
        }
        if persist {
            self.persist().await;
        }
    }

    pub async fn remove(&self, id: &str) -> bool {
        let removed = {
            let mut w = self.items.write().await;
            let before = w.len();
            let mut gone = None;
            w.retain(|i| {
                if i.id == id {
                    gone = Some(i.clone());
                    false
                } else {
                    true
                }
            });
            if let Some(it) = gone {
                // only delete files we own
                for p in [&it.path, &it.subtitle_path, &it.thumb_path].into_iter().flatten() {
                    let pb = PathBuf::from(p);
                    if pb.starts_with(&self.root) || pb.to_string_lossy().contains("data\\library") || pb.to_string_lossy().contains("data/library") {
                        let _ = std::fs::remove_file(pb);
                    }
                }
            }
            w.len() != before
        };
        if removed {
            self.persist().await;
        }
        removed
    }

    /// Registers an ingest and starts downloading in the background.
    pub async fn ingest(&self, req: IngestRequest, http: reqwest::Client) -> LibraryItem {
        let id = uuid::Uuid::new_v4().to_string()[..8].to_string();
        let title = req
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| guess_title(&req.url));
        let item = LibraryItem {
            id: id.clone(),
            title,
            source: req.source.clone().unwrap_or_else(|| "url".into()),
            provider: req.provider.clone(),
            season: req.season,
            episode: req.episode,
            cover_url: req.cover_url.clone(),
            status: LibraryStatus::Queued,
            progress_pct: 0.0,
            path: None,
            subtitle_path: None,
            thumb_path: None,
            probe: None,
            error: None,
            start_sec: req.start_sec,
            duration_sec: req.duration_sec,
            created_at: Utc::now(),
        };
        self.items.write().await.push(item.clone());
        self.persist().await;

        let lib = self.clone();
        tokio::spawn(async move {
            let res = lib.download(&id, &req, &http).await;
            if let Err(e) = res {
                tracing::warn!("ingest {} failed: {:#}", id, e);
                lib.update(
                    &id,
                    |it| {
                        it.status = LibraryStatus::Failed;
                        it.error = Some(format!("{:#}", e));
                    },
                    true,
                )
                .await;
            }
        });
        item
    }

    async fn download(&self, id: &str, req: &IngestRequest, http: &reqwest::Client) -> Result<()> {
        let item = self.get(id).await.context("item vanished")?;
        let stem = format!("{}_{}", safe_stem(&item.title, item.season, item.episode), id);
        let out = self.root.join(format!("{}.mp4", stem));
        self.update(id, |it| it.status = LibraryStatus::Downloading, true).await;

        let looks_like_page = !is_probably_media(&req.url);
        let mut actual_segs: Option<Vec<(f64, f64)>> = None;
        let mut result = if !req.segments.is_empty() && !looks_like_page {
            match self.grab_segments(id, req, &stem, &out).await {
                Ok(segs) => {
                    actual_segs = Some(segs);
                    Ok(())
                }
                Err(e) => Err(e),
            }
        } else if looks_like_page {
            Err(anyhow::anyhow!("page url"))
        } else {
            self.ffmpeg_grab(id, req, &out, req.reencode).await
        };
        if result.is_err() && !looks_like_page && req.segments.is_empty() && !req.reencode {
            // container/codec mismatch (e.g. HEVC in TS -> mp4) -> transcode
            let _ = tokio::fs::remove_file(&out).await;
            result = self.ffmpeg_grab(id, req, &out, true).await;
        }
        if let Err(ff_err) = result {
            let _ = tokio::fs::remove_file(&out).await;
            if !is_remote(&req.url) {
                return Err(ff_err.context("could not read local file"));
            }
            if let Err(yt_err) = self.yt_dlp_grab(req, &out).await {
                bail!("ffmpeg: {:#} — yt-dlp: {:#}", ff_err, yt_err);
            }
        }

        // Remap subtitles AFTER grabbing segments using actual probed part durations for frame-exact lip-sync
        if let Some(sub) = &req.subtitle_url {
            let remap_slice = actual_segs
                .as_deref()
                .or_else(|| (!req.segments.is_empty()).then_some(req.segments.as_slice()));
            match fetch_subtitle(http, sub, &req.headers, &self.root.join(&stem), req.start_sec, remap_slice).await {
                Ok(p) => {
                    let ps = downloader::strip_win_prefix(&p);
                    self.update(id, |it| it.subtitle_path = Some(ps), false).await;
                }
                Err(e) => tracing::info!("subtitle fetch skipped: {}", e),
            }
        }

        let probe = downloader::probe_media(&out).await?;
        let thumb = self.root.join(format!("{}.jpg", stem));
        let mid = probe.duration_sec * 0.37;
        let _ = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-ss", &format!("{:.2}", mid), "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-vf", "scale=360:-2", "-q:v", "4"])
            .arg(&thumb)
            .output()
            .await;
        let path_s = downloader::strip_win_prefix(&out);
        let thumb_s = thumb.exists().then(|| downloader::strip_win_prefix(&thumb));
        self.update(
            id,
            |it| {
                it.status = LibraryStatus::Ready;
                it.progress_pct = 100.0;
                it.path = Some(path_s);
                it.thumb_path = thumb_s;
                it.probe = Some(probe);
                it.error = None;
            },
            true,
        )
        .await;
        Ok(())
    }

    async fn ffmpeg_grab(&self, id: &str, req: &IngestRequest, out: &Path, transcode: bool) -> Result<()> {
        self.ffmpeg_grab_ranged(id, req, out, transcode, Some((0.0, 99.0))).await
    }

    async fn ffmpeg_grab_ranged(
        &self,
        id: &str,
        req: &IngestRequest,
        out: &Path,
        transcode: bool,
        pct_range: Option<(f32, f32)>,
    ) -> Result<()> {
        let header_blob: String = req
            .headers
            .iter()
            .filter(|(k, _)| !k.trim().is_empty())
            .map(|(k, v)| format!("{}: {}\r\n", k.trim(), v.trim()))
            .collect();
        // Expected output length for progress.
        let expected = match req.duration_sec {
            Some(d) if d > 0.0 => Some(d),
            _ => probe_remote_duration(&req.url, &header_blob).await.map(|d| d - req.start_sec.unwrap_or(0.0)),
        };

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1"]);
        if !header_blob.is_empty() {
            cmd.args(["-headers", &header_blob]);
        }
        if is_remote(&req.url) {
            cmd.args(["-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "4"]);
        }
        if let Some(s) = req.start_sec.filter(|s| *s > 0.0) {
            cmd.args(["-ss", &format!("{:.3}", s)]);
        }
        cmd.args(["-i", &req.url]);
        if let Some(d) = req.duration_sec.filter(|d| *d > 0.0) {
            cmd.args(["-t", &format!("{:.3}", d)]);
        }
        cmd.args(["-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn", "-avoid_negative_ts", "make_zero"]);
        if transcode {
            cmd.args([
                "-vf", "scale='min(1920,iw)':-2",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-b:a", "192k", "-ac", "2", "-ar", "48000",
            ]);
        } else {
            cmd.args(["-c", "copy"]);
        }
        cmd.args(["-movflags", "+faststart"]).arg(out);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
        #[cfg(windows)]
        {
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd.spawn().context("spawn ffmpeg")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let mut lines = BufReader::new(stdout).lines();
        let mut last_pct = -1.0f32;
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
                if let (Ok(us), Some(total), Some(pct_range)) = (v.trim().parse::<f64>(), expected, pct_range) {
                    if total > 0.5 {
                        let frac = ((us / 1e6) / total).clamp(0.0, 1.0) as f32;
                        let pct = (pct_range.0 + frac * (pct_range.1 - pct_range.0)).min(99.0);
                        if pct - last_pct >= 1.0 {
                            last_pct = pct;
                            self.update(id, |it| it.progress_pct = pct, false).await;
                        }
                    }
                }
            }
        }
        let output = child.wait_with_output().await?;
        if !output.status.success() {
            bail!("ffmpeg: {}", String::from_utf8_lossy(&output.stderr).trim().chars().take(400).collect::<String>());
        }
        let size = tokio::fs::metadata(out).await.map(|m| m.len()).unwrap_or(0);
        if size < 50_000 {
            bail!("ffmpeg produced an empty file");
        }
        Ok(())
    }

    /// Grab each highlight window (transcoded for frame-accurate GOP alignment & A/V sync)
    /// and concatenate them into `out`, returning the actual `(source_start, actual_dur)` per chunk.
    async fn grab_segments(&self, id: &str, req: &IngestRequest, stem: &str, out: &Path) -> Result<Vec<(f64, f64)>> {
        self.grab_parts(id, req, stem, out, true).await
    }

    /// Grab every window (three at a time) into `<stem>_parts/`, probe actual durations, then concat.
    async fn grab_parts(&self, id: &str, req: &IngestRequest, stem: &str, out: &Path, transcode: bool) -> Result<Vec<(f64, f64)>> {
        use futures_util::StreamExt;
        let n = req.segments.len();
        let dir = self.root.join(format!("{}_parts", stem));
        let _ = tokio::fs::remove_dir_all(&dir).await;
        tokio::fs::create_dir_all(&dir).await?;
        let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        type PartFut = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(usize, f64, PathBuf)>> + Send>>;
        let mut jobs: Vec<PartFut> = Vec::with_capacity(n);
        for (i, (start, dur)) in req.segments.iter().copied().enumerate() {
            let seg = IngestRequest {
                start_sec: Some(start),
                duration_sec: Some(dur),
                segments: Vec::new(),
                subtitle_url: None,
                ..req.clone()
            };
            let part = dir.join(format!("part{:02}.mp4", i));
            let done = done.clone();
            let lib = self.clone();
            let id = id.to_string();
            jobs.push(Box::pin(async move {
                let r = lib
                    .ffmpeg_grab_ranged(&id, &seg, &part, transcode, None)
                    .await
                    .with_context(|| format!("segment {} of {}", i + 1, n));
                let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                lib.update(&id, |it| it.progress_pct = (k as f32 / n as f32 * 96.0).min(96.0), false).await;
                r?;
                let actual_d = downloader::probe_media(&part)
                    .await
                    .ok()
                    .map(|p| p.duration_sec)
                    .filter(|d| *d > 0.1)
                    .unwrap_or(dur);
                Ok((i, actual_d, part))
            }));
        }
        let results: Vec<Result<(usize, f64, PathBuf)>> =
            futures_util::stream::iter(jobs).buffer_unordered(3).collect().await;
        let mut parts: Vec<(usize, f64, PathBuf)> = results.into_iter().collect::<Result<_>>()?;
        parts.sort_by_key(|(i, _, _)| *i);
        let actual_segs: Vec<(f64, f64)> = parts
            .iter()
            .zip(req.segments.iter())
            .map(|((_, ad, _), (st, _))| (*st, *ad))
            .collect();
        let part_paths: Vec<PathBuf> = parts.into_iter().map(|(_, _, p)| p).collect();
        self.concat_parts(&dir, &part_paths, out, transcode).await?;
        Ok(actual_segs)
    }

    async fn concat_parts(&self, dir: &Path, parts: &[PathBuf], out: &Path, already_uniform: bool) -> Result<()> {
        let list = dir.join("list.txt");
        let body: String = parts
            .iter()
            .map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\\', "/").replace('\'', "'\\''")))
            .collect();
        tokio::fs::write(&list, body).await?;
        let run = |copy: bool| {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i"])
                .arg(&list);
            if copy {
                cmd.args(["-c", "copy"]);
            } else {
                cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"]);
            }
            cmd.args(["-movflags", "+faststart"]).arg(out);
            #[cfg(windows)]
            {
                cmd.creation_flags(0x08000000);
            }
            cmd
        };
        let mut o = run(true).output().await.context("spawn ffmpeg concat")?;
        if !o.status.success() && !already_uniform {
            o = run(false).output().await.context("spawn ffmpeg concat")?;
        }
        let _ = tokio::fs::remove_dir_all(dir).await;
        if !o.status.success() {
            bail!("concat: {}", String::from_utf8_lossy(&o.stderr).trim().chars().take(300).collect::<String>());
        }
        Ok(())
    }

    async fn yt_dlp_grab(&self, req: &IngestRequest, out: &Path) -> Result<()> {
        let mut cmd = Command::new("yt-dlp");
        cmd.args(["--no-playlist", "--merge-output-format", "mp4", "-o"]).arg(out);
        for (k, v) in &req.headers {
            cmd.args(["--add-header", &format!("{}:{}", k, v)]);
        }
        if let (Some(s), d) = (req.start_sec, req.duration_sec) {
            let end = d.map(|d| format!("{:.2}", s + d)).unwrap_or_else(|| "inf".into());
            cmd.args(["--download-sections", &format!("*{:.2}-{}", s, end)]);
        }
        cmd.arg(&req.url);
        let o = cmd.output().await.context("spawn yt-dlp")?;
        if !o.status.success() || !out.exists() {
            bail!("yt-dlp: {}", String::from_utf8_lossy(&o.stderr).trim().chars().take(400).collect::<String>());
        }
        Ok(())
    }
}

async fn probe_remote_duration(url: &str, header_blob: &str) -> Option<f64> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error"]);
    if !header_blob.is_empty() {
        cmd.args(["-headers", header_blob]);
    }
    cmd.args(["-show_entries", "format=duration", "-of", "default=nw=1:nk=1", url]);
    let fut = cmd.output();
    let o = tokio::time::timeout(std::time::Duration::from_secs(20), fut).await.ok()?.ok()?;
    String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok().filter(|d| *d > 0.0)
}

async fn fetch_subtitle(
    http: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
    stem: &Path,
    shift_sec: Option<f64>,
    remap: Option<&[(f64, f64)]>,
) -> Result<PathBuf> {
    let mut rq = http.get(url);
    for (k, v) in headers {
        rq = rq.header(k.as_str(), v.as_str());
    }
    let body = rq.send().await?.error_for_status()?.text().await?;
    let lower = url.to_lowercase();
    let ext = if lower.contains(".vtt") || body.trim_start().starts_with("WEBVTT") {
        "vtt"
    } else if lower.contains(".ass") || lower.contains(".ssa") {
        "ass"
    } else {
        "srt"
    };
    let body = match (remap, shift_sec) {
        (Some(segs), _) if ext != "ass" => remap_cues(&body, segs, ext == "vtt"),
        (_, Some(s)) if s > 0.0 && ext != "ass" => shift_timestamps(&body, -s),
        _ => body,
    };
    let p = stem.with_extension(ext);
    tokio::fs::write(&p, body).await?;
    Ok(p)
}

/// Shift every `HH:MM:SS[,.]mmm` timestamp by `delta` seconds (clamped at 0) so a
/// subtitle file lines up with a range-trimmed clip.
fn shift_timestamps(text: &str, delta: f64) -> String {
    let mut out = String::with_capacity(text.len());
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if i + 12 <= b.len()
            && b[i].is_ascii_digit()
            && b[i + 1].is_ascii_digit()
            && b[i + 2] == b':'
            && b[i + 5] == b':'
            && (b[i + 8] == b',' || b[i + 8] == b'.')
        {
            let s = &text[i..i + 12];
            let parse = || -> Option<f64> {
                let h: f64 = s[0..2].parse().ok()?;
                let m: f64 = s[3..5].parse().ok()?;
                let sec: f64 = s[6..8].parse().ok()?;
                let ms: f64 = s[9..12].parse().ok()?;
                Some(h * 3600.0 + m * 60.0 + sec + ms / 1000.0)
            };
            if let Some(t) = parse() {
                let t = (t + delta).max(0.0);
                let total_ms = (t * 1000.0).round() as u64;
                let sep = b[i + 8] as char;
                out.push_str(&format!(
                    "{:02}:{:02}:{:02}{}{:03}",
                    total_ms / 3_600_000,
                    (total_ms / 60_000) % 60,
                    (total_ms / 1000) % 60,
                    sep,
                    total_ms % 1000
                ));
                i += 12;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_ts(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        [m, s] => (0.0, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        _ => return None,
    };
    Some(h * 3600.0 + m * 60.0 + sec)
}

fn fmt_ts(t: f64, vtt: bool) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{}{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        if vtt { '.' } else { ',' },
        ms % 1000
    )
}

/// Re-time subtitle cues onto a highlight reel: keep cues that start inside a
/// grabbed window, moved to that window's position in the stitched clip.
fn remap_cues(text: &str, segs: &[(f64, f64)], vtt: bool) -> String {
    let norm = text.replace("\r\n", "\n");
    let mut out = String::new();
    if vtt {
        out.push_str("WEBVTT\n\n");
    }
    let mut n = 0;
    for block in norm.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(ti) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let mut it = lines[ti].split("-->");
        let (Some(a), Some(b)) = (it.next(), it.next()) else { continue };
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(a), Some(b)) = (parse_ts(a), parse_ts(b)) else { continue };
        let mut offset = 0.0;
        for (s, d) in segs {
            if a >= *s && a < s + d {
                let na = offset + (a - s);
                let nb = offset + (b.min(s + d) - s);
                n += 1;
                if !vtt {
                    out.push_str(&format!("{}\n", n));
                }
                out.push_str(&format!("{} --> {}\n", fmt_ts(na, vtt), fmt_ts(nb.max(na + 0.2), vtt)));
                for l in &lines[ti + 1..] {
                    out.push_str(l);
                    out.push('\n');
                }
                out.push('\n');
                break;
            }
            offset += d;
        }
    }
    out
}

fn is_remote(url: &str) -> bool {
    let l = url.trim_start().to_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

fn is_probably_media(url: &str) -> bool {
    let l = url.to_lowercase();
    let path = l.split('?').next().unwrap_or(&l);
    [".m3u8", ".mp4", ".mkv", ".webm", ".mov", ".ts", ".m4v", ".avi", ".mpd", ".flv"]
        .iter()
        .any(|e| path.ends_with(e) || path.contains(&format!("{}/", e)))
        || l.contains("m3u8")
        || !(l.contains("youtube.com") || l.contains("youtu.be") || l.contains("instagram.com") || l.contains("tiktok.com"))
}

fn guess_title(url: &str) -> String {
    let path = url.split('?').next().unwrap_or(url);
    path.rsplit('/')
        .find(|s| !s.is_empty())
        .map(|s| s.rsplit_once('.').map(|(a, _)| a).unwrap_or(s).replace(['_', '-', '+'], " "))
        .filter(|s| s.len() >= 3)
        .unwrap_or_else(|| "Untitled clip".into())
}

fn safe_stem(title: &str, season: Option<u32>, episode: Option<u32>) -> String {
    let mut base: String = title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    base.truncate(48);
    if base.is_empty() {
        base = "clip".into();
    }
    match (season, episode) {
        (Some(s), Some(e)) => format!("{}_S{:02}E{:02}", base, s, e),
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaps_cues_onto_highlight_reel() {
        let srt = "1\n00:00:05,000 --> 00:00:07,000\nskip\n\n2\n00:01:02,000 --> 00:01:04,500\nkeep one\n\n3\n00:02:01,000 --> 00:02:09,000\nkeep two\n";
        let out = remap_cues(srt, &[(60.0, 10.0), (120.0, 5.0)], false);
        assert!(!out.contains("skip"));
        assert!(out.contains("00:00:02,000 --> 00:00:04,500\nkeep one"));
        assert!(out.contains("00:00:11,000 --> 00:00:15,000\nkeep two"));
    }

    #[test]
    fn shifts_srt_and_vtt() {
        let srt = "1\n00:01:05,500 --> 00:01:07,000\nHi\n";
        let out = shift_timestamps(srt, -60.0);
        assert!(out.contains("00:00:05,500 --> 00:00:07,000"));
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nx";
        assert!(shift_timestamps(vtt, -5.0).contains("00:00:00.000 --> 00:00:00.000"));
    }

    #[test]
    fn headers_accept_pairs_and_maps() {
        let a: IngestRequest = serde_json::from_str(r#"{"url":"https://x/y.m3u8","headers":[["Referer","https://a"]]}"#).unwrap();
        assert_eq!(a.headers[0].0, "Referer");
        let b: IngestRequest = serde_json::from_str(r#"{"url":"https://x/y.mp4","headers":{"User-Agent":"z"}}"#).unwrap();
        assert_eq!(b.headers[0].1, "z");
        let c: IngestRequest = serde_json::from_str(r#"{"url":"https://x/y.mp4"}"#).unwrap();
        assert!(c.headers.is_empty());
    }

    #[test]
    fn stems_and_titles() {
        assert_eq!(safe_stem("The Office: S1", Some(1), Some(2)), "The_Office_S1_S01E02");
        assert_eq!(guess_title("https://cdn.x/movies/Big_Buck-Bunny.mp4?t=1"), "Big Buck Bunny");
        assert!(is_probably_media("https://cdn.x/a/master.m3u8?token=1"));
        assert!(!is_probably_media("https://www.youtube.com/watch?v=abc"));
    }
}
