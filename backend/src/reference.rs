//! Reference video slot.
//!
//! A reference is a finished edit the user wants to match. CutCraft measures its timing and look
//! and recreates them on the user's own footage. The reference itself never reaches the output,
//! and every record can build an `OriginalityGuard` that enforces that.
//!
//! This module registers a reference (a link or a local file), downloads it when needed, and
//! produces a coarse DNA preview from the analyzers that already exist: cut density, shot lengths,
//! tempo and a keyframe strip. The full Edit DNA from the deconstructor replaces the preview
//! payload later. The card in the UI reads `DnaPreview`, so the shape stays stable.

use crate::dna::{self, DnaSummary};
use crate::models::{AudioAnalysis, ShotSegment, VideoProbe};
use crate::pipeline::originality::OriginalityGuard;
use crate::pipeline::audio_id::{self, AudioSummary, ReferenceFacts};
use crate::pipeline::{audio, downloader, vision};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Looking up and aligning the full track, then matching the effects. A hang here must not hold the card.
const AUDIO_ID_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(900);

pub const PREVIEW_VERSION: &str = "preview-0";
/// Longer references make the shot scan slow and are rarely a single edit.
pub const MAX_REFERENCE_SEC: f64 = 300.0;
const ANALYSIS_TIMEOUT_SEC: u64 = 1200;
const STRIP_FRAMES: u32 = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceStatus {
    Queued,
    Downloading,
    Analyzing,
    Ready,
    Failed,
}

