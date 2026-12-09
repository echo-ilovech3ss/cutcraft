use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Core intermediate representation for any edit/timeline.
/// Small LLMs and drop-in skills target THIS strict JSON schema—never raw XML.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineIR {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub ntsc: bool,
    pub sample_rate: u32,
    pub duration_sec: f64,
    pub assets: Vec<MediaAsset>,
    pub video_tracks: Vec<Track>,
    pub audio_tracks: Vec<Track>,
    pub captions: Vec<CaptionCue>,
    pub markers: Vec<TimelineMarker>,
    #[serde(default)]
    pub metadata: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: String,
    pub name: String,
    pub path: String,
    pub media_type: MediaType,
    pub duration_sec: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    pub sample_rate: u32,
    pub audio_channels: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaType {
    Video,
    Audio,
    Image,
    Placeholder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub index: usize,
    pub name: String,
    pub clips: Vec<ClipItem>,
    #[serde(default)]
    pub transitions: Vec<TransitionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: String,
    pub name: String,
    pub asset_id: String,
    /// Timeline start/end in seconds
    pub start_sec: f64,
    pub end_sec: f64,
    /// Source media in/out in seconds
    pub source_in_sec: f64,
    pub source_out_sec: f64,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default)]
    pub motion: Option<MotionTransform>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub volume_db: Option<f64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub linked_clip_id: Option<String>,
}

fn default_speed() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotionTransform {
    /// Static scale percentage (100.0 = native)
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// FCP7 relative center offset (0.0, 0.0 = frame center)
    #[serde(default)]
    pub center_x: f64,
    #[serde(default)]
    pub center_y: f64,
    #[serde(default)]
    pub rotation: f64,
    #[serde(default)]
    pub scale_keyframes: Vec<ScalarKeyframe>,
    #[serde(default)]
    pub position_keyframes: Vec<PositionKeyframe>,
}

fn default_scale() -> f64 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScalarKeyframe {
    /// Offset in seconds relative to clip start
    pub time_sec: f64,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PositionKeyframe {
    pub time_sec: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransitionItem {
    pub kind: TransitionKind,
    pub start_sec: f64,
    pub end_sec: f64,
    pub alignment: String, // "center", "start", "end"
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    CrossDissolve,
    DipToBlack,
    WhipFlash,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptionCue {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub style: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub name: String,
    pub comment: String,
    pub time_sec: f64,
    #[serde(default = "default_marker_color")]
    pub color: String,
}

fn default_marker_color() -> String {
    "green".to_string()
}

// ============================================================
// Analysis structures produced by the pure-Rust media pipeline
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoProbe {
    pub path: String,
    pub filename: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub has_audio: bool,
    pub sample_rate: u32,
    pub audio_channels: u32,
    pub codec: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShotSegment {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
    pub motion_type: String, // "static", "zoom_in", "zoom_out", "pan", "high_energy"
    pub avg_motion: f64,
    pub framing: String,     // "full_9x16", "letterbox_4x3", "letterbox_16x9", "custom"
    pub keyframe_path: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAnalysis {
    pub bpm: f64,
    pub beats_sec: Vec<f64>,
    pub strong_onsets_sec: Vec<f64>,
    pub speech_segments: Vec<TimeInterval>,
    pub silence_segments: Vec<TimeInterval>,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeInterval {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferenceAnalysis {
    pub probe: VideoProbe,
    pub shots: Vec<ShotSegment>,
    pub audio: AudioAnalysis,
    pub captions: Vec<CaptionCue>,
}

// ============================================================
// Skills & Workflow Jobs
// ============================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillManifest {
    pub id: String,
    pub name: String,
    pub slash_command: String,
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub builtin_pipeline: Option<String>,
    #[serde(default)]
    pub entry_script: Option<String>,
    #[serde(default)]
    pub templates: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub source_dir: String,
    pub instructions_markdown: String,
    /// "skill" (default), "conductor", "specialist" or "bible". Only skills that are not
    /// specialists or the bible are entry points a user can run.
    #[serde(default = "default_skill_role")]
    pub role: String,
    /// For a conductor: the specialist skill ids it calls, in order.
    #[serde(default)]
    pub specialists: Vec<String>,
}

fn default_skill_role() -> String {
    "skill".to_string()
}

impl SkillManifest {
    /// The creative bible is knowledge for prompts, not something a user runs or lists.
    pub fn is_bible(&self) -> bool {
        self.role == "bible"
    }

    /// True when a user can run this skill from a slash command or the planner can pick it.
    /// Specialists become entry points once they have their own pipeline.
    pub fn is_entry_point(&self) -> bool {
        match self.role.as_str() {
            "bible" => false,
            "specialist" => self.builtin_pipeline.is_some(),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Waiting,
    Working,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStep {
    pub id: String,
    pub label: String,
    pub status: StepStatus,
    pub progress_pct: u8,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobExports {
    pub premiere_xml: Option<String>,
    pub after_effects_jsx: Option<String>,
    pub otio_json: Option<String>,
    pub extendscript_jsx: Option<String>,
    pub captions_srt: Option<String>,
    pub timeline_json: Option<String>,
    pub preview_video: Option<String>,
    /// Full-quality 1080x1920 render (seamless engine), produced on demand.
    #[serde(default)]
    pub final_video: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobState {
    pub id: String,
    pub skill_id: String,
    pub skill_name: String,
    pub prompt: String,
    pub model: String,
    pub status: JobStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub elapsed_sec: f64,
    pub steps: Vec<WorkflowStep>,
    pub assistant_message: String,
    pub error: Option<String>,
    pub timeline: Option<TimelineIR>,
    pub exports: Option<JobExports>,
    pub analysis_summary: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRunRequest {
    pub message: String,
    pub skill_id: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub media_urls: Vec<String>,
    #[serde(default)]
    pub local_files: Vec<String>,
    #[serde(default)]
    pub options: HashMap<String, serde_json::Value>,
}
