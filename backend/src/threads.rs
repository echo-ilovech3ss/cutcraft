use crate::models::VideoProbe;
use crate::pipeline::{downloader, edit_planner, subtitles};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub value: String,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectorQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub multi_select: bool,
    pub options: Vec<QuestionOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditBlueprint {
    pub style_id: String,
    pub style_label: String,
    pub framing: String,
    pub framing_label: String,
    pub grade_summary: String,
    pub pace_summary: String,
    pub transitions: Vec<String>,
    pub duration_sec: f64,
    pub music_mode: String,
    pub music_plan: String,
    #[serde(default)]
    pub music_url: Option<String>,
    pub dialogue_hook: bool,
    pub captions_mode: String,
    pub captions_style_label: String,
    #[serde(default)]
    pub captions_preview: Vec<String>,
    #[serde(default)]
    pub bw_post_drop: bool,
    #[serde(default)]
    pub swatch: Vec<String>,
    pub director_notes: String,
    #[serde(default)]
    pub sequence_name: Option<String>,
    #[serde(default = "default_anim_level")]
    pub animation_level: String,
    #[serde(default)]
    pub top_title: Option<String>,
    #[serde(default)]
    pub bottom_tag: Option<String>,
}

fn default_anim_level() -> String {
    "hyper".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadMessage {
    pub id: String,
    pub role: String, // "user" | "assistant"
    pub text: String,
    pub timestamp: DateTime<Utc>,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub questions: Vec<DirectorQuestion>,
    #[serde(default)]
    pub answered: bool,
    #[serde(default)]
    pub selected_answers: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub blueprint: Option<EditBlueprint>,
    #[serde(default)]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectorThread {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub local_files: Vec<String>,
    #[serde(default)]
    pub media_urls: Vec<String>,
    #[serde(default)]
    pub selected_style: Option<String>,
    #[serde(default)]
    pub music_url: Option<String>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub captions_text: Option<String>,
    #[serde(default)]
    pub music_mode: Option<String>,
    #[serde(default)]
    pub captions_mode: Option<String>,
    #[serde(default)]
    pub dialogue_hook: Option<bool>,
    #[serde(default)]
    pub bw_post_drop: Option<bool>,
    #[serde(default)]
    pub animation_level: Option<String>,
    #[serde(default)]
    pub reference_id: Option<String>,
    #[serde(default)]
    pub active_job_id: Option<String>,
    #[serde(default)]
    pub latest_blueprint: Option<EditBlueprint>,
    /// Where the brief for a reference edit stands: the answers so far and the questions already asked.
    #[serde(default)]
    pub brief_state: Option<crate::brief::BriefState>,
    #[serde(default)]
    pub messages: Vec<ThreadMessage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadMessageRequest {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub local_files: Vec<String>,
    #[serde(default)]
    pub media_urls: Vec<String>,
    #[serde(default)]
    pub style_id: Option<String>,
    #[serde(default)]
    pub music_url: Option<String>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub captions_text: Option<String>,
    #[serde(default)]
    pub answers: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub auto_build: bool,
    #[serde(default)]
    pub animation_level: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Reference video slot. An empty string clears it.
    #[serde(default)]
    pub reference_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MediaInspection {
    pub probes: Vec<VideoProbe>,
    pub has_audio_file: bool,
    pub subtitle_quotes: Vec<String>,
    pub total_duration_sec: f64,
}

#[derive(Clone)]
pub struct ThreadStore {
    dir: PathBuf,
    threads: Arc<RwLock<HashMap<String, DirectorThread>>>,
}

impl ThreadStore {
    pub fn load(project_root: &Path) -> Self {
        let dir = project_root.join("data").join("threads");
        let _ = std::fs::create_dir_all(&dir);
        let mut map = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Ok(raw) = std::fs::read_to_string(&p) {
                        if let Ok(th) = serde_json::from_str::<DirectorThread>(&raw) {
                            map.insert(th.id.clone(), th);
                        }
                    }
                }
            }
        }
        Self {
            dir,
            threads: Arc::new(RwLock::new(map)),
        }
    }

    pub async fn list(&self) -> Vec<DirectorThread> {
        let mut all: Vec<DirectorThread> = self.threads.read().await.values().cloned().collect();
        all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        all
    }

    pub async fn get(&self, id: &str) -> Option<DirectorThread> {
        self.threads.read().await.get(id).cloned()
    }

    pub async fn create(&self, title: Option<String>) -> DirectorThread {
        let now = Utc::now();
        let th = DirectorThread {
            id: Uuid::new_v4().to_string()[..8].to_string(),
            title: title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "New edit".to_string()),
            created_at: now,
            updated_at: now,
            local_files: Vec::new(),
            media_urls: Vec::new(),
            selected_style: None,
            music_url: None,
            duration_sec: None,
            captions_text: None,
            music_mode: None,
            captions_mode: None,
            dialogue_hook: None,
            bw_post_drop: None,
            animation_level: None,
            reference_id: None,
            active_job_id: None,
            latest_blueprint: None,
            brief_state: None,
            messages: Vec::new(),
        };
        self.save_thread(&th).await;
        th
    }

    pub async fn save_thread(&self, th: &DirectorThread) {
        self.threads.write().await.insert(th.id.clone(), th.clone());
        let path = self.dir.join(format!("{}.json", th.id));
        if let Ok(json) = serde_json::to_string_pretty(th) {
            let _ = tokio::fs::write(path, json).await;
        }
    }

    pub async fn delete(&self, id: &str) -> bool {
        let removed = self.threads.write().await.remove(id).is_some();
        let path = self.dir.join(format!("{}.json", id));
        let _ = tokio::fs::remove_file(path).await;
        removed
    }
}

