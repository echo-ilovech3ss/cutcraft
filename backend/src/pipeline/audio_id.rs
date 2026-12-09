//! Audio identification and the audio plan.
//!
//! The default is the reference's own sound. The edit uses the same music track as the reference reel and
//! the same sound effects. The pipeline:
//!
//! 1. Facts about the reel's music come from the source metadata (`track` and `artist` as yt-dlp reports
//!    them). An audio fingerprint service can add candidates, but only when the user turned it on.
//! 2. The most likely candidates are looked up as full tracks and downloaded.
//! 3. The Python stage (`audio_id`) finds which section of that track the reel plays and at what speed. A
//!    wrong download scores low and is rejected, so a bad search result cannot become the soundtrack.
//! 4. The same stage subtracts the aligned music from the reel, which leaves the sound effects. Each one is
//!    matched to the SFX library. An effect that matches nothing is cut out of the music-free audio and
//!    reused as heard.
//! 5. `AudioPlan` turns that into the music and effects the new edit uses.
//!
//! The track and effects change only when the user says so, by naming or linking another track.
//!
//! Reference audio is not a violation under the originality guard. Reference pixels and the creator's
//! handle still are.
//!
//! Nothing here sends a fingerprint or any user data to a service unless the user set
//! `CUTCRAFT_ACOUSTID_KEY`. The search for the full track sends only the track title and artist that the
//! reel's own page lists.

use anyhow::{Context, Result, bail};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const MATCH_TIMEOUT: Duration = Duration::from_secs(420);
const FETCH_TIMEOUT: Duration = Duration::from_secs(240);
const FINGERPRINT_TIMEOUT: Duration = Duration::from_secs(60);
/// How many search results to try per candidate before giving up on it.
const FETCH_ATTEMPTS: usize = 3;
/// Candidates below this confidence are not downloaded.
const MIN_CANDIDATE_CONFIDENCE: f32 = 0.4;
/// An effect that matched no library file is replaced by its closest library file only above this score.
const MIN_CLOSEST_SCORE: f64 = 0.35;
/// With no matching track the effect list can include drum hits, so only a clear library match is used.
const LOW_CONFIDENCE_MIN_SCORE: f64 = 0.7;

// -------------------------------------------------------------------------------------------------------
// candidates
// -------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdMethod {
    /// The reel's page or the platform lists the track.
    SourceMetadata,
    /// An audio fingerprint service matched it. Opt in only.
    Fingerprint,
    /// The user named or linked it.
    UserSupplied,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackCandidate {
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    pub method: IdMethod,
    /// 0 to 1. Metadata the platform lists is 0.9. A fingerprint hit carries the service's own score.
    pub confidence: f32,
    /// A direct link to the full track, when there is one. Otherwise a search finds it.
    #[serde(default)]
    pub url: Option<String>,
}

impl TrackCandidate {
    pub fn label(&self) -> String {
        match &self.artist {
            Some(a) => format!("{} - {}", a, self.title),
            None => self.title.clone(),
        }
    }

    fn search_query(&self) -> String {
        format!("{} audio", self.label())
    }
}

/// What is known about the reference before any audio is analysed.
#[derive(Debug, Clone, Default)]
pub struct ReferenceFacts {
    pub music_track: Option<String>,
    pub music_artist: Option<String>,
    pub source_url: Option<String>,
}

pub trait TrackProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn identify<'a>(&'a self, facts: &'a ReferenceFacts, reference_media: &'a Path) -> BoxFuture<'a, Vec<TrackCandidate>>;
}

/// Reads the track that the source page lists. No network call, no audio leaves the machine.
pub struct MetadataProvider;

impl TrackProvider for MetadataProvider {
    fn name(&self) -> &'static str {
        "source metadata"
    }

    fn identify<'a>(&'a self, facts: &'a ReferenceFacts, _media: &'a Path) -> BoxFuture<'a, Vec<TrackCandidate>> {
        Box::pin(async move {
            let clean = |s: &Option<String>| s.as_ref().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
            let Some(title) = clean(&facts.music_track) else { return Vec::new() };
            // Platforms fill the track field with placeholders when the audio is the video's own sound.
            let lower = title.to_lowercase();
            if lower == "original audio" || lower == "original sound" || lower.starts_with("original sound -") {
                return Vec::new();
            }
            vec![TrackCandidate { title, artist: clean(&facts.music_artist), method: IdMethod::SourceMetadata, confidence: 0.9, url: None }]
        })
    }
}

/// Looks the reel's audio up in AcoustID with a Chromaprint fingerprint. The fingerprint is a hash of the
/// reel's audio and is sent to api.acoustid.org, so this is created only when the user supplies a key.
pub struct AcoustIdProvider {
    pub api_key: String,
    pub fpcalc: PathBuf,
}

impl AcoustIdProvider {
    /// `Some` only when `CUTCRAFT_ACOUSTID_KEY` is set. Never created on its own.
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("CUTCRAFT_ACOUSTID_KEY").ok().filter(|k| !k.trim().is_empty())?;
        Some(Self { api_key: key, fpcalc: PathBuf::from(std::env::var("CUTCRAFT_FPCALC").unwrap_or_else(|_| "fpcalc".into())) })
    }

    async fn lookup(&self, media: &Path) -> Result<Vec<TrackCandidate>> {
        let out = tokio::time::timeout(
            FINGERPRINT_TIMEOUT,
            Command::new(&self.fpcalc).args(["-json", "-length", "120"]).arg(media).output(),
        )
        .await
        .context("fpcalc timed out")?
        .context("could not start fpcalc (install chromaprint)")?;
        if !out.status.success() {
            bail!("fpcalc failed");
        }
        let fp: Value = serde_json::from_slice(&out.stdout).context("unreadable fpcalc output")?;
        let duration = fp["duration"].as_f64().unwrap_or(0.0).round().to_string();
        let fingerprint = fp["fingerprint"].as_str().context("no fingerprint")?.to_string();
        let client = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()?;
        let resp: Value = client
            .post("https://api.acoustid.org/v2/lookup")
            .form(&[("client", self.api_key.as_str()), ("meta", "recordings"), ("duration", duration.as_str()), ("fingerprint", fingerprint.as_str())])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(parse_acoustid(&resp))
    }
}