impl ReferenceStatus {
    fn is_terminal(&self) -> bool {
        matches!(self, ReferenceStatus::Ready | ReferenceStatus::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewShot {
    pub start_sec: f64,
    pub end_sec: f64,
    pub motion: String,
    /// Motion energy scaled to 0..1 across the reference.
    pub energy: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DnaPreview {
    pub dna_version: String,
    pub duration_sec: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub aspect: String,
    pub shot_count: usize,
    pub cuts_per_sec: f64,
    pub mean_shot_sec: f64,
    pub median_shot_sec: f64,
    pub shortest_shot_sec: f64,
    pub longest_shot_sec: f64,
    pub shots: Vec<PreviewShot>,
    pub letterboxed: bool,
    pub has_audio: bool,
    pub bpm: Option<f64>,
    pub beat_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceRecord {
    pub id: String,
    pub created_at: DateTime<Utc>,
    pub status: ReferenceStatus,
    #[serde(default)]
    pub stage_detail: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// Creator handles and names that must not appear in the output.
    #[serde(default)]
    pub creator_branding: Vec<String>,
    #[serde(default)]
    pub probe: Option<VideoProbe>,
    #[serde(default)]
    pub preview: Option<DnaPreview>,
    #[serde(default)]
    pub strip_path: Option<String>,
    /// Edit DNA v1 from the deconstructor, `data/references/<id>/dna.json`.
    #[serde(default)]
    pub dna_path: Option<String>,
    #[serde(default)]
    pub dna: Option<DnaSummary>,
    /// Why the full DNA is missing. The coarse preview still works.
    #[serde(default)]
    pub dna_error: Option<String>,
    /// Frame hashes for the perceptual originality check.
    #[serde(default)]
    pub hash_path: Option<String>,
    /// The music the platform lists for the reel, when the page names it.
    #[serde(default)]
    pub music_track: Option<String>,
    #[serde(default)]
    pub music_artist: Option<String>,
    /// What was learned about the reel's music and effects. The full result is `audio_path`.
    #[serde(default)]
    pub audio: Option<AudioSummary>,
    #[serde(default)]
    pub audio_path: Option<String>,
    #[serde(default)]
    pub audio_error: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl ReferenceRecord {
    /// Guard that rejects this reference's footage, URL and branding. Pass `false` to also refuse the
    /// reference as a soundtrack. The edit follows the reference's music by default, so callers pass `true`.
    pub fn guard(&self, allow_reference_audio: bool) -> OriginalityGuard {
        let mut guard = OriginalityGuard::new()
            .with_branding(&self.creator_branding)
            .allow_reference_audio(allow_reference_audio);
        if let Some(p) = &self.path {
            guard = guard.with_reference_path(p);
        }
        if let Some(u) = &self.source_url {
            guard = guard.with_reference_url(u);
        }
        guard
    }

    /// What the perceptual check compares against: the stored frame hashes, else the video.
    pub fn visual_reference(&self) -> Option<PathBuf> {
        self.hash_path.as_ref().or(self.path.as_ref()).map(PathBuf::from)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateReferenceRequest {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// Optional creator handle the user knows about, for example from a local file.
    #[serde(default)]
    pub creator_handle: Option<String>,
}

#[derive(Clone)]
pub struct ReferenceStore {
    project_root: PathBuf,
    root: PathBuf,
    items: Arc<RwLock<HashMap<String, ReferenceRecord>>>,
}

impl ReferenceStore {
    pub fn load(project_root: &Path) -> Self {
        let root = project_root.join("data").join("references");
        let _ = std::fs::create_dir_all(&root);
        let mut map = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(&root) {
            for entry in rd.flatten() {
                let file = entry.path().join("reference.json");
                let Ok(raw) = std::fs::read_to_string(&file) else { continue };
                let Ok(mut rec) = serde_json::from_str::<ReferenceRecord>(&raw) else { continue };
                if !rec.status.is_terminal() {
                    rec.status = ReferenceStatus::Failed;
                    rec.error = Some("Analysis was interrupted by a restart. Add the reference again.".into());
                }
                map.insert(rec.id.clone(), rec);
            }
        }
        Self {
            project_root: project_root.to_path_buf(),
            root,
            items: Arc::new(RwLock::new(map)),
        }
    }

    pub async fn list(&self) -> Vec<ReferenceRecord> {
        let mut all: Vec<ReferenceRecord> = self.items.read().await.values().cloned().collect();
        all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        all
    }

    pub async fn get(&self, id: &str) -> Option<ReferenceRecord> {
        self.items.read().await.get(id).cloned()
    }

    pub async fn remove(&self, id: &str) -> bool {
        let removed = self.items.write().await.remove(id).is_some();
        if removed {
            let _ = tokio::fs::remove_dir_all(self.root.join(id)).await;
        }
        removed
    }

    /// Validates the request, stores a queued record and analyzes it in the background.
    pub async fn create(&self, req: CreateReferenceRequest) -> Result<ReferenceRecord> {
        let url = req.url.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let path = req.path.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let (source_url, local_path) = match (url, path) {
            (Some(_), Some(_)) => bail!("Send either a link or a file for the reference, not both."),
            (None, None) => bail!("Send a link or a file for the reference."),
            (Some(u), None) => {
                if !(u.starts_with("http://") || u.starts_with("https://")) {
                    bail!("The reference link must start with http:// or https://");
                }
                (Some(u.to_string()), None)
            }
            (None, Some(p)) => {
                let pb = PathBuf::from(p);
                if !pb.is_file() {
                    bail!("Reference file not found: {}", p);
                }
                (None, Some(downloader::strip_win_prefix(&std::fs::canonicalize(&pb).unwrap_or(pb))))
            }
        };

        let mut branding = Vec::new();
        if let Some(h) = req.creator_handle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            branding.push(h.to_string());
        }
        let record = ReferenceRecord {
            id: Uuid::new_v4().to_string()[..8].to_string(),
            created_at: Utc::now(),
            status: ReferenceStatus::Queued,
            stage_detail: None,
            source_url,
            path: local_path,
            title: None,
            creator_branding: branding,
            probe: None,
            preview: None,
            strip_path: None,
            dna_path: None,
            dna: None,
            dna_error: None,
            hash_path: None,
            music_track: None,
            music_artist: None,
            audio: None,
            audio_path: None,
            audio_error: None,
            error: None,
        };
        self.items.write().await.insert(record.id.clone(), record.clone());
        self.persist(&record).await;

        let store = self.clone();
        let id = record.id.clone();
        tokio::spawn(async move {
            let run = tokio::time::timeout(
                std::time::Duration::from_secs(ANALYSIS_TIMEOUT_SEC),
                store.analyze(&id),
            )
            .await;
            let failure = match run {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e.to_string()),
                Err(_) => Some("Reference analysis timed out.".to_string()),
            };
            if let Some(msg) = failure {
                tracing::warn!("reference {} failed: {}", id, msg);
                store
                    .update(&id, |r| {
                        r.status = ReferenceStatus::Failed;
                        r.error = Some(msg);
                    })
                    .await;
            }
        });
        Ok(record)
    }

    async fn update<F: FnOnce(&mut ReferenceRecord)>(&self, id: &str, f: F) {
        let snapshot = {
            let mut map = self.items.write().await;
            let Some(rec) = map.get_mut(id) else { return };
            f(rec);
            rec.clone()
        };
        self.persist(&snapshot).await;
    }

    async fn persist(&self, rec: &ReferenceRecord) {
        let dir = self.root.join(&rec.id);
        if tokio::fs::create_dir_all(&dir).await.is_err() {
            return;
        }
        if let Ok(json) = serde_json::to_string_pretty(rec) {
            let _ = tokio::fs::write(dir.join("reference.json"), json).await;
        }
    }

    async fn analyze(&self, id: &str) -> Result<()> {
        let rec = self.get(id).await.context("reference vanished")?;
        let dir = self.root.join(id);

        let video_path: PathBuf = match (&rec.source_url, &rec.path) {
            (Some(url), _) => {
                self.update(id, |r| {
                    r.status = ReferenceStatus::Downloading;
                    r.stage_detail = Some("Downloading the reference".into());
                })
                .await;
                let source_dir = dir.join("source");
                let (downloaded, meta) = tokio::join!(
                    downloader::download_url(url, &source_dir),
                    downloader::fetch_source_meta(url)
                );
                let downloaded = downloaded?;
                let downloaded_str = downloader::strip_win_prefix(&downloaded);
                self.update(id, |r| {
                    r.path = Some(downloaded_str.clone());
                    if let Some(m) = &meta {
                        r.title = m.title.clone();
                        r.music_track = m.track.clone();
                        r.music_artist = m.artist.clone();
                        for b in m.branding() {
                            if !r.creator_branding.contains(&b) {
                                r.creator_branding.push(b);
                            }
                        }
                    }
                })
                .await;
                downloaded
            }
            (None, Some(p)) => PathBuf::from(p),
            (None, None) => bail!("reference has no source"),
        };

        self.update(id, |r| {
            r.status = ReferenceStatus::Analyzing;
            r.stage_detail = Some("Measuring cuts and tempo".into());
        })
        .await;
        let probe = downloader::probe_media(&video_path).await?;
        if probe.duration_sec > MAX_REFERENCE_SEC {
            bail!(
                "The reference is {:.0}s long. Use a clip of {:.0}s or less.",
                probe.duration_sec,
                MAX_REFERENCE_SEC
            );
        }
        let shots = vision::analyze_video_shots(&video_path, &probe, None).await?;
        let audio_analysis = if probe.has_audio {
            audio::analyze_audio(&video_path, probe.duration_sec).await.ok()
        } else {
            None
        };
        let preview = build_preview(&probe, &shots, audio_analysis.as_ref());
        let strip = make_strip(&video_path, probe.duration_sec, &dir.join("strip.jpg")).await;

        // Full Edit DNA and frame hashes. The coarse preview above already works, so a failure here is
        // recorded and shown on the card, not fatal.
        self.update(id, |r| {
            r.stage_detail = Some("Measuring effects, camera moves, text and grade".into());
        })
        .await;
        let dna_dir = dir.join("dna");
        let hash_out = dir.join("frame_hashes.npz");
        let (dna_res, hash_res) = tokio::join!(
            dna::runner::deconstruct(&self.project_root, &video_path, &dna_dir),
            dna::runner::hash_reference(&self.project_root, &video_path, &hash_out),
        );

        self.update(id, |r| {
            match dna_res {
                Ok(d) => {
                    r.dna = Some(d.summary());
                    r.dna_path = Some(downloader::strip_win_prefix(&dir.join("dna").join("dna.json")));
                    r.dna_error = None;
                    // Handles read from the reference's own pixels join the guard's branding list.
                    for h in d.branding_handles() {
                        if !r.creator_branding.contains(&h) {
                            r.creator_branding.push(h);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("reference {} has no full DNA: {}", r.id, e);
                    r.dna_error = Some(e.to_string());
                }
            }
            match hash_res {
                Ok(p) => r.hash_path = Some(downloader::strip_win_prefix(&p)),
                Err(e) => tracing::warn!("reference {} has no frame hashes: {}", r.id, e),
            }
            r.probe = Some(probe.clone());
            r.preview = Some(preview);
            r.strip_path = strip.map(|p| downloader::strip_win_prefix(&p));
        })
        .await;

        // The reference's music and sound effects. The edit follows both by default. Not fatal either: the
        // card still works and the plan falls back to the reel's own audio.
        if probe.has_audio {
            self.update(id, |r| r.stage_detail = Some("Finding the music and sound effects".into())).await;
            let rec = self.get(id).await.context("reference vanished")?;
            let facts = ReferenceFacts { music_track: rec.music_track.clone(), music_artist: rec.music_artist.clone(), source_url: rec.source_url.clone() };
            let providers = audio_id::default_providers();
            let work = dir.join("audio");
            let run = tokio::time::timeout(
                AUDIO_ID_TIMEOUT,
                audio_id::resolve_reference_audio(&self.project_root, &work, &video_path, &facts, &providers, &audio_id::YtDlpFetcher),
            )
            .await;
            let outcome = match run {
                Ok(Ok(a)) => {
                    let path = work.join("reference_audio.json");
                    let saved = serde_json::to_string_pretty(&a).ok().map(|j| std::fs::write(&path, j).is_ok()).unwrap_or(false);
                    Ok((a.summary(), saved.then(|| downloader::strip_win_prefix(&path))))
                }
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(_) => Err("finding the music took too long".to_string()),
            };
            self.update(id, |r| match outcome {
                Ok((summary, path)) => {
                    r.audio = Some(summary);
                    r.audio_path = path;
                    r.audio_error = None;
                }
                Err(e) => {
                    tracing::warn!("reference {} has no audio analysis: {}", r.id, e);
                    r.audio_error = Some(e);
                }
            })
            .await;
        }
        self.update(id, |r| {
            r.status = ReferenceStatus::Ready;
            r.stage_detail = None;
            r.error = None;
        })
        .await;
        Ok(())
    }
}

fn aspect_label(w: u32, h: u32) -> String {
    if w == 0 || h == 0 {
        return "unknown".into();
    }
    let ratio = w as f64 / h as f64;
    for (label, target) in [
        ("9:16", 9.0 / 16.0),
        ("16:9", 16.0 / 9.0),
        ("1:1", 1.0),
        ("4:5", 4.0 / 5.0),
        ("3:4", 3.0 / 4.0),
        ("4:3", 4.0 / 3.0),
    ] {
        if (ratio - target).abs() < 0.02 {
            return label.to_string();
        }
    }
    fn gcd(a: u32, b: u32) -> u32 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let g = gcd(w, h).max(1);
    format!("{}:{}", w / g, h / g)
}

fn median(sorted: &[f64]) -> f64 {
    match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
    }
}

/// Coarse DNA from the existing analyzers. Pure, so the numbers are unit-tested.
pub fn build_preview(probe: &VideoProbe, shots: &[ShotSegment], audio: Option<&AudioAnalysis>) -> DnaPreview {
    let duration = probe.duration_sec.max(0.001);
    let lengths: Vec<f64> = shots.iter().map(|s| (s.end_sec - s.start_sec).max(0.0)).collect();
    let mut sorted = lengths.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mean = if lengths.is_empty() { 0.0 } else { lengths.iter().sum::<f64>() / lengths.len() as f64 };
    let max_motion = shots.iter().map(|s| s.avg_motion).fold(0.0f64, f64::max);

    DnaPreview {
        dna_version: PREVIEW_VERSION.to_string(),
        duration_sec: probe.duration_sec,
        fps: probe.fps,
        width: probe.width,
        height: probe.height,
        aspect: aspect_label(probe.width, probe.height),
        shot_count: shots.len(),
        cuts_per_sec: shots.len().saturating_sub(1) as f64 / duration,
        mean_shot_sec: mean,
        median_shot_sec: median(&sorted),
        shortest_shot_sec: sorted.first().copied().unwrap_or(0.0),
        longest_shot_sec: sorted.last().copied().unwrap_or(0.0),
        shots: shots
            .iter()
            .map(|s| PreviewShot {
                start_sec: s.start_sec,
                end_sec: s.end_sec,
                motion: s.motion_type.clone(),
                energy: if max_motion > 0.0 { (s.avg_motion / max_motion).clamp(0.0, 1.0) } else { 0.0 },
            })
            .collect(),
        letterboxed: shots.iter().any(|s| s.framing.starts_with("letterbox")),
        has_audio: probe.has_audio,
        bpm: audio.filter(|a| a.bpm > 0.0).map(|a| (a.bpm * 10.0).round() / 10.0),
        beat_count: audio.map(|a| a.beats_sec.len()).unwrap_or(0),
    }
}

/// One JPEG with evenly spaced frames side by side, for the card header.
async fn make_strip(video: &Path, duration_sec: f64, out: &Path) -> Option<PathBuf> {
    let fps = STRIP_FRAMES as f64 / duration_sec.max(1.0);
    let filter = format!("fps={:.5},scale=-2:200,tile={}x1", fps, STRIP_FRAMES);
    let ok = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(video)
        .args(["-vf", &filter, "-frames:v", "1", "-q:v", "4"])
        .arg(out)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    (ok && out.exists()).then(|| out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(w: u32, h: u32, dur: f64) -> VideoProbe {
        VideoProbe {
            path: "/tmp/ref.mp4".into(),
            filename: "ref.mp4".into(),
            width: w,
            height: h,
            fps: 30.0,
            duration_sec: dur,
            has_audio: true,
            sample_rate: 48000,
            audio_channels: 2,
            codec: "h264".into(),
        }
    }

    fn shot(i: usize, a: f64, b: f64, motion: f64, framing: &str) -> ShotSegment {
        ShotSegment {
            index: i,
            start_sec: a,
            end_sec: b,
            duration_sec: b - a,
            motion_type: "static".into(),
            avg_motion: motion,
            framing: framing.into(),
            keyframe_path: None,
            description: None,
        }
    }

    #[test]
    fn preview_reports_cut_density_and_shot_lengths() {
        let shots = vec![
            shot(0, 0.0, 1.0, 2.0, "full_9x16"),
            shot(1, 1.0, 1.5, 8.0, "full_9x16"),
            shot(2, 1.5, 4.0, 4.0, "full_9x16"),
            shot(3, 4.0, 8.0, 0.0, "full_9x16"),
        ];
        let audio = AudioAnalysis {
            bpm: 127.96,
            beats_sec: vec![0.0, 0.5, 1.0],
            strong_onsets_sec: vec![],
            speech_segments: vec![],
            silence_segments: vec![],
            duration_sec: 8.0,
        };
        let p = build_preview(&probe(1080, 1920, 8.0), &shots, Some(&audio));
        assert_eq!(p.dna_version, PREVIEW_VERSION);
        assert_eq!(p.aspect, "9:16");
        assert_eq!(p.shot_count, 4);
        assert!((p.cuts_per_sec - 3.0 / 8.0).abs() < 1e-9);
        assert!((p.mean_shot_sec - 2.0).abs() < 1e-9);
        assert!((p.median_shot_sec - 1.75).abs() < 1e-9);
        assert!((p.shortest_shot_sec - 0.5).abs() < 1e-9);
        assert!((p.longest_shot_sec - 4.0).abs() < 1e-9);
        assert_eq!(p.bpm, Some(128.0));
        assert_eq!(p.beat_count, 3);
        assert!(!p.letterboxed);
        assert!((p.shots[1].energy - 1.0).abs() < 1e-9);
        assert_eq!(p.shots[3].energy, 0.0);
    }

    #[test]
    fn preview_handles_an_empty_shot_list_and_letterbox_flags() {
        let p = build_preview(&probe(1920, 1080, 10.0), &[], None);
        assert_eq!(p.aspect, "16:9");
        assert_eq!(p.shot_count, 0);
        assert_eq!(p.cuts_per_sec, 0.0);
        assert_eq!(p.bpm, None);

        let boxed = build_preview(&probe(1080, 1920, 4.0), &[shot(0, 0.0, 4.0, 1.0, "letterbox_16x9")], None);
        assert!(boxed.letterboxed);
    }

    #[test]
    fn aspect_labels_reduce_unusual_sizes() {
        assert_eq!(aspect_label(1080, 1350), "4:5");
        assert_eq!(aspect_label(1000, 1000), "1:1");
        assert_eq!(aspect_label(1280, 544), "40:17");
        assert_eq!(aspect_label(0, 0), "unknown");
    }

    #[tokio::test]
    async fn create_rejects_bad_input() {
        let dir = crate::pipeline::originality::tests::scratch_dir("ref-input");
        let store = ReferenceStore::load(&dir);
        let none = CreateReferenceRequest { url: None, path: None, creator_handle: None };
        assert!(store.create(none).await.is_err());
        let both = CreateReferenceRequest {
            url: Some("https://example.com/v".into()),
            path: Some("/tmp/x.mp4".into()),
            creator_handle: None,
        };
        assert!(store.create(both).await.is_err());
        let bad_url = CreateReferenceRequest { url: Some("ftp://example.com/v".into()), path: None, creator_handle: None };
        assert!(store.create(bad_url).await.is_err());
        let missing = CreateReferenceRequest { url: None, path: Some("/definitely/not/here.mp4".into()), creator_handle: None };
        assert!(store.create(missing).await.is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_record_builds_a_guard_with_path_url_and_branding() {
        let dir = crate::pipeline::originality::tests::scratch_dir("ref-guard");
        let file = dir.join("ref.mp4");
        std::fs::write(&file, b"reference bytes").unwrap();
        let rec = ReferenceRecord {
            id: "abc12345".into(),
            created_at: Utc::now(),
            status: ReferenceStatus::Ready,
            stage_detail: None,
            source_url: Some("https://youtu.be/RefVideo001".into()),
            path: Some(file.to_string_lossy().to_string()),
            title: None,
            creator_branding: vec!["@RefCreator".into()],
            probe: None,
            preview: None,
            strip_path: None,
            dna_path: None,
            dna: None,
            dna_error: None,
            hash_path: None,
            music_track: None,
            music_artist: None,
            audio: None,
            audio_path: None,
            audio_error: None,
            error: None,
        };
        let guard = rec.guard(false);
        assert!(guard.check_source_path("clip", &file).is_err());
        assert!(guard.check_source_url("clip", "https://www.youtube.com/watch?v=RefVideo001").is_err());
        assert!(guard.check_text("caption", "via @refcreator").is_err());
        assert!(guard.check_text("caption", "my own words").is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// End to end on a synthetic reference: three flat colour scenes with hard cuts at 1s and 2.5s.
    /// Skipped when ffmpeg is not installed.
    #[tokio::test]
    async fn analyzes_a_synthetic_local_reference() {
        let ffmpeg_ok = Command::new("ffmpeg").arg("-version").output().await.map(|o| o.status.success()).unwrap_or(false);
        if !ffmpeg_ok {
            eprintln!("ffmpeg missing, skipping");
            return;
        }
        let dir = crate::pipeline::originality::tests::scratch_dir("ref-e2e");
        let video = dir.join("synthetic.mp4");
        let made = Command::new("ffmpeg")
            .args(["-y", "-v", "error"])
            .args(["-f", "lavfi", "-i", "color=c=red:s=270x480:r=30:d=1.0"])
            .args(["-f", "lavfi", "-i", "color=c=green:s=270x480:r=30:d=1.5"])
            .args(["-f", "lavfi", "-i", "color=c=blue:s=270x480:r=30:d=1.5"])
            .args(["-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]", "-map", "[v]"])
            .args(["-pix_fmt", "yuv420p"])
            .arg(&video)
            .output()
            .await
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));

        let store = ReferenceStore::load(&dir);
        let rec = store
            .create(CreateReferenceRequest {
                url: None,
                path: Some(video.to_string_lossy().to_string()),
                creator_handle: Some("@someone_else".into()),
            })
            .await
            .unwrap();
        let mut done = None;
        for _ in 0..120 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let cur = store.get(&rec.id).await.unwrap();
            if cur.status.is_terminal() {
                done = Some(cur);
                break;
            }
        }
        let done = done.expect("analysis finished in time");
        assert_eq!(done.status, ReferenceStatus::Ready, "error: {:?}", done.error);
        let preview = done.preview.unwrap();
        assert_eq!(preview.shot_count, 3, "cuts at 1.0s and 2.5s");
        assert_eq!(preview.aspect, "9:16");
        assert!(!preview.has_audio);
        assert!(done.strip_path.is_some());
        assert_eq!(done.creator_branding, vec!["@someone_else".to_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }
}