/// Fast metadata + sidecar subtitle inspection so the Director asks smart questions
/// grounded in the actual footage and dialogue lines.
pub async fn inspect_media(local_files: &[String]) -> MediaInspection {
    let mut out = MediaInspection::default();
    let mut sub_lines = Vec::new();
    for f in local_files {
        let p = PathBuf::from(f);
        if !p.exists() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if matches!(ext.as_str(), "srt" | "vtt" | "lrc") {
            if let Ok(lines) = subtitles::parse_subtitles_file(&p) {
                sub_lines.extend(lines);
            }
            continue;
        }
        if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac" | "ogg" | "flac" | "opus") {
            out.has_audio_file = true;
            continue;
        }
        if let Ok(pr) = downloader::probe_media(&p).await {
            out.total_duration_sec += pr.duration_sec;
            out.probes.push(pr);
            for suffix in ["en.srt", "srt", "en.vtt", "vtt"] {
                let cand = p.with_extension(suffix);
                if cand.exists() {
                    if let Ok(lines) = subtitles::parse_subtitles_file(&cand) {
                        sub_lines.extend(lines);
                    }
                    break;
                }
            }
        }
    }
    let hooks = subtitles::extract_hook_quotes(&sub_lines, 5);
    out.subtitle_quotes = hooks.into_iter().map(|h| h.text).collect();
    out
}

#[allow(clippy::too_many_arguments)]
pub fn build_blueprint(
    style_id: &str,
    music_mode: &str,
    music_url: Option<&str>,
    has_audio_file: bool,
    dialogue_hook: bool,
    captions_mode: &str,
    captions_preview: Vec<String>,
    duration_sec: Option<f64>,
    bw_post_drop: bool,
    director_notes: Option<String>,
    sequence_name: Option<String>,
    animation_level: Option<&str>,
    top_title: Option<String>,
    bottom_tag: Option<String>,
) -> EditBlueprint {
    let st = edit_planner::style_by_id(style_id);
    let mut transitions: Vec<String> = st
        .pre
        .iter()
        .chain(std::iter::once(&st.drop))
        .chain(st.post.iter())
        .map(|s| s.to_string())
        .collect();
    transitions.dedup();
    transitions.truncate(6);

    let music_plan = if let Some(u) = music_url.filter(|s| !s.trim().is_empty()) {
        format!("Custom song link ({}) + drop SFX", u.chars().take(36).collect::<String>())
    } else if has_audio_file {
        "Attached audio track + beat-synced SFX".to_string()
    } else if music_mode == "original" {
        "Original clip audio only".to_string()
    } else if dialogue_hook {
        format!("Spoken dialogue intro → {} beat drop + SFX", st.label)
    } else {
        format!("Built-in {} beat bed + riser & drop SFX", st.label)
    };

    let anim_lvl = animation_level.unwrap_or("hyper").to_string();

    EditBlueprint {
        style_id: st.id.to_string(),
        style_label: st.label.to_string(),
        framing: st.framing.to_string(),
        framing_label: st.framing_label.to_string(),
        grade_summary: st.grade_summary.to_string(),
        pace_summary: st.pace_summary.to_string(),
        transitions,
        duration_sec: duration_sec.unwrap_or(st.target_sec),
        music_mode: music_mode.to_string(),
        music_plan,
        music_url: music_url.map(|s| s.to_string()),
        dialogue_hook,
        captions_mode: captions_mode.to_string(),
        captions_style_label: if captions_mode == "none" {
            "No captions — clean visual frame".to_string()
        } else {
            st.caption_style_label.to_string()
        },
        captions_preview,
        bw_post_drop,
        swatch: st.swatch.iter().map(|s| s.to_string()).collect(),
        director_notes: director_notes.unwrap_or_else(|| {
            format!(
                "{} ({}) edit: {} with {} framing and drop-anchored animated cuts.",
                st.label, anim_lvl, st.pace_summary, st.framing_label
            )
        }),
        sequence_name,
        animation_level: anim_lvl,
        top_title,
        bottom_tag,
    }
}