impl TrackProvider for AcoustIdProvider {
    fn name(&self) -> &'static str {
        "acoustid fingerprint"
    }

    fn identify<'a>(&'a self, _facts: &'a ReferenceFacts, media: &'a Path) -> BoxFuture<'a, Vec<TrackCandidate>> {
        Box::pin(async move {
            match self.lookup(media).await {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("acoustid lookup failed: {e:#}");
                    Vec::new()
                }
            }
        })
    }
}

/// Turns an AcoustID lookup response into candidates, best score first.
pub fn parse_acoustid(resp: &Value) -> Vec<TrackCandidate> {
    let mut out: Vec<TrackCandidate> = Vec::new();
    for r in resp["results"].as_array().into_iter().flatten() {
        let score = r["score"].as_f64().unwrap_or(0.0) as f32;
        for rec in r["recordings"].as_array().into_iter().flatten() {
            let Some(title) = rec["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) else { continue };
            let artist = rec["artists"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", "))
                .filter(|s| !s.is_empty());
            let cand = TrackCandidate { title: title.to_string(), artist, method: IdMethod::Fingerprint, confidence: score, url: None };
            if !out.iter().any(|c| c.label().eq_ignore_ascii_case(&cand.label())) {
                out.push(cand);
            }
        }
    }
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out
}

/// Asks every provider and merges what they find, best first.
pub async fn identify(providers: &[Box<dyn TrackProvider>], facts: &ReferenceFacts, media: &Path) -> Vec<TrackCandidate> {
    let mut all: Vec<TrackCandidate> = Vec::new();
    for p in providers {
        for c in p.identify(facts, media).await {
            if let Some(existing) = all.iter_mut().find(|e| e.label().eq_ignore_ascii_case(&c.label())) {
                // two sources agreeing is worth more than either alone
                existing.confidence = (existing.confidence.max(c.confidence) + 0.05).min(0.99);
            } else {
                all.push(c);
            }
        }
    }
    all.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    all
}

/// The providers a normal run uses. The fingerprint provider is added only with a key.
pub fn default_providers() -> Vec<Box<dyn TrackProvider>> {
    let mut v: Vec<Box<dyn TrackProvider>> = vec![Box::new(MetadataProvider)];
    if let Some(a) = AcoustIdProvider::from_env() {
        v.push(Box::new(a));
    }
    v
}

// -------------------------------------------------------------------------------------------------------
// getting the full track
// -------------------------------------------------------------------------------------------------------

pub trait TrackFetcher: Send + Sync {
    /// Downloads one attempt at the full track into `out_dir` and returns the file. `nth` is 1 for the first
    /// search result, 2 for the second and so on.
    fn fetch<'a>(&'a self, cand: &'a TrackCandidate, nth: usize, out_dir: &'a Path) -> BoxFuture<'a, Result<PathBuf>>;
}

pub struct YtDlpFetcher;

impl TrackFetcher for YtDlpFetcher {
    fn fetch<'a>(&'a self, cand: &'a TrackCandidate, nth: usize, out_dir: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            tokio::fs::create_dir_all(out_dir).await?;
            let mut rd = tokio::fs::read_dir(out_dir).await?;
            while let Some(e) = rd.next_entry().await? {
                if e.file_name().to_string_lossy().starts_with("track.") {
                    let _ = tokio::fs::remove_file(e.path()).await;
                }
            }
            let template = out_dir.join("track.%(ext)s");
            let mut cmd = Command::new("yt-dlp");
            cmd.args(["-f", "bestaudio/best", "-x", "--no-warnings", "--no-progress"]);
            match &cand.url {
                Some(u) if nth == 1 => {
                    cmd.arg("--no-playlist").arg("-o").arg(&template).arg(u);
                }
                Some(_) => bail!("a direct link has one result"),
                None => {
                    cmd.arg("--playlist-items").arg(nth.to_string()).arg("-o").arg(&template);
                    cmd.arg(format!("ytsearch{}:{}", FETCH_ATTEMPTS, cand.search_query()));
                }
            }
            let out = tokio::time::timeout(FETCH_TIMEOUT, cmd.output())
                .await
                .context("downloading the track timed out")?
                .context("could not start yt-dlp")?;
            if !out.status.success() {
                bail!("yt-dlp: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("failed"));
            }
            let mut rd = tokio::fs::read_dir(out_dir).await?;
            while let Some(e) = rd.next_entry().await? {
                if e.file_name().to_string_lossy().starts_with("track.") {
                    return Ok(e.path());
                }
            }
            bail!("the download produced no file")
        })
    }
}

// -------------------------------------------------------------------------------------------------------
// the Python stage
// -------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Loudness {
    pub lufs: f64,
    #[serde(default)]
    pub true_peak_db: f64,
    #[serde(default)]
    pub range_lu: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReelAudioInfo {
    #[serde(default)]
    pub duration_sec: f64,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub loudness: Option<Loudness>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrackMatch {
    #[serde(default)]
    pub matched: bool,
    /// Where the reel's t = 0 falls in the full track.
    #[serde(default)]
    pub offset_sec: f64,
    /// Track seconds that pass per reel second.
    #[serde(default = "one")]
    pub rate: f64,
    #[serde(default)]
    pub pitch_semitones: f64,
    #[serde(default)]
    pub score: f64,
    #[serde(default)]
    pub z: f64,
    #[serde(default)]
    pub section_start: f64,
    #[serde(default)]
    pub section_end: f64,
    #[serde(default)]
    pub reason: String,
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibraryHit {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub score: f64,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub time_scale: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SfxEvent {
    /// Reel time of the audible start.
    pub t: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub strength: f64,
    #[serde(default, rename = "match")]
    pub matched: Option<LibraryHit>,
    #[serde(default)]
    pub closest: Vec<LibraryHit>,
    /// Reel time at which the whole library file starts, so its audible part lands on the same sample.
    #[serde(default)]
    pub file_t: Option<f64>,
    #[serde(default)]
    pub gain_db: Option<f64>,
    #[serde(default)]
    pub clip: Option<String>,
    #[serde(default)]
    pub clip_start: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SfxReport {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub music_gain_db: Option<f64>,
    #[serde(default)]
    pub isolated_audio: bool,
    #[serde(default)]
    pub events: Vec<SfxEvent>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioMatch {
    #[serde(default)]
    pub reference: ReelAudioInfo,
    #[serde(default)]
    pub track: Option<TrackMatch>,
    #[serde(default)]
    pub sfx: SfxReport,
    #[serde(default)]
    pub library_size: usize,
    #[serde(default)]
    pub note: Option<String>,
}

fn scripts_dir(project_root: &Path) -> PathBuf {
    project_root.join("backend").join("scripts")
}

/// Runs `audio_id_cli.py match`. `track` is the full track to look for, `clips_dir` receives effects that
/// matched no library file.
pub async fn run_match(
    project_root: &Path,
    reference_media: &Path,
    track: Option<&Path>,
    clips_dir: Option<&Path>,
    out_json: &Path,
) -> Result<AudioMatch> {
    let script = scripts_dir(project_root).join("audio_id_cli.py");
    if !script.is_file() {
        bail!("audio_id_cli.py not found");
    }
    let library = project_root.join("assets").join("sfx").join("library.json");
    let mut cmd = Command::new("python");
    cmd.arg(&script).arg("match").arg("--reference").arg(reference_media).arg("--out").arg(out_json);
    if let Some(t) = track {
        cmd.arg("--track").arg(t);
    }
    if library.is_file() {
        cmd.arg("--library").arg(&library);
    }
    if let Some(c) = clips_dir {
        cmd.arg("--clips").arg(c);
    }
    let run = tokio::time::timeout(MATCH_TIMEOUT, cmd.output())
        .await
        .context("matching the reference audio timed out")?
        .context("could not start python")?;
    if !run.status.success() {
        let err = String::from_utf8_lossy(&run.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed");
        bail!("audio match failed: {last}");
    }
    let text = tokio::fs::read_to_string(out_json).await?;
    serde_json::from_str(&text).context("unreadable audio match")
}

// -------------------------------------------------------------------------------------------------------
// resolving the reference audio
// -------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackAttempt {
    pub candidate: String,
    pub nth: usize,
    pub outcome: String,
}

/// Everything learned about the reference's sound.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceAudio {
    /// The candidate whose full track matched. `None` when nothing matched.
    #[serde(default)]
    pub identified: Option<TrackCandidate>,
    /// Every candidate that was considered, best first.
    #[serde(default)]
    pub candidates: Vec<TrackCandidate>,
    #[serde(default)]
    pub attempts: Vec<TrackAttempt>,
    /// The downloaded full track. Present only when it matched.
    #[serde(default)]
    pub track_path: Option<String>,
    pub analysis: AudioMatch,
    /// The reel's media file. Its audio is the fallback soundtrack when the full track cannot be found.
    pub reference_media: String,
}

/// The short form shown on the reference card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSummary {
    /// "Artist - Title" of the identified track, when the full track was found and matched.
    pub track: Option<String>,
    pub identified_by: Option<IdMethod>,
    pub matched: bool,
    pub offset_sec: Option<f64>,
    pub rate: Option<f64>,
    pub effects_found: usize,
    pub effects_matched: usize,
    pub confidence: String,
    /// The candidates that were tried and why none fit, when nothing matched.
    pub note: Option<String>,
}

impl ReferenceAudio {
    pub fn summary(&self) -> AudioSummary {
        let m = self.matched_track();
        let events = &self.analysis.sfx.events;
        AudioSummary {
            track: m.and(self.identified.as_ref()).map(|c| c.label()),
            identified_by: m.and(self.identified.as_ref()).map(|c| c.method),
            matched: m.is_some(),
            offset_sec: m.map(|t| t.offset_sec),
            rate: m.map(|t| t.rate),
            effects_found: events.len(),
            effects_matched: events.iter().filter(|e| e.matched.is_some()).count(),
            confidence: self.analysis.sfx.confidence.clone(),
            note: if m.is_some() {
                None
            } else if self.attempts.is_empty() {
                Some("No track was listed for this reel, so its own audio is used.".into())
            } else {
                Some(self.attempts.iter().map(|a| format!("{}: {}", a.candidate, a.outcome)).collect::<Vec<_>>().join("; "))
            },
        }
    }

    pub fn matched_track(&self) -> Option<&TrackMatch> {
        self.analysis.track.as_ref().filter(|t| t.matched && self.track_path.is_some())
    }
}

/// Finds the full track for the reference and analyses the reel against it.
///
/// With no candidate, or when no candidate's download matches the reel, the reel is still analysed on its own
/// so its sound effects are reported (marked low confidence).
pub async fn resolve_reference_audio(
    project_root: &Path,
    work_dir: &Path,
    reference_media: &Path,
    facts: &ReferenceFacts,
    providers: &[Box<dyn TrackProvider>],
    fetcher: &dyn TrackFetcher,
) -> Result<ReferenceAudio> {
    tokio::fs::create_dir_all(work_dir).await?;
    let candidates = identify(providers, facts, reference_media).await;
    let mut attempts: Vec<TrackAttempt> = Vec::new();
    let clips = work_dir.join("sfx_clips");
    let out_json = work_dir.join("audio_match.json");

    for cand in candidates.iter().filter(|c| c.confidence >= MIN_CANDIDATE_CONFIDENCE).take(2) {
        let tries = if cand.url.is_some() { 1 } else { FETCH_ATTEMPTS };
        for nth in 1..=tries {
            let dir = work_dir.join("track");
            let path = match fetcher.fetch(cand, nth, &dir).await {
                Ok(p) => p,
                Err(e) => {
                    attempts.push(TrackAttempt { candidate: cand.label(), nth, outcome: format!("download failed: {e:#}") });
                    continue;
                }
            };
            match run_match(project_root, reference_media, Some(&path), Some(&clips), &out_json).await {
                Ok(m) if m.track.as_ref().is_some_and(|t| t.matched) => {
                    attempts.push(TrackAttempt { candidate: cand.label(), nth, outcome: "matched".into() });
                    return Ok(ReferenceAudio {
                        identified: Some(cand.clone()),
                        candidates: candidates.clone(),
                        attempts,
                        track_path: Some(path.to_string_lossy().to_string()),
                        analysis: m,
                        reference_media: reference_media.to_string_lossy().to_string(),
                    });
                }
                Ok(m) => {
                    let why = m.track.as_ref().map(|t| t.reason.clone()).unwrap_or_default();
                    attempts.push(TrackAttempt { candidate: cand.label(), nth, outcome: format!("not the reel's track: {why}") });
                }
                Err(e) => attempts.push(TrackAttempt { candidate: cand.label(), nth, outcome: format!("analysis failed: {e:#}") }),
            }
        }
    }
    let analysis = run_match(project_root, reference_media, None, None, &out_json).await?;
    Ok(ReferenceAudio {
        identified: None,
        candidates,
        attempts,
        track_path: None,
        analysis,
        reference_media: reference_media.to_string_lossy().to_string(),
    })
}

// -------------------------------------------------------------------------------------------------------
// the plan
// -------------------------------------------------------------------------------------------------------

/// What the user asked for. The default asks for nothing, which means the reference's own sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioRequest {
    pub music: MusicRequest,
    pub effects: EffectsRequest,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum MusicRequest {
    /// The same track as the reference.
    #[default]
    SameAsReference,
    /// The user supplied another track, as a local file.
    Track { path: String, title: Option<String>, start_sec: f64 },
    /// The user asked for no music.
    Silent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EffectsRequest {
    #[default]
    SameAsReference,
    None,
}

impl AudioRequest {
    /// Reads the request options the chat runner already passes: `music_path`, `music_mode` ("none" mutes the
    /// bed) and `sfx_mode` ("none" drops the effects). A downloaded `music_url` arrives here as `music_path`.
    pub fn from_options(opts: &Value) -> Self {
        let music = if let Some(p) = opts.get("music_path").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            MusicRequest::Track {
                path: p.to_string(),
                title: opts.get("music_title").and_then(|v| v.as_str()).map(str::to_string),
                start_sec: opts.get("music_start_sec").and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0),
            }
        } else if opts.get("music_mode").and_then(|v| v.as_str()) == Some("none") {
            MusicRequest::Silent
        } else {
            MusicRequest::SameAsReference
        };
        let effects = if opts.get("sfx_mode").and_then(|v| v.as_str()) == Some("none") { EffectsRequest::None } else { EffectsRequest::SameAsReference };
        Self { music, effects }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicSource {
    /// The full track the reference uses, from the same section.
    ReferenceTrack,
    /// The reel's own audio, because the full track was not found. It already contains the effects.
    ReferenceAudio,
    /// A track the user supplied.
    UserTrack,
    /// No music.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MusicPlan {
    pub source: MusicSource,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// Where in the file the soundtrack starts.
    pub start_sec: f64,
    /// Track seconds per output second.
    pub rate: f64,
    pub pitch_semitones: f64,
    /// How loud the reference mixed the music against the full track's own level, in dB.
    #[serde(default)]
    pub gain_db: Option<f64>,
    /// The soundtrack already has the reference's sound effects in it, so none are added.
    pub includes_effects: bool,
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectOrigin {
    /// A file in the SFX library that matched.
    Library,
    /// Cut out of the reel's music-free audio, so it is the exact sound the reference used.
    Extracted,
    /// A library file that scored below a match but is the nearest sound.
    Closest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectPlan {
    /// Reference time at which the file starts.
    pub t_sec: f64,
    pub file: String,
    /// Where in the file playback starts. Non-zero only for extracted clips that begin before the effect.
    pub source_in_sec: f64,
    pub kind: String,
    pub origin: EffectOrigin,
    pub gain_db: f64,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioPlan {
    pub music: MusicPlan,
    pub effects: Vec<EffectPlan>,
    pub notes: Vec<String>,
}

impl AudioPlan {
    /// Builds the plan. `reference` is `None` when the reference has not been analysed.
    pub fn build(reference: Option<&ReferenceAudio>, request: &AudioRequest) -> Self {
        let mut notes: Vec<String> = Vec::new();
        let music = Self::music_plan(reference, &request.music, &mut notes);
        let effects = if request.effects == EffectsRequest::None || music.includes_effects {
            if music.includes_effects && request.effects != EffectsRequest::None {
                notes.push("The reference's sound effects are already in its audio, so none are added on top.".into());
            }
            Vec::new()
        } else {
            Self::effect_plans(reference, &mut notes)
        };
        Self { music, effects, notes }
    }

    fn music_plan(reference: Option<&ReferenceAudio>, req: &MusicRequest, notes: &mut Vec<String>) -> MusicPlan {
        match req {
            MusicRequest::Silent => MusicPlan {
                source: MusicSource::None,
                path: None,
                title: None,
                start_sec: 0.0,
                rate: 1.0,
                pitch_semitones: 0.0,
                gain_db: None,
                includes_effects: false,
                confidence: 1.0,
                reason: "You asked for no music.".into(),
            },
            MusicRequest::Track { path, title, start_sec } => MusicPlan {
                source: MusicSource::UserTrack,
                path: Some(path.clone()),
                title: title.clone(),
                start_sec: *start_sec,
                rate: 1.0,
                pitch_semitones: 0.0,
                gain_db: None,
                includes_effects: false,
                confidence: 1.0,
                reason: "You chose this track instead of the reference's.".into(),
            },
            MusicRequest::SameAsReference => {
                let Some(r) = reference else {
                    notes.push("The reference audio has not been analysed yet.".into());
                    return MusicPlan {
                        source: MusicSource::None,
                        path: None,
                        title: None,
                        start_sec: 0.0,
                        rate: 1.0,
                        pitch_semitones: 0.0,
                        gain_db: None,
                        includes_effects: false,
                        confidence: 0.0,
                        reason: "No reference audio to follow.".into(),
                    };
                };
                if let (Some(m), Some(path)) = (r.matched_track(), r.track_path.as_ref()) {
                    let who = r.identified.as_ref().map(|c| c.label());
                    return MusicPlan {
                        source: MusicSource::ReferenceTrack,
                        path: Some(path.clone()),
                        title: who.clone(),
                        start_sec: m.offset_sec.max(0.0),
                        rate: m.rate,
                        pitch_semitones: m.pitch_semitones,
                        gain_db: r.analysis.sfx.music_gain_db,
                        includes_effects: false,
                        confidence: r.identified.as_ref().map(|c| c.confidence).unwrap_or(0.5).min(0.99),
                        reason: format!(
                            "Same track as the reference{}, from the same section ({:.1} s in).",
                            who.map(|w| format!(": {w}")).unwrap_or_default(),
                            m.offset_sec
                        ),
                    };
                }
                if r.analysis.reference.has_audio {
                    for a in &r.attempts {
                        notes.push(format!("Tried {}: {}", a.candidate, a.outcome));
                    }
                    notes.push("The full track was not found, so the reference's own audio is the soundtrack.".into());
                    return MusicPlan {
                        source: MusicSource::ReferenceAudio,
                        path: Some(r.reference_media.clone()),
                        title: None,
                        start_sec: 0.0,
                        rate: 1.0,
                        pitch_semitones: 0.0,
                        gain_db: None,
                        includes_effects: true,
                        confidence: 0.5,
                        reason: "The full track was not found. The reference's own audio carries the same music.".into(),
                    };
                }
                notes.push("The reference has no audio.".into());
                MusicPlan {
                    source: MusicSource::None,
                    path: None,
                    title: None,
                    start_sec: 0.0,
                    rate: 1.0,
                    pitch_semitones: 0.0,
                    gain_db: None,
                    includes_effects: false,
                    confidence: 0.0,
                    reason: "The reference has no audio.".into(),
                }
            }
        }
    }

    fn effect_plans(reference: Option<&ReferenceAudio>, notes: &mut Vec<String>) -> Vec<EffectPlan> {
        let Some(r) = reference else { return Vec::new() };
        let sfx = &r.analysis.sfx;
        if sfx.confidence == "low" && !sfx.events.is_empty() {
            notes.push("No matching track, so the effect list may include drum hits. Only clear library matches are used.".into());
        }
        let mut out = Vec::new();
        for ev in &sfx.events {
            if let Some(hit) = &ev.matched {
                if sfx.confidence == "low" && hit.score < LOW_CONFIDENCE_MIN_SCORE {
                    continue;
                }
                let Some(file) = hit.file.clone() else { continue };
                out.push(EffectPlan {
                    t_sec: ev.file_t.unwrap_or(ev.t),
                    file,
                    source_in_sec: 0.0,
                    kind: hit.kind.clone(),
                    origin: EffectOrigin::Library,
                    gain_db: ev.gain_db.unwrap_or(0.0),
                    score: hit.score,
                });
            } else if sfx.confidence != "low" {
                if let Some(clip) = &ev.clip {
                    let start = ev.clip_start.unwrap_or(ev.t);
                    out.push(EffectPlan {
                        t_sec: start,
                        file: clip.clone(),
                        source_in_sec: 0.0,
                        kind: "extracted".into(),
                        origin: EffectOrigin::Extracted,
                        gain_db: 0.0,
                        score: 1.0,
                    });
                } else if let Some(near) = ev.closest.iter().find(|c| c.score >= MIN_CLOSEST_SCORE && c.file.is_some()) {
                    out.push(EffectPlan {
                        t_sec: ev.t,
                        file: near.file.clone().unwrap_or_default(),
                        source_in_sec: 0.0,
                        kind: near.kind.clone(),
                        origin: EffectOrigin::Closest,
                        gain_db: ev.gain_db.unwrap_or(0.0),
                        score: near.score,
                    });
                } else {
                    notes.push(format!("No file for the effect at {:.2} s.", ev.t));
                }
            }
        }
        out
    }
}

impl MusicPlan {
    /// The ffmpeg filters that turn the full track into the soundtrack for an output of `duration_sec`.
    /// A reel that sped the track up by resampling moved the pitch with the tempo. A reel that kept the pitch
    /// stretched only the tempo.
    pub fn ffmpeg_filters(&self, sample_rate: u32, duration_sec: f64) -> Vec<String> {
        let mut f = Vec::new();
        if matches!(self.source, MusicSource::ReferenceTrack | MusicSource::UserTrack) {
            f.push(format!("atrim=start={:.4}:duration={:.4}", self.start_sec, duration_sec * self.rate));
            f.push("asetpts=PTS-STARTPTS".into());
        }
        if (self.rate - 1.0).abs() > 0.003 {
            if self.pitch_semitones.abs() > 0.1 {
                f.push(format!("asetrate={:.1}", sample_rate as f64 * self.rate));
                f.push(format!("aresample={sample_rate}"));
            } else {
                // atempo accepts 0.5 to 2.0 per stage
                let mut r = self.rate;
                while r > 2.0 {
                    f.push("atempo=2.0".into());
                    r /= 2.0;
                }
                while r < 0.5 {
                    f.push("atempo=0.5".into());
                    r /= 0.5;
                }
                f.push(format!("atempo={r:.5}"));
            }
        }
        if let Some(g) = self.gain_db.filter(|g| g.abs() > 0.3) {
            f.push(format!("volume={g:.2}dB"));
        }
        f
    }
}

// -------------------------------------------------------------------------------------------------------
// tests
// -------------------------------------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts(track: Option<&str>, artist: Option<&str>) -> ReferenceFacts {
        ReferenceFacts { music_track: track.map(String::from), music_artist: artist.map(String::from), source_url: None }
    }

    #[tokio::test]
    async fn metadata_names_the_track_the_platform_lists() {
        let c = MetadataProvider.identify(&facts(Some(" Sicko Mode "), Some("Travis Scott")), Path::new("x.mp4")).await;
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].label(), "Travis Scott - Sicko Mode");
        assert_eq!(c[0].method, IdMethod::SourceMetadata);
    }

    #[tokio::test]
    async fn placeholder_and_blank_tracks_are_not_candidates() {
        for t in ["", "  ", "Original audio", "original sound - someone"] {
            let c = MetadataProvider.identify(&facts(Some(t), None), Path::new("x.mp4")).await;
            assert!(c.is_empty(), "{t:?}");
        }
        assert!(MetadataProvider.identify(&facts(None, Some("a")), Path::new("x.mp4")).await.is_empty());
    }

    #[test]
    fn acoustid_response_is_parsed_best_first_without_duplicates() {
        let resp = json!({"status": "ok", "results": [
            {"id": "a", "score": 0.62, "recordings": [{"title": "Other", "artists": [{"name": "Z"}]}]},
            {"id": "b", "score": 0.97, "recordings": [
                {"title": "Blinding Lights", "artists": [{"name": "The Weeknd"}]},
                {"title": "blinding lights", "artists": [{"name": "the weeknd"}]},
                {"title": ""}]}]});
        let c = parse_acoustid(&resp);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].label(), "The Weeknd - Blinding Lights");
        assert!((c[0].confidence - 0.97).abs() < 1e-6);
        assert_eq!(c[0].method, IdMethod::Fingerprint);
        assert!(parse_acoustid(&json!({"status": "error"})).is_empty());
    }

    struct Fixed(Vec<TrackCandidate>);
    impl TrackProvider for Fixed {
        fn name(&self) -> &'static str {
            "fixed"
        }
        fn identify<'a>(&'a self, _f: &'a ReferenceFacts, _m: &'a Path) -> BoxFuture<'a, Vec<TrackCandidate>> {
            let v = self.0.clone();
            Box::pin(async move { v })
        }
    }

    fn cand(title: &str, artist: &str, method: IdMethod, conf: f32) -> TrackCandidate {
        TrackCandidate { title: title.into(), artist: Some(artist.into()), method, confidence: conf, url: None }
    }

    #[tokio::test]
    async fn two_providers_that_agree_raise_confidence_and_the_list_is_sorted() {
        let providers: Vec<Box<dyn TrackProvider>> = vec![
            Box::new(Fixed(vec![cand("Song", "A", IdMethod::SourceMetadata, 0.9), cand("Other", "B", IdMethod::SourceMetadata, 0.5)])),
            Box::new(Fixed(vec![cand("song", "a", IdMethod::Fingerprint, 0.8)])),
        ];
        let c = identify(&providers, &ReferenceFacts::default(), Path::new("x")).await;
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].title, "Song");
        assert!(c[0].confidence > 0.9);
        assert!(c[0].confidence <= 0.99);
    }

    #[test]
    fn the_fingerprint_provider_exists_only_with_a_key() {
        // The key is read from the environment. In this test process it is not set.
        if std::env::var("CUTCRAFT_ACOUSTID_KEY").is_err() {
            assert!(AcoustIdProvider::from_env().is_none());
            assert_eq!(default_providers().len(), 1);
        }
    }

    // ---- plan -------------------------------------------------------------------------------------------

    fn track_match(matched: bool) -> TrackMatch {
        TrackMatch { matched, offset_sec: 23.4, rate: 1.0, pitch_semitones: 0.0, score: 0.97, z: 11.0, section_start: 23.4, section_end: 38.4, reason: String::new() }
    }

    fn event(t: f64, id: Option<&str>, clip: Option<&str>, closest: Vec<(&str, f64)>) -> SfxEvent {
        SfxEvent {
            t,
            end: t + 0.4,
            strength: 1.0,
            matched: id.map(|i| LibraryHit { id: i.into(), kind: i.split('_').next().unwrap().into(), score: 0.9, file: Some(format!("/lib/{i}.wav")), time_scale: None }),
            closest: closest.into_iter().map(|(i, s)| LibraryHit { id: i.into(), kind: "x".into(), score: s, file: Some(format!("/lib/{i}.wav")), time_scale: None }).collect(),
            file_t: id.map(|_| t - 0.02),
            gain_db: Some(-4.0),
            clip: clip.map(String::from),
            clip_start: clip.map(|_| t - 0.02),
        }
    }

    fn reference(matched: bool, track: bool, events: Vec<SfxEvent>, confidence: &str) -> ReferenceAudio {
        ReferenceAudio {
            identified: matched.then(|| cand("Song", "Artist", IdMethod::SourceMetadata, 0.9)),
            candidates: vec![],
            attempts: vec![TrackAttempt { candidate: "Artist - Song".into(), nth: 1, outcome: "not the reel's track: weak match".into() }],
            track_path: (matched && track).then(|| "/data/track.m4a".to_string()),
            analysis: AudioMatch {
                reference: ReelAudioInfo { duration_sec: 15.0, has_audio: true, loudness: None },
                track: Some(track_match(matched)),
                sfx: SfxReport { source: "track".into(), confidence: confidence.into(), music_gain_db: Some(-1.9), isolated_audio: true, events, note: None },
                library_size: 6,
                note: None,
            },
            reference_media: "/data/ref.mp4".into(),
        }
    }

    #[test]
    fn default_plan_is_the_reference_track_from_the_same_section() {
        let r = reference(true, true, vec![], "high");
        let p = AudioPlan::build(Some(&r), &AudioRequest::default());
        assert_eq!(p.music.source, MusicSource::ReferenceTrack);
        assert_eq!(p.music.path.as_deref(), Some("/data/track.m4a"));
        assert!((p.music.start_sec - 23.4).abs() < 1e-9);
        assert_eq!(p.music.title.as_deref(), Some("Artist - Song"));
        assert!(!p.music.includes_effects);
        assert!(p.music.reason.contains("Same track"));
    }

    #[test]
    fn a_user_track_replaces_the_music_and_keeps_the_reference_effects() {
        let r = reference(true, true, vec![event(1.2, Some("whoosh_up"), None, vec![])], "high");
        let req = AudioRequest::from_options(&json!({"music_path": "/me/other.mp3", "music_title": "Mine", "music_start_sec": 12.0}));
        let p = AudioPlan::build(Some(&r), &req);
        assert_eq!(p.music.source, MusicSource::UserTrack);
        assert_eq!(p.music.path.as_deref(), Some("/me/other.mp3"));
        assert_eq!(p.music.start_sec, 12.0);
        assert_eq!(p.effects.len(), 1, "the effects stay the reference's");
    }

    #[test]
    fn the_default_never_swaps_the_track_on_its_own() {
        for opts in [json!({}), json!({"music_mode": "auto"}), json!({"music_mode": "beat"}), json!({"music_path": "  "})] {
            assert_eq!(AudioRequest::from_options(&opts).music, MusicRequest::SameAsReference, "{opts}");
        }
    }

    #[test]
    fn music_mode_none_and_sfx_mode_none_are_honoured() {
        let r = reference(true, true, vec![event(1.2, Some("whoosh_up"), None, vec![])], "high");
        let req = AudioRequest::from_options(&json!({"music_mode": "none", "sfx_mode": "none"}));
        let p = AudioPlan::build(Some(&r), &req);
        assert_eq!(p.music.source, MusicSource::None);
        assert!(p.effects.is_empty());
    }

    #[test]
    fn without_the_full_track_the_reels_own_audio_is_used_and_no_effects_are_added() {
        let r = reference(false, false, vec![event(1.2, Some("whoosh_up"), None, vec![])], "low");
        let p = AudioPlan::build(Some(&r), &AudioRequest::default());
        assert_eq!(p.music.source, MusicSource::ReferenceAudio);
        assert_eq!(p.music.path.as_deref(), Some("/data/ref.mp4"));
        assert!(p.music.includes_effects);
        assert!(p.effects.is_empty());
        assert!(p.notes.iter().any(|n| n.contains("Tried Artist - Song")));
        assert!(p.notes.iter().any(|n| n.contains("already in its audio")));
    }

    #[test]
    fn a_reference_without_audio_gives_no_music() {
        let mut r = reference(false, false, vec![], "low");
        r.analysis.reference.has_audio = false;
        let p = AudioPlan::build(Some(&r), &AudioRequest::default());
        assert_eq!(p.music.source, MusicSource::None);
    }

    #[test]
    fn an_unanalysed_reference_gives_a_note_not_a_guess() {
        let p = AudioPlan::build(None, &AudioRequest::default());
        assert_eq!(p.music.source, MusicSource::None);
        assert!(p.notes.iter().any(|n| n.contains("not been analysed")));
    }

    #[test]
    fn effects_use_library_files_then_extracted_clips_then_close_matches() {
        let events = vec![
            event(1.2, Some("whoosh_up"), None, vec![]),
            event(5.0, None, Some("/data/clips/event_01.wav"), vec![("punch_a", 0.5)]),
            event(8.1, None, None, vec![("riser_b", 0.4), ("punch_a", 0.2)]),
            event(9.9, None, None, vec![("glitch_c", 0.1)]),
        ];
        let r = reference(true, true, events, "high");
        let p = AudioPlan::build(Some(&r), &AudioRequest::default());
        assert_eq!(p.effects.len(), 3);
        assert_eq!(p.effects[0].origin, EffectOrigin::Library);
        assert!((p.effects[0].t_sec - 1.18).abs() < 1e-9, "uses the file start, not the audible start");
        assert_eq!(p.effects[1].origin, EffectOrigin::Extracted);
        assert_eq!(p.effects[1].file, "/data/clips/event_01.wav");
        assert_eq!(p.effects[2].origin, EffectOrigin::Closest);
        assert_eq!(p.effects[2].file, "/lib/riser_b.wav");
        assert!(p.notes.iter().any(|n| n.contains("9.90")), "an effect with no file is reported, not dropped silently");
    }

    #[test]
    fn low_confidence_effects_use_only_clear_library_matches() {
        let mut weak = event(3.0, Some("punch_a"), None, vec![]);
        weak.matched.as_mut().unwrap().score = 0.5;
        let events = vec![event(1.2, Some("whoosh_up"), None, vec![]), event(2.0, None, Some("/c/e.wav"), vec![("x", 0.9)]), weak];
        let r = reference(false, false, events, "low");
        // the reel's own audio is the soundtrack here, so effects are skipped. Force the user-track path to see them.
        let req = AudioRequest { music: MusicRequest::Track { path: "/m.mp3".into(), title: None, start_sec: 0.0 }, effects: EffectsRequest::SameAsReference };
        let p = AudioPlan::build(Some(&r), &req);
        assert_eq!(p.effects.len(), 1);
        assert_eq!(p.effects[0].origin, EffectOrigin::Library);
        assert!(p.notes.iter().any(|n| n.contains("drum hits")));
    }

    #[test]
    fn ffmpeg_filters_cut_the_same_section_and_follow_the_speed() {
        let mut m = AudioPlan::build(Some(&reference(true, true, vec![], "high")), &AudioRequest::default()).music;
        let f = m.ffmpeg_filters(48000, 15.0);
        assert_eq!(f[0], "atrim=start=23.4000:duration=15.0000");
        assert_eq!(f[1], "asetpts=PTS-STARTPTS");
        assert!(f.iter().any(|s| s.starts_with("volume=")), "the reference's music level is carried over");
        m.rate = 1.1;
        m.pitch_semitones = 1.65;
        m.gain_db = None;
        let f = m.ffmpeg_filters(48000, 10.0);
        assert_eq!(f[0], "atrim=start=23.4000:duration=11.0000");
        assert!(f.contains(&"asetrate=52800.0".to_string()));
        m.pitch_semitones = 0.0;
        m.rate = 2.6;
        let f = m.ffmpeg_filters(48000, 10.0);
        assert_eq!(f.iter().filter(|s| s.as_str() == "atempo=2.0").count(), 1);
        assert!(f.last().unwrap().starts_with("atempo=1.3"));
    }

    #[test]
    fn the_python_match_json_is_read() {
        let doc = json!({"schema": "cutcraft.audio-match/1",
            "reference": {"duration_sec": 15.0, "has_audio": true, "loudness": {"lufs": -14.2, "true_peak_db": -1.0, "range_lu": 5.0}},
            "track": {"matched": true, "offset_sec": 23.4, "rate": 1.0, "pitch_semitones": 0.0, "score": 0.99, "z": 11.7, "margin": 0.7, "section_start": 23.4, "section_end": 38.4, "reason": ""},
            "sfx": {"source": "track", "confidence": "high", "music_gain_db": -1.94, "isolated_audio": true, "events": [
                {"t": 1.22, "end": 1.64, "strength": 1.6, "match": {"id": "whoosh_up", "kind": "whoosh", "score": 0.88, "file": "/l/w.wav", "time_scale": 1.0},
                 "closest": [{"id": "whoosh_up", "kind": "whoosh", "score": 0.88, "file": "/l/w.wav"}], "file_t": 1.2, "gain_db": -6.0, "sample_fit": 1.0}]},
            "library_size": 6});
        let m: AudioMatch = serde_json::from_value(doc).unwrap();
        assert!(m.track.as_ref().unwrap().matched);
        assert_eq!(m.sfx.events[0].matched.as_ref().unwrap().id, "whoosh_up");
        assert_eq!(m.sfx.events[0].file_t, Some(1.2));
        assert_eq!(m.reference.loudness.as_ref().unwrap().lufs, -14.2);
        // an analysis of a silent reference has fewer fields
        let silent: AudioMatch = serde_json::from_value(json!({"reference": {"has_audio": false}, "track": null, "sfx": {"source": "none", "events": []}})).unwrap();
        assert!(!silent.reference.has_audio && silent.sfx.events.is_empty());
    }

    // ---- orchestration with a stand-in fetcher ----------------------------------------------------------

    struct NoDownloads;
    impl TrackFetcher for NoDownloads {
        fn fetch<'a>(&'a self, _c: &'a TrackCandidate, _n: usize, _d: &'a Path) -> BoxFuture<'a, Result<PathBuf>> {
            Box::pin(async { bail!("offline") })
        }
    }

    #[tokio::test]
    async fn a_failed_download_is_recorded_and_the_reel_is_still_analysed_on_its_own() {
        // The analysis step needs the python scripts and audio libraries, so it only runs when they are present.
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let tmp = std::env::temp_dir().join(format!("cutcraft-audio-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let reel = tmp.join("reel.wav");
        let made = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=330:duration=3"])
            .arg(&reel)
            .status();
        if !made.map(|s| s.success()).unwrap_or(false) || std::process::Command::new("python").arg("-c").arg("import numpy, scipy, soundfile").status().map(|s| !s.success()).unwrap_or(true) {
            eprintln!("skipped: ffmpeg or the python audio packages are missing");
            return;
        }
        let providers: Vec<Box<dyn TrackProvider>> = vec![Box::new(MetadataProvider)];
        let got = resolve_reference_audio(&root, &tmp.join("work"), &reel, &facts(Some("Song"), Some("Artist")), &providers, &NoDownloads).await.unwrap();
        assert!(got.identified.is_none() && got.track_path.is_none());
        assert_eq!(got.candidates.len(), 1);
        assert_eq!(got.attempts.len(), FETCH_ATTEMPTS);
        assert!(got.attempts[0].outcome.starts_with("download failed"));
        assert!(got.analysis.track.is_none());
        assert_eq!(got.analysis.sfx.confidence, "low");
        let p = AudioPlan::build(Some(&got), &AudioRequest::default());
        assert_eq!(p.music.source, MusicSource::ReferenceAudio);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
