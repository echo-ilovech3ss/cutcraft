mod agent;
mod config;
mod brief;
mod cast;
mod dna;
mod exporters;
mod library;
mod models;
mod moviebox;
mod pipeline;
mod reference;
mod skills;
mod sourcing;
mod threads;
mod usage;

use crate::config::AppConfig;
use crate::exporters::premiere_bridge::{BridgeStatus, PremiereBridge};
use crate::models::{ChatRunRequest, JobState, JobStatus, SkillManifest, VideoProbe};
use crate::skills::runner::{JobEvents, JobStore, SkillRunContext};
use crate::usage::{UsageBudget, UsageSnapshot, UsageTracker};
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Multipart, Path as AxumPath, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{RwLock, broadcast};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

#[derive(Clone)]
struct AppState {
    project_root: PathBuf,
    config: Arc<RwLock<AppConfig>>,
    skills: Arc<RwLock<Vec<SkillManifest>>>,
    jobs: JobStore,
    job_tx: JobEvents,
    premiere_bridge: PremiereBridge,
    usage: UsageTracker,
    library: library::Library,
    threads: threads::ThreadStore,
    references: reference::ReferenceStore,
    http: reqwest::Client,
    moviebox: moviebox::MovieBoxClient,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "cutcraft_backend=info,tower_http=info".into()),
        )
        .init();

    let project_root = resolve_project_root();
    pipeline::style_registry::init(&project_root);
    let cfg = AppConfig::load_or_default(&project_root);
    let loaded_skills = skills::loader::discover_skills(&project_root, &cfg.extra_skill_dirs);
    let (job_tx, _) = broadcast::channel::<JobState>(128);

    tracing::info!(
        "CutCraft Rust Engine booting at {} (loaded {} skills)",
        project_root.display(),
        loaded_skills.len()
    );

    let state = AppState {
        project_root: project_root.clone(),
        config: Arc::new(RwLock::new(cfg.clone())),
        skills: Arc::new(RwLock::new(loaded_skills)),
        jobs: Arc::new(RwLock::new(HashMap::new())),
        job_tx,
        premiere_bridge: PremiereBridge::new(),
        usage: UsageTracker::load_or_default(&project_root),
        library: library::Library::load(&project_root),
        threads: threads::ThreadStore::load(&project_root),
        references: reference::ReferenceStore::load(&project_root),
        http: reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_default(),
        moviebox: moviebox::MovieBoxClient::new(),
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/config", get(get_config).post(update_config))
        .route("/api/usage", get(get_usage))
        .route("/api/usage/budget", post(set_usage_budget))
        .route("/api/usage/reset", post(reset_usage))
        .route("/api/models/test", post(test_model_endpoint))
        .route("/api/models/discover", post(discover_models_endpoint))
        .route("/api/skills", get(list_skills))
        .route("/api/skills/reload", post(reload_skills))
        .route("/api/skills/add-path", post(add_skill_path))
        .route("/api/uploads", post(upload_media))
        .route("/api/jobs", get(list_jobs))
        .route("/api/jobs/run", post(run_job))
        .route("/api/jobs/{id}", get(get_job))
        .route("/api/jobs/{id}/download/{kind}", get(download_export))
        .route("/api/jobs/{id}/keyframes/{filename}", get(serve_keyframe))
        .route("/api/jobs/{id}/send-to-premiere", post(send_to_premiere))
        .route("/api/premiere/status", get(premiere_status))
        .route("/api/styles", get(list_styles))
        .route("/api/ingest/stream", post(ingest_stream))
        .route("/api/library", get(list_library))
        .route("/api/library/{id}", axum::routing::delete(delete_library_item))
        .route("/api/library/{id}/thumb", get(library_thumb))
        .route("/api/library/{id}/media", get(library_media))
        .route("/api/jobs/{id}/render-final", post(render_final))
        .route("/api/moviebox/search", get(moviebox_search))
        .route("/api/moviebox/home", get(moviebox_home))
        .route("/api/moviebox/title/{id}", get(moviebox_title))
        .route("/api/moviebox/streams", get(moviebox_streams))
        .route("/api/moviebox/use", post(moviebox_use))
        .route("/api/references", get(list_references).post(create_reference))
        .route("/api/references/{id}", get(get_reference).delete(delete_reference))
        .route("/api/references/{id}/strip", get(reference_strip))
        .route("/api/references/{id}/dna", get(reference_dna))
        .route("/api/references/{id}/grade.cube", get(reference_cube))
        .route("/api/references/{id}/audio", get(reference_audio))
        .route("/api/references/{id}/brief", post(reference_brief))
        .route("/api/references/{id}/pool", post(reference_pool))
        .route("/api/threads", get(list_threads).post(create_thread))
        .route("/api/threads/{id}", get(get_thread).delete(delete_thread))
        .route("/api/threads/{id}/message", post(post_thread_message))
        .route("/ws/jobs/{id}", get(ws_job_stream))
        .route("/ws/premiere", get(ws_premiere_bridge))
        .layer(DefaultBodyLimit::max(512 * 1024 * 1024)) // 512MB media uploads
        .layer(cors)
        .with_state(state);

    let frontend_dist = project_root.join("frontend").join("dist");
    let app = if frontend_dist.exists() {
        let index_html = frontend_dist.join("index.html");
        api.fallback_service(ServeDir::new(frontend_dist).fallback(ServeFile::new(index_html)))
    } else {
        api
    };

    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port).parse()?;
    tracing::info!("CutCraft listening on http://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn resolve_project_root() -> PathBuf {
    if let Ok(env_root) = std::env::var("CUTCRAFT_ROOT") {
        let p = PathBuf::from(env_root);
        if p.exists() {
            return p;
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("skills").exists() {
        return cwd;
    }
    if let Some(parent) = cwd.parent() {
        if parent.join("skills").exists() {
            return parent.to_path_buf();
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("skills").exists() {
                return exe_dir.to_path_buf();
            }
            if let Some(exe_parent) = exe_dir.parent() {
                if exe_parent.join("skills").exists() {
                    return exe_parent.to_path_buf();
                }
            }
        }
    }
    cwd
}

async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    let bridge = state.premiere_bridge.status().await;
    let skills_count = state.skills.read().await.len();
    Json(serde_json::json!({
        "status": "ok",
        "engine": "cutcraft-rust",
        "version": env!("CARGO_PKG_VERSION"),
        "skills_count": skills_count,
        "premiere_bridge": bridge
    }))
}

async fn get_config(State(state): State<AppState>) -> Json<AppConfig> {
    Json(state.config.read().await.clone())
}

async fn update_config(
    State(state): State<AppState>,
    Json(new_cfg): Json<AppConfig>,
) -> Result<Json<AppConfig>, (StatusCode, String)> {
    new_cfg
        .save(&state.project_root)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    *state.config.write().await = new_cfg.clone();
    let refreshed = skills::loader::discover_skills(&state.project_root, &new_cfg.extra_skill_dirs);
    *state.skills.write().await = refreshed;
    Ok(Json(new_cfg))
}

async fn get_usage(State(state): State<AppState>) -> Json<UsageSnapshot> {
    Json(state.usage.snapshot().await)
}

async fn set_usage_budget(
    State(state): State<AppState>,
    Json(budget): Json<UsageBudget>,
) -> Json<UsageSnapshot> {
    Json(state.usage.set_budget(budget).await)
}

async fn reset_usage(State(state): State<AppState>) -> Json<UsageSnapshot> {
    Json(state.usage.reset().await)
}

#[derive(Deserialize)]
struct TestModelReq {
    preset: config::ModelPreset,
    #[serde(default)]
    fallback_api_key: String,
}

async fn test_model_endpoint(
    State(state): State<AppState>,
    Json(body): Json<TestModelReq>,
) -> Json<agent::runtime::ConnectionTestResult> {
    let cfg = state.config.read().await;
    let key = if !body.preset.api_key.trim().is_empty() {
        body.preset.api_key.trim().to_string()
    } else if !body.fallback_api_key.trim().is_empty() {
        body.fallback_api_key.trim().to_string()
    } else {
        cfg.api_key.trim().to_string()
    };
    Json(agent::runtime::test_model_connection(&body.preset, &key, Some(&state.usage)).await)
}

#[derive(Deserialize)]
struct DiscoverModelsReq {
    provider_kind: config::ProviderKind,
    base_url: String,
    #[serde(default)]
    api_key: String,
}

async fn discover_models_endpoint(
    State(state): State<AppState>,
    Json(body): Json<DiscoverModelsReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let cfg = state.config.read().await;
    let key = if !body.api_key.trim().is_empty() {
        body.api_key.trim().to_string()
    } else {
        cfg.api_key.trim().to_string()
    };
    let models = agent::runtime::discover_remote_models(&body.provider_kind, &body.base_url, &key)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(serde_json::json!({ "models": models })))
}

async fn serve_keyframe(
    State(state): State<AppState>,
    AxumPath((id, filename)): AxumPath<(String, String)>,
) -> Result<Response, StatusCode> {
    if filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return Err(StatusCode::BAD_REQUEST);
    }
    let path = state
        .project_root
        .join("data")
        .join("jobs")
        .join(&id)
        .join("keyframes")
        .join(&filename);
    let bytes = tokio::fs::read(&path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok(resp)
}

/// Skills the UI can show. The director bible is knowledge for prompts, not a skill.
fn listed(skills: Vec<SkillManifest>) -> Vec<SkillManifest> {
    skills.into_iter().filter(|s| !s.is_bible()).collect()
}

async fn list_skills(State(state): State<AppState>) -> Json<Vec<SkillManifest>> {
    Json(listed(state.skills.read().await.clone()))
}

async fn reload_skills(State(state): State<AppState>) -> Json<Vec<SkillManifest>> {
    let extra = state.config.read().await.extra_skill_dirs.clone();
    let refreshed = skills::loader::discover_skills(&state.project_root, &extra);
    *state.skills.write().await = refreshed.clone();
    Json(listed(refreshed))
}

#[derive(Deserialize)]
struct AddSkillPathReq {
    path: String,
}

async fn add_skill_path(
    State(state): State<AppState>,
    Json(body): Json<AddSkillPathReq>,
) -> Result<Json<Vec<SkillManifest>>, (StatusCode, String)> {
    let p = Path::new(&body.path);
    if !p.exists() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("Path does not exist: {}", body.path),
        ));
    }
    let mut cfg = state.config.write().await;
    if !cfg.extra_skill_dirs.contains(&body.path) {
        cfg.extra_skill_dirs.push(body.path);
        let _ = cfg.save(&state.project_root);
    }
    let refreshed = skills::loader::discover_skills(&state.project_root, &cfg.extra_skill_dirs);
    *state.skills.write().await = refreshed.clone();
    Ok(Json(listed(refreshed)))
}

async fn upload_media(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let upload_dir = state.project_root.join("data").join("uploads");
    tokio::fs::create_dir_all(&upload_dir)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut probes: Vec<VideoProbe> = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    {
        let fname = field
            .file_name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "clip.mp4".to_string());
        let safe: String = fname
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let data = field
            .bytes()
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

        let dest = upload_dir.join(format!("{}_{}", &Uuid::new_v4().to_string()[..8], safe));
        tokio::fs::write(&dest, &data)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        let ext = dest
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if matches!(ext.as_str(), "srt" | "vtt" | "lrc") {
            probes.push(VideoProbe {
                path: pipeline::downloader::strip_win_prefix(&dest),
                filename: safe,
                width: 0,
                height: 0,
                fps: 0.0,
                duration_sec: 0.0,
                has_audio: false,
                sample_rate: 0,
                audio_channels: 0,
                codec: ext,
            });
        } else if let Ok(pr) = pipeline::downloader::probe_media(&dest).await {
            probes.push(pr);
        }
    }

    Ok(Json(serde_json::json!({ "files": probes })))
}

async fn list_jobs(State(state): State<AppState>) -> Json<Vec<JobState>> {
    let mut all: Vec<JobState> = state.jobs.read().await.values().cloned().collect();
    all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Json(all)
}

async fn get_job(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<JobState>, StatusCode> {
    state
        .jobs
        .read()
        .await
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn spawn_cutcraft_job(
    state: &AppState,
    skill: SkillManifest,
    req: ChatRunRequest,
    assistant_intro: String,
    plan_json: Option<serde_json::Value>,
) -> JobState {
    let cfg = state.config.read().await.clone();
    let job_id = Uuid::new_v4().to_string();
    let now = Utc::now();
    let model_label = cfg.active_preset(req.model.as_deref()).label;

    let job = JobState {
        id: job_id.clone(),
        skill_id: skill.id.clone(),
        skill_name: skill.name.clone(),
        prompt: req.message.clone(),
        model: model_label,
        status: JobStatus::Running,
        created_at: now,
        updated_at: now,
        elapsed_sec: 0.0,
        steps: skills::runner::initial_steps_for_skill(&skill),
        assistant_message: assistant_intro,
        error: None,
        timeline: None,
        exports: None,
        analysis_summary: None,
    };

    state.jobs.write().await.insert(job_id.clone(), job.clone());
    let _ = state.job_tx.send(job.clone());

    let skills_snapshot = state.skills.read().await.clone();
    let reference = match req.options.get("reference_id").and_then(|v| v.as_str()) {
        Some(id) => state.references.get(id).await,
        None => None,
    };
    let ctx = SkillRunContext {
        project_root: state.project_root.clone(),
        job_id,
        jobs: state.jobs.clone(),
        job_tx: state.job_tx.clone(),
        config: cfg,
        usage: state.usage.clone(),
        sourcer: if reference.is_some() { Some(Arc::new(build_sourcer(state, &req.local_files).await)) } else { None },
        reference,
        knowledge: Arc::new(agent::prompts::PromptKnowledge::from_skills(&skills_snapshot)),
    };

    tokio::spawn(async move {
        skills::runner::execute_skill_job(ctx, skill, req, plan_json).await;
    });

    job
}

async fn run_job(
    State(state): State<AppState>,
    Json(req): Json<ChatRunRequest>,
) -> Result<Json<JobState>, (StatusCode, String)> {
    let skills_list = state.skills.read().await.clone();
    let cfg = state.config.read().await.clone();
    let decision = agent::runtime::plan_request(&req, &skills_list, &cfg, Some(&state.usage)).await;

    let skill = skills_list
        .into_iter()
        .find(|s| s.id == decision.skill_id)
        .ok_or_else(|| (StatusCode::BAD_REQUEST, format!("Skill '{}' not found", decision.skill_id)))?;

    let job = spawn_cutcraft_job(&state, skill, req, decision.assistant_intro, decision.plan_json).await;
    Ok(Json(job))
}

async fn download_export(
    State(state): State<AppState>,
    AxumPath((id, kind)): AxumPath<(String, String)>,
) -> Result<Response, StatusCode> {
    let job = state
        .jobs
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;
    let exports = job.exports.ok_or(StatusCode::NOT_FOUND)?;

    let path_str = match kind.as_str() {
        "premiere_xml" | "xml" => exports.premiere_xml,
        "after_effects_jsx" | "ae_jsx" | "ae" => exports.after_effects_jsx,
        "otio_json" | "otio" => exports.otio_json,
        "extendscript_jsx" | "jsx" => exports.extendscript_jsx,
        "captions_srt" | "srt" => exports.captions_srt,
        "timeline_json" | "json" => exports.timeline_json,
        "preview_video" | "video" => exports.preview_video,
        "final_video" | "final" => exports.final_video,
        _ => None,
    }
    .ok_or(StatusCode::NOT_FOUND)?;

    let p = PathBuf::from(&path_str);
    let bytes = tokio::fs::read(&p).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let fname = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "export.dat".to_string());

    let mime = match kind.as_str() {
        "premiere_xml" | "xml" => "application/xml",
        "otio_json" | "otio" | "timeline_json" | "json" => "application/json",
        "captions_srt" | "srt" => "application/x-subrip",
        "extendscript_jsx" | "jsx" | "after_effects_jsx" | "ae_jsx" | "ae" => "application/javascript",
        "preview_video" | "video" | "final_video" | "final" => "video/mp4",
        _ => "application/octet-stream",
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if kind != "preview_video" && kind != "video" {
        // (final_video falls through: served as an attachment so "Download" saves it)
        if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", fname)) {
            resp.headers_mut().insert(header::CONTENT_DISPOSITION, cd);
        }
    }
    Ok(resp)
}

async fn send_to_premiere(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let job = state
        .jobs
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or((StatusCode::NOT_FOUND, "Job not found".to_string()))?;

    let exports = job
        .exports
        .ok_or((StatusCode::BAD_REQUEST, "Job has no exports yet".to_string()))?;
    let xml_path = exports
        .premiere_xml
        .ok_or((StatusCode::BAD_REQUEST, "No Premiere XML generated".to_string()))?;
    let tl_name = job
        .timeline
        .as_ref()
        .map(|t| t.name.clone())
        .unwrap_or_else(|| "CutCraft_Timeline".to_string());
    let media_paths: Vec<String> = job
        .timeline
        .as_ref()
        .map(|t| t.assets.iter().map(|a| a.path.clone()).collect())
        .unwrap_or_default();

    let payload = serde_json::json!({
        "job_id": id,
        "name": tl_name,
        "xml_path": xml_path,
        "srt_path": exports.captions_srt,
        "media_paths": media_paths
    });

    let clients = state
        .premiere_bridge
        .send_command("IMPORT_TIMELINE", payload)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let message = if clients > 0 {
        format!("Sent timeline directly to {} connected Premiere Pro panel(s)!", clients)
    } else {
        format!(
            "No Premiere Pro UXP panel connected yet. Load `premiere-uxp-plugin/` in Adobe UXP Developer Tool or import XML directly: {}",
            xml_path
        )
    };

    Ok(Json(serde_json::json!({
        "sent_to_clients": clients,
        "xml_path": xml_path,
        "srt_path": exports.captions_srt,
        "message": message
    })))
}

async fn list_styles() -> Json<&'static [pipeline::edit_planner::EditStyle]> {
    Json(pipeline::edit_planner::edit_styles())
}

async fn list_references(State(state): State<AppState>) -> Json<Vec<reference::ReferenceRecord>> {
    Json(state.references.list().await)
}

async fn create_reference(
    State(state): State<AppState>,
    Json(req): Json<reference::CreateReferenceRequest>,
) -> Result<Json<reference::ReferenceRecord>, (StatusCode, String)> {
    state
        .references
        .create(req)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

async fn get_reference(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<reference::ReferenceRecord>, StatusCode> {
    state.references.get(&id).await.map(Json).ok_or(StatusCode::NOT_FOUND)
}

async fn delete_reference(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> StatusCode {
    if state.references.remove(&id).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn reference_strip(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let path = rec.strip_path.ok_or(StatusCode::NOT_FOUND)?;
    let bytes = tokio::fs::read(&path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok(resp)
}

async fn reference_dna(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let path = rec.dna_path.ok_or(StatusCode::NOT_FOUND)?;
    let bytes = tokio::fs::read(&path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(resp)
}

#[derive(Deserialize)]
struct BriefRequest {
    #[serde(default)]
    message: String,
    #[serde(default)]
    answers: std::collections::BTreeMap<String, Vec<String>>,
    /// What the client got back last turn. Empty on the first turn.
    #[serde(default)]
    state: brief::BriefState,
    #[serde(default)]
    auto_build: bool,
    #[serde(default)]
    local_files: Vec<String>,
    #[serde(default)]
    music_url: Option<String>,
}

/// Seconds of video, and the first audio file, among files the user attached.
async fn attached_footage(files: &[String]) -> (f64, Option<String>) {
    let mut seconds = 0.0;
    let mut music: Option<String> = None;
    for f in files {
        let p = PathBuf::from(f);
        if !p.is_file() {
            continue;
        }
        if let Ok(pr) = pipeline::downloader::probe_media(&p).await {
            if pr.width == 0 {
                music.get_or_insert_with(|| f.clone());
            } else if pr.duration_sec > 0.0 {
                seconds += pr.duration_sec;
            }
        }
    }
    (seconds, music)
}

async fn brief_context(state: &AppState, rec: &reference::ReferenceRecord, req: &BriefRequest) -> brief::BriefContext {
    let dna = rec
        .dna_path
        .as_ref()
        .and_then(|p| dna::EditDna::load(Path::new(p)).ok())
        .map(|d| brief::DnaFacts::from_dna(&d))
        .unwrap_or_else(|| brief::DnaFacts {
            duration_sec: rec.probe.as_ref().map(|p| p.duration_sec).unwrap_or(0.0),
            has_audio: rec.probe.as_ref().map(|p| p.has_audio).unwrap_or(false),
            ..Default::default()
        });
    let (attached_sec, music_file) = attached_footage(&req.local_files).await;
    let library_sec: f64 = state
        .library
        .list()
        .await
        .iter()
        .filter(|i| i.status == library::LibraryStatus::Ready && i.path.is_some())
        .map(|i| i.probe.as_ref().map(|p| p.duration_sec).or(i.duration_sec).unwrap_or(0.0))
        .sum();
    brief::BriefContext {
        dna,
        user_footage_sec: attached_sec + library_sec,
        user_music_path: music_file,
        user_music_url: req.music_url.clone().filter(|u| !u.trim().is_empty()),
        reference_track_found: rec.audio.as_ref().map(|a| a.matched),
        brand_configured: brief::brand_path(&state.project_root).is_file(),
        stock_available: brief::stock_available(),
        moviebox_available: true,
    }
}

/// One turn of the brief. The client keeps `state` between turns and sends it back with the answers.
async fn reference_brief(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<BriefRequest>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let ctx = brief_context(&state, &rec, &req).await;
    let (next, step) = brief::advance(&ctx, &req.state, &req.answers, &req.message, req.auto_build);
    Ok(Json(serde_json::json!({ "state": next, "step": step })))
}

/// The clip sources for a reference edit: the user's library and the attached files, MovieBox, and stock.
async fn build_sourcer(state: &AppState, local_files: &[String]) -> sourcing::ClipSourcer {
    let mut probes = Vec::new();
    for f in local_files {
        let p = PathBuf::from(f);
        if p.is_file() {
            if let Ok(pr) = pipeline::downloader::probe_media(&p).await {
                if pr.width > 0 {
                    probes.push(pr);
                }
            }
        }
    }
    let items = state.library.list().await;
    let user = sourcing::user::UserLibrarySource::new().with_library(&items).with_probes(&probes);
    let live = sourcing::moviebox::LiveMovieBox { client: state.moviebox.clone(), library: state.library.clone(), http: state.http.clone() };
    sourcing::default_sourcer(user, Some(Box::new(live)))
}

#[derive(Deserialize)]
struct PoolRequest {
    brief: brief::Brief,
    #[serde(default)]
    local_files: Vec<String>,
}

/// Gathers the clip pool for a locked brief and reports its size, sources, license notes and any shortfall.
/// Clips from stock and MovieBox are listed but not downloaded here.
async fn reference_pool(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<PoolRequest>,
) -> Result<Json<sourcing::Pool>, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let sourcer = build_sourcer(&state, &req.local_files).await;
    let duration = rec.probe.as_ref().map(|p| p.duration_sec).unwrap_or(0.0);
    let plan = sourcing::SourcingPlan {
        chosen: req.brief.footage.extra_sources.clone(),
        query: sourcing::SourceQuery { text: req.brief.footage.query.clone(), ..Default::default() },
        needed_clips: brief::needed_clips(duration),
    };
    let guard = rec.guard(true);
    Ok(Json(sourcer.gather(&plan, &guard).await))
}

/// The reference's music and sound effects: the track that matched, its section, and each effect with its
/// library match. Always readable, and the same data `AudioPlan` is built from.
async fn reference_audio(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let path = rec.audio_path.ok_or(StatusCode::NOT_FOUND)?;
    let bytes = tokio::fs::read(&path).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(resp)
}

/// The reference grade baked into a 3D LUT. Works in Resolve, Premiere, CapCut and ffmpeg lut3d.
async fn reference_cube(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let rec = state.references.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let dna_path = PathBuf::from(rec.dna_path.ok_or(StatusCode::NOT_FOUND)?);
    let cube = dna_path.with_file_name("grade.cube");
    let bytes = tokio::fs::read(&cube).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    Ok(resp)
}

async fn ingest_stream(
    State(state): State<AppState>,
    Json(req): Json<library::IngestRequest>,
) -> Result<Json<library::LibraryItem>, (StatusCode, String)> {
    let url = req.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        // local file handoff: register instantly
        let p = PathBuf::from(url);
        if !p.exists() {
            return Err((StatusCode::BAD_REQUEST, format!("Not a URL or existing file: {}", url)));
        }
    }
    tracing::info!(
        "Ingest from {}: {}",
        req.source.as_deref().unwrap_or("api"),
        req.title.as_deref().unwrap_or("(untitled)")
    );
    Ok(Json(state.library.ingest(req, state.http.clone()).await))
}

async fn list_library(State(state): State<AppState>) -> Json<Vec<library::LibraryItem>> {
    Json(state.library.list().await)
}

async fn delete_library_item(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> StatusCode {
    if state.library.remove(&id).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn library_thumb(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, StatusCode> {
    let item = state.library.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let p = item.thumb_path.ok_or(StatusCode::NOT_FOUND)?;
    let bytes = tokio::fs::read(&p).await.map_err(|_| StatusCode::NOT_FOUND)?;
    let mut resp = bytes.into_response();
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    resp.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("max-age=3600"));
    Ok(resp)
}

async fn library_media(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    req: axum::extract::Request,
) -> Result<Response, StatusCode> {
    use tower::ServiceExt;
    let item = state.library.get(&id).await.ok_or(StatusCode::NOT_FOUND)?;
    let p = item.path.ok_or(StatusCode::NOT_FOUND)?;
    ServeFile::new(p)
        .oneshot(req)
        .await
        .map(|r| r.into_response())
        .map_err(|_| StatusCode::NOT_FOUND)
}

/// Re-renders a finished seamless edit at full 1080x1920 quality.
async fn render_final(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<JobState>, (StatusCode, String)> {
    let job = state
        .jobs
        .read()
        .await
        .get(&id)
        .cloned()
        .ok_or((StatusCode::NOT_FOUND, "Job not found".into()))?;
    let job_dir = state.project_root.join("data").join("jobs").join(&id);
    let spec_path = job_dir.join("seamless_spec.json");
    let raw = tokio::fs::read_to_string(&spec_path)
        .await
        .map_err(|_| (StatusCode::BAD_REQUEST, "Only seamless-engine edits can be re-rendered".into()))?;
    let mut spec: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    spec["quality"] = serde_json::json!("final");
    spec["width"] = serde_json::json!(1080);
    spec["height"] = serde_json::json!(1920);
    let final_spec = job_dir.join("seamless_spec_final.json");
    tokio::fs::write(&final_spec, spec.to_string())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let name = job.timeline.as_ref().map(|t| t.name.clone()).unwrap_or_else(|| "CutCraft_Edit".into());
    let out = skills::runner::run_seamless_engine(&state.project_root, &final_spec, &job_dir, &name, "1080p", |_p| async {})
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut map = state.jobs.write().await;
    let j = map.get_mut(&id).ok_or((StatusCode::NOT_FOUND, "Job vanished".into()))?;
    if let Some(ex) = j.exports.as_mut() {
        ex.final_video = Some(pipeline::downloader::strip_win_prefix(&out));
    }
    j.updated_at = Utc::now();
    let snapshot = j.clone();
    let _ = state.job_tx.send(snapshot.clone());
    Ok(Json(snapshot))
}

async fn premiere_status(State(state): State<AppState>) -> Json<BridgeStatus> {
    Json(state.premiere_bridge.status().await)
}

#[derive(Deserialize)]
struct CreateThreadReq {
    #[serde(default)]
    title: Option<String>,
}

async fn list_threads(State(state): State<AppState>) -> Json<Vec<threads::DirectorThread>> {
    Json(state.threads.list().await)
}

async fn create_thread(
    State(state): State<AppState>,
    body: Option<Json<CreateThreadReq>>,
) -> Json<threads::DirectorThread> {
    let title = body.and_then(|b| b.0.title);
    Json(state.threads.create(title).await)
}

async fn get_thread(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<threads::DirectorThread>, StatusCode> {
    state.threads.get(&id).await.map(Json).ok_or(StatusCode::NOT_FOUND)
}

async fn delete_thread(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> StatusCode {
    if state.threads.delete(&id).await {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

#[derive(Serialize)]
struct ThreadTurnResponse {
    thread: threads::DirectorThread,
    job: Option<JobState>,
}

/// True when the message asks to re-render a finished edit at full size.
fn wants_final_render(text: &str) -> bool {
    let t = text.to_lowercase();
    ["render final", "final render", "full quality", "full size", "full resolution", "1080p", "export final", "render it in full"]
        .iter()
        .any(|k| t.contains(k))
}

/// One turn of a thread that has a reference with Edit DNA. The brief decides what happens: more questions,
/// a refusal that says what to add, or a locked brief that starts the edit job.
async fn reference_turn(
    state: &AppState,
    thread: &mut threads::DirectorThread,
    req: &threads::ThreadMessageRequest,
    rec: &reference::ReferenceRecord,
    user_summary: &str,
    spawned: &mut Option<JobState>,
) -> Result<agent::runtime::DirectorTurnOutcome, (StatusCode, String)> {
    use agent::runtime::DirectorTurnOutcome as Out;

    // a finished edit and a request for the full-size render
    if let Some(jid) = thread.active_job_id.clone() {
        let done = state.jobs.read().await.get(&jid).map(|j| j.status == JobStatus::Completed).unwrap_or(false);
        if done && wants_final_render(&req.text) {
            return Ok(Out::RenderFinal { reply: "Rendering the full-size version with the same edit.".into() });
        }
    }

    let brief_req = BriefRequest {
        message: req.text.clone(),
        answers: Default::default(),
        state: Default::default(),
        auto_build: false,
        local_files: thread.local_files.clone(),
        music_url: thread.music_url.clone(),
    };
    let ctx = brief_context(state, rec, &brief_req).await;
    let answers: std::collections::BTreeMap<String, Vec<String>> = req.answers.clone().map(|m| m.into_iter().collect()).unwrap_or_default();
    let before = thread.brief_state.clone().unwrap_or_default();
    let (next, step) = brief::advance(&ctx, &before, &answers, &req.text, req.auto_build);
    match step {
        brief::Step::Ask { reply, questions } => {
            thread.brief_state = Some(next);
            Ok(Out::Ask { reply, questions })
        }
        brief::Step::Blocked { reply } => {
            thread.brief_state = Some(next);
            Ok(Out::Chat { reply })
        }
        brief::Step::Ready { brief } => {
            let skills_list = state.skills.read().await.clone();
            let skill = skills_list
                .iter()
                .find(|s| s.builtin_pipeline.as_deref() == Some("reference-edit"))
                .cloned()
                .ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, "Reference edit skill missing".to_string()))?;
            let mut opts = serde_json::Map::new();
            opts.insert("reference_id".into(), serde_json::json!(rec.id));
            opts.insert("brief".into(), serde_json::to_value(&brief).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?);
            opts.insert("quality".into(), serde_json::json!("preview"));
            if let Some(d) = thread.duration_sec {
                opts.insert("duration_sec".into(), serde_json::json!(d));
            }
            if let Some(m) = &thread.music_url {
                opts.insert("music_url".into(), serde_json::json!(m));
            }
            let reply = brief::reply_for(&brief);
            let job_req = ChatRunRequest {
                message: user_summary.to_string(),
                skill_id: Some(skill.id.clone()),
                model: req.model.clone(),
                media_urls: thread.media_urls.clone(),
                local_files: thread.local_files.clone(),
                options: opts.into_iter().collect(),
            };
            let job = spawn_cutcraft_job(state, skill, job_req, reply.clone(), None).await;
            thread.active_job_id = Some(job.id.clone());
            // the next message starts a new brief
            thread.brief_state = None;
            *spawned = Some(job);
            Ok(Out::Chat { reply })
        }
    }
}

async fn post_thread_message(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<threads::ThreadMessageRequest>,
) -> Result<Json<ThreadTurnResponse>, (StatusCode, String)> {
    let mut thread = match state.threads.get(&id).await {
        Some(t) => t,
        None => state.threads.create(None).await,
    };

    // Merge attached files, URLs, and explicit options into thread state
    for f in &req.local_files {
        if !thread.local_files.contains(f) {
            thread.local_files.push(f.clone());
        }
    }
    if !req.local_files.is_empty() {
        thread.local_files = req.local_files.clone();
    }
    for u in &req.media_urls {
        if !thread.media_urls.contains(u) {
            thread.media_urls.push(u.clone());
        }
    }
    if let Some(s) = &req.style_id {
        thread.selected_style = Some(s.clone());
    }
    if let Some(m) = &req.music_url {
        if !m.trim().is_empty() {
            thread.music_url = Some(m.trim().to_string());
        }
    }
    if let Some(d) = req.duration_sec {
        thread.duration_sec = Some(d);
    }
    if let Some(c) = &req.captions_text {
        if !c.trim().is_empty() {
            thread.captions_text = Some(c.trim().to_string());
        }
    }
    if let Some(al) = &req.animation_level {
        if !al.trim().is_empty() {
            thread.animation_level = Some(al.trim().to_string());
        }
    }
    if let Some(rid) = &req.reference_id {
        // An empty id clears the slot.
        thread.reference_id = Some(rid.trim().to_string()).filter(|s| !s.is_empty());
    }

    // Mark previous unanswered questions as answered if user sent answers or text
    if req.answers.is_some() || !req.text.trim().is_empty() {
        for m in &mut thread.messages {
            if !m.questions.is_empty() && !m.answered {
                m.answered = true;
                m.selected_answers = req.answers.clone();
            }
        }
    }

    let mut user_summary = req.text.trim().to_string();
    if user_summary.is_empty() {
        if let Some(ans) = &req.answers {
            let parts: Vec<String> = ans
                .iter()
                .map(|(k, vals)| format!("{}: {}", k, vals.join(", ")))
                .collect();
            user_summary = parts.join(" · ");
        } else if let Some(st) = &req.style_id {
            user_summary = format!("Make a {} edit", st);
        } else {
            user_summary = "Edit my attached clips".to_string();
        }
    }

    if thread.title == "New edit" && !user_summary.is_empty() {
        let clip_hint = thread
            .local_files
            .first()
            .and_then(|p| Path::new(p).file_stem())
            .map(|s| s.to_string_lossy().to_string());
        thread.title = clip_hint
            .unwrap_or_else(|| user_summary.chars().take(32).collect());
    }

    let attachment_names: Vec<String> = thread
        .local_files
        .iter()
        .filter_map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();

    thread.messages.push(threads::ThreadMessage {
        id: Uuid::new_v4().to_string()[..8].to_string(),
        role: "user".to_string(),
        text: user_summary.clone(),
        timestamp: Utc::now(),
        attachments: attachment_names,
        questions: vec![],
        answered: false,
        selected_answers: None,
        blueprint: None,
        job_id: None,
    });

    let mut spawned_job: Option<JobState> = None;
    // A reference with Edit DNA is edited through the brief. The reference answers most questions, so the
    // chat asks at most three, then builds. A thread without one keeps the director conversation.
    let ref_rec = match &thread.reference_id {
        Some(rid) => state
            .references
            .get(rid)
            .await
            .filter(|r| r.status == reference::ReferenceStatus::Ready && r.dna_path.is_some()),
        None => None,
    };
    let outcome = if let Some(rec) = &ref_rec {
        reference_turn(&state, &mut thread, &req, rec, &user_summary, &mut spawned_job).await?
    } else {
        let media = threads::inspect_media(&thread.local_files).await;
        let cfg = state.config.read().await.clone();
        let knowledge = agent::prompts::PromptKnowledge::from_skills(&state.skills.read().await);
        agent::runtime::run_director_turn(&thread, &req, &media, &knowledge, &cfg, Some(&state.usage)).await
    };

    match outcome {
        agent::runtime::DirectorTurnOutcome::Ask { reply, questions } => {
            thread.messages.push(threads::ThreadMessage {
                id: Uuid::new_v4().to_string()[..8].to_string(),
                role: "assistant".to_string(),
                text: reply,
                timestamp: Utc::now(),
                attachments: vec![],
                questions,
                answered: false,
                selected_answers: None,
                blueprint: None,
                job_id: None,
            });
        }
        agent::runtime::DirectorTurnOutcome::Chat { reply } => {
            thread.messages.push(threads::ThreadMessage {
                id: Uuid::new_v4().to_string()[..8].to_string(),
                role: "assistant".to_string(),
                text: reply,
                timestamp: Utc::now(),
                attachments: vec![],
                questions: vec![],
                answered: false,
                selected_answers: None,
                blueprint: None,
                job_id: None,
            });
        }
        agent::runtime::DirectorTurnOutcome::RenderFinal { reply } => {
            let mut final_job: Option<JobState> = None;
            if let Some(jid) = thread.active_job_id.clone() {
                if let Ok(Json(j)) = render_final(State(state.clone()), AxumPath(jid)).await {
                    final_job = Some(j);
                }
            }
            thread.messages.push(threads::ThreadMessage {
                id: Uuid::new_v4().to_string()[..8].to_string(),
                role: "assistant".to_string(),
                text: reply,
                timestamp: Utc::now(),
                attachments: vec![],
                questions: vec![],
                answered: false,
                selected_answers: None,
                blueprint: None,
                job_id: final_job.as_ref().map(|j| j.id.clone()),
            });
            spawned_job = final_job;
        }
        agent::runtime::DirectorTurnOutcome::Build { reply, blueprint } => {
            thread.selected_style = Some(blueprint.style_id.clone());
            thread.music_mode = Some(blueprint.music_mode.clone());
            thread.captions_mode = Some(blueprint.captions_mode.clone());
            thread.dialogue_hook = Some(blueprint.dialogue_hook);
            thread.bw_post_drop = Some(blueprint.bw_post_drop);
            thread.animation_level = Some(blueprint.animation_level.clone());
            thread.latest_blueprint = Some(blueprint.clone());

            let skills_list = state.skills.read().await.clone();
            let pipeline = if thread.reference_id.is_some() { "reference-edit" } else { "edit" };
            let skill = skills_list
                .iter()
                .find(|s| s.builtin_pipeline.as_deref() == Some(pipeline))
                .cloned()
                .or_else(|| skills_list.into_iter().next())
                .ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, "Edit skill missing".to_string()))?;

            let mut opts = serde_json::Map::new();
            opts.insert("style".to_string(), serde_json::json!(blueprint.style_id));
            opts.insert("framing".to_string(), serde_json::json!(blueprint.framing));
            opts.insert("duration_sec".to_string(), serde_json::json!(blueprint.duration_sec));
            opts.insert("music_mode".to_string(), serde_json::json!(blueprint.music_mode));
            opts.insert("dialogue_hook".to_string(), serde_json::json!(blueprint.dialogue_hook));
            opts.insert("captions_mode".to_string(), serde_json::json!(blueprint.captions_mode));
            opts.insert("bw_post_drop".to_string(), serde_json::json!(blueprint.bw_post_drop));
            opts.insert("animation_level".to_string(), serde_json::json!(blueprint.animation_level));
            if let Some(tt) = &blueprint.top_title {
                opts.insert("top_title".to_string(), serde_json::json!(tt));
            }
            if let Some(bt) = &blueprint.bottom_tag {
                opts.insert("bottom_tag".to_string(), serde_json::json!(bt));
            }
            if let Some(mu) = &blueprint.music_url {
                opts.insert("music_url".to_string(), serde_json::json!(mu));
            }
            if let Some(rid) = &thread.reference_id {
                opts.insert("reference_id".to_string(), serde_json::json!(rid));
            }
            if !blueprint.captions_preview.is_empty() {
                opts.insert("captions".to_string(), serde_json::json!(blueprint.captions_preview.join(" | ")));
            }

            let job_req = ChatRunRequest {
                message: format!("{} ({})", user_summary, blueprint.director_notes),
                skill_id: Some(skill.id.clone()),
                model: req.model.clone(),
                media_urls: thread.media_urls.clone(),
                local_files: thread.local_files.clone(),
                options: opts.into_iter().collect(),
            };

            let job = spawn_cutcraft_job(&state, skill, job_req, reply.clone(), None).await;
            thread.active_job_id = Some(job.id.clone());
            thread.messages.push(threads::ThreadMessage {
                id: Uuid::new_v4().to_string()[..8].to_string(),
                role: "assistant".to_string(),
                text: reply,
                timestamp: Utc::now(),
                attachments: vec![],
                questions: vec![],
                answered: false,
                selected_answers: None,
                blueprint: Some(blueprint),
                job_id: Some(job.id.clone()),
            });
            spawned_job = Some(job);
        }
    }

    // A brief turn that started a job links it from the reply.
    if let Some(j) = &spawned_job {
        if let Some(m) = thread.messages.last_mut() {
            if m.role == "assistant" && m.job_id.is_none() {
                m.job_id = Some(j.id.clone());
            }
        }
    }

    thread.updated_at = Utc::now();
    state.threads.save_thread(&thread).await;
    Ok(Json(ThreadTurnResponse {
        thread,
        job: spawned_job,
    }))
}

async fn ws_job_stream(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_job_ws(socket, state, id))
}

async fn handle_job_ws(mut socket: WebSocket, state: AppState, job_id: String) {
    // Send current snapshot immediately
    if let Some(job) = state.jobs.read().await.get(&job_id).cloned() {
        if let Ok(txt) = serde_json::to_string(&job) {
            let _ = socket.send(Message::Text(txt.into())).await;
        }
    }

    let mut rx = state.job_tx.subscribe();
    while let Ok(job) = rx.recv().await {
        if job.id == job_id {
            if let Ok(txt) = serde_json::to_string(&job) {
                if socket.send(Message::Text(txt.into())).await.is_err() {
                    break;
                }
            }
            if matches!(job.status, JobStatus::Completed | JobStatus::Failed) {
                break;
            }
        }
    }
}

async fn ws_premiere_bridge(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_premiere_ws(socket, state.premiere_bridge))
}

async fn handle_premiere_ws(socket: WebSocket, bridge: PremiereBridge) {
    bridge.client_connected().await;
    let (mut sender, mut receiver) = socket.split();
    let mut rx = bridge.subscribe();

    let send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            if sender.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
    });

    let bridge_clone = bridge.clone();
    let recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if let Message::Text(txt) = msg {
                bridge_clone
                    .record_event(format!("Premiere UXP reply: {}", txt))
                    .await;
            }
        }
    });

    tokio::select! {
        _ = send_task => {},
        _ = recv_task => {},
    }
    bridge.client_disconnected().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MotionTransform, ScalarKeyframe, TimelineIR, Track, ClipItem, MediaAsset, MediaType, TimelineMarker};

    #[test]
    fn a_request_for_the_full_size_render_is_recognised() {
        assert!(wants_final_render("Render final please"));
        assert!(wants_final_render("can you export it in 1080p"));
        assert!(wants_final_render("full quality version"));
        assert!(!wants_final_render("make the cuts faster"));
    }

    #[test]
    fn test_fcp7_xml_ticks_dedup_and_keyframes() {
        let tl = TimelineIR {
            id: "test-1".into(),
            name: "Unit_Test_Seq".into(),
            width: 1080,
            height: 1920,
            fps: 30.0,
            ntsc: false,
            sample_rate: 48000,
            duration_sec: 4.0,
            assets: vec![MediaAsset {
                id: "file-1".into(),
                name: "my clip.mp4".into(),
                path: r"C:\Users\Way4U\Videos\my clip.mp4".into(),
                media_type: MediaType::Video,
                duration_sec: 10.0,
                fps: 30.0,
                width: 1080,
                height: 1920,
                has_audio: true,
                sample_rate: 48000,
                audio_channels: 2,
            }],
            video_tracks: vec![Track {
                index: 1,
                name: "V1".into(),
                clips: vec![
                    ClipItem {
                        id: "c1".into(),
                        name: "Shot 1".into(),
                        asset_id: "file-1".into(),
                        start_sec: 0.0,
                        end_sec: 2.0,
                        source_in_sec: 0.0,
                        source_out_sec: 2.0,
                        speed: 1.0,
                        motion: Some(MotionTransform {
                            scale: 100.0,
                            center_x: 0.0,
                            center_y: 0.0,
                            rotation: 0.0,
                            scale_keyframes: vec![
                                ScalarKeyframe { time_sec: 0.0, value: 100.0 },
                                ScalarKeyframe { time_sec: 2.0, value: 112.0 },
                            ],
                            position_keyframes: vec![],
                        }),
                        opacity: Some(100.0),
                        volume_db: None,
                        label: None,
                        notes: None,
                        linked_clip_id: None,
                    },
                    ClipItem {
                        id: "c2".into(),
                        name: "Shot 2".into(),
                        asset_id: "file-1".into(),
                        start_sec: 2.0,
                        end_sec: 4.0,
                        source_in_sec: 2.0,
                        source_out_sec: 4.0,
                        speed: 1.0,
                        motion: None,
                        opacity: Some(100.0),
                        volume_db: None,
                        label: None,
                        notes: None,
                        linked_clip_id: None,
                    },
                ],
                transitions: vec![],
            }],
            audio_tracks: vec![],
            captions: vec![],
            markers: vec![TimelineMarker {
                name: "Beat 1".into(),
                comment: "Drop".into(),
                time_sec: 2.0,
                color: "magenta".into(),
            }],
            metadata: HashMap::new(),
        };

        let xml = exporters::fcp7_xml::export_fcp7_xml(&tl);
        assert!(xml.contains("<!DOCTYPE xmeml>"));
        assert!(xml.contains("file://localhost/C:/Users/Way4U/Videos/my%20clip.mp4"));
        // File defined fully once, then referenced as empty tag
        assert_eq!(xml.matches("<pathurl>").count(), 1);
        assert!(xml.contains("<file id=\"file-1\"/>"));
        // Exact Premiere ticks for 2.0s = 508032000000
        assert!(xml.contains("<pproTicksOut>508032000000</pproTicksOut>"));
        assert!(xml.contains("<parameterid>scale</parameterid>"));
        assert!(xml.contains("<value>112.00</value>"));
        assert!(xml.contains("<name>Beat 1</name>"));
    }

    #[test]
    fn test_skill_discovery_finds_builtin_skills() {
        let root = resolve_project_root();
        let found = skills::loader::discover_skills(&root, &[]);
        for id in ["edit", "reel-recreate", "reference-edit", "smart-clean", "auto-captions", "match-cut", "craftee-flims"] {
            assert!(found.iter().any(|s| s.id == id), "missing skill {id}");
        }
    }

    #[test]
    fn test_skill_discovery_finds_imported_creator_skills() {
        let root = resolve_project_root();
        let found = skills::loader::discover_skills(&root, &[]);
        for id in [
            "roblox-in-this-town",
            "zackd-director",
            "cartoon-3d-short",
            "behind-the-person",
            "breakdown",
            "dan-koe",
            "explainer",
            "graph",
            "kurzgesagt",
            "low-poly",
            "map-route",
            "minecraft",
            "minimalistic-graphics",
            "orbit-reel",
            "picture-stack",
            "pro-video-edit",
            "ranking-list",
            "scene-switch",
            "shape-shift",
            "split-screen",
            "stick-figure",
            "storytelling",
            "trial-reels",
            "visual-notes",
            "zach-3d-films",
            "zach-d-films",
        ] {
            let skill = found.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("missing imported skill {id}"));
            assert!(!skill.name.trim().is_empty(), "empty name for {id}");
            assert!(!skill.description.trim().is_empty(), "empty description for {id}");
            assert_eq!(skill.slash_command, format!("/{id}"), "unexpected slash command for {id}");
        }
        assert!(root.join("kit").join("reel.py").exists(), "shared animation kit missing");
    }

    #[test]
    fn the_17_overlapping_skills_are_collapsed_into_a_conductor_and_six_specialists() {
        let root = resolve_project_root();
        let found = skills::loader::discover_skills(&root, &[]);
        for retired in [
            "velocity", "smooth", "cinematic", "hype", "aesthetic", "amv", "meme-edit", "story-edit",
            "dark-psych", "edit-velocity", "edit-badass", "edit-emotional", "edit-flow", "movie-edit",
            "horror-edit", "dark-psychology", "ai-pov-story",
        ] {
            assert!(!found.iter().any(|s| s.id == retired), "{retired} should be a style file now");
        }
        let conductor = found.iter().find(|s| s.id == "reference-edit").expect("conductor");
        assert_eq!(conductor.role, "conductor");
        assert_eq!(
            conductor.specialists,
            ["deconstruct", "audio-id", "brief", "source-clips", "cast-compile", "verify"]
        );
        for id in &conductor.specialists {
            let s = found.iter().find(|s| &s.id == id).unwrap_or_else(|| panic!("specialist {id}"));
            assert_eq!(s.role, "specialist");
            assert!(!s.is_entry_point(), "{id} has no pipeline yet, so it is not runnable");
        }
        let bible = found.iter().find(|s| s.id == "_director").expect("director bible");
        assert!(bible.is_bible() && !bible.is_entry_point());
        assert!(bible.instructions_markdown.contains("## Originality"));
    }

    #[test]
    fn retired_slash_commands_and_the_planner_route_to_the_edit_skill() {
        let root = resolve_project_root();
        let found = skills::loader::discover_skills(&root, &[]);
        let pick = |msg: &str, reference: bool| {
            let mut options = HashMap::new();
            if reference {
                options.insert("reference_id".to_string(), serde_json::json!("abc12345"));
            }
            let req = ChatRunRequest {
                message: msg.to_string(),
                skill_id: None,
                model: None,
                media_urls: vec![],
                local_files: vec!["/tmp/a.mp4".into()],
                options,
            };
            agent::runtime::pick_skill_for_tests(&req, &found)
        };
        assert_eq!(pick("/horror-edit make it scary", false), "edit");
        assert_eq!(pick("/edit-flow", false), "edit");
        assert_eq!(pick("dark psychology quotes", false), "edit");
        assert_eq!(pick("make it pop", true), "reference-edit");
        assert_eq!(pick("remove the silence", false), "smart-clean");
    }
}

// ---------------------------------------------------------------- MovieBox source

type ApiErr = (StatusCode, String);

fn mb_err<E: std::fmt::Display>(e: E) -> ApiErr {
    (StatusCode::BAD_GATEWAY, format!("MovieBox: {}", e))
}

#[derive(Deserialize)]
struct MbSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: Option<usize>,
}

async fn moviebox_search(
    State(state): State<AppState>,
    Query(q): Query<MbSearchQuery>,
) -> Result<Json<Vec<moviebox::Title>>, ApiErr> {
    let term = q.q.trim();
    if term.is_empty() {
        return Ok(Json(Vec::new()));
    }
    state.moviebox.search_titles(term, q.page.unwrap_or(1).max(1)).await.map(Json).map_err(mb_err)
}

async fn moviebox_home(State(state): State<AppState>) -> Result<Json<Vec<moviebox::Shelf>>, ApiErr> {
    state.moviebox.home().await.map(Json).map_err(mb_err)
}

async fn moviebox_title(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<moviebox::TitleDetails>, ApiErr> {
    state.moviebox.title_details(&id).await.map(Json).map_err(mb_err)
}

#[derive(Deserialize)]
struct MbStreamQuery {
    id: String,
    #[serde(default)]
    season: u64,
    #[serde(default)]
    episode: u64,
}

#[derive(Serialize)]
struct MbStreams {
    streams: Vec<moviebox::Stream>,
    subtitles: Vec<moviebox::Subtitle>,
}

async fn moviebox_streams(
    State(state): State<AppState>,
    Query(q): Query<MbStreamQuery>,
) -> Result<Json<MbStreams>, ApiErr> {
    let set = state.moviebox.stream_set(&q.id, q.season, q.episode).await.map_err(mb_err)?;
    let subtitles = state.moviebox.subtitles_for(&q.id, &set).await;
    Ok(Json(MbStreams { streams: set.streams, subtitles }))
}

#[derive(Deserialize)]
struct MbUseRequest {
    id: String,
    #[serde(default)]
    season: u64,
    #[serde(default)]
    episode: u64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cover_url: Option<String>,
    /// "highlights" (default) | "range" | "full"
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    start_sec: Option<f64>,
    #[serde(default)]
    duration_sec: Option<f64>,
    /// Number of highlight windows (default scales with runtime).
    #[serde(default)]
    clips: Option<usize>,
    /// Pin a specific stream from /streams; otherwise the best ≤1080p MP4 is used.
    #[serde(default)]
    stream_url: Option<String>,
    /// Subtitle language code / name, or "none". Defaults to English.
    #[serde(default)]
    subtitle_lang: Option<String>,
}

/// Evenly spread highlight windows over the body of a title, skipping cold
/// opens/intros at the start and credits at the end.
fn highlight_windows(total: f64, episode: bool, clips: Option<usize>) -> Vec<(f64, f64)> {
    let (lo, hi) = if episode { (0.04, 0.92) } else { (0.05, 0.88) };
    let seg = if total < 600.0 { 8.0 } else { 12.0 };
    let span = (hi - lo) * total;
    let n = clips
        .unwrap_or_else(|| ((total / 300.0).round() as usize).clamp(8, 14))
        .clamp(1, 30)
        .min(((span / seg).floor() as usize).max(1));
    (0..n)
        .map(|i| {
            let center = lo * total + span * (i as f64 + 0.5) / n as f64;
            ((center - seg / 2.0).max(0.0), seg)
        })
        .collect()
}

async fn moviebox_use(
    State(state): State<AppState>,
    Json(req): Json<MbUseRequest>,
) -> Result<Json<library::LibraryItem>, ApiErr> {
    let mb = &state.moviebox;
    let set = mb.stream_set(&req.id, req.season, req.episode).await.map_err(mb_err)?;
    let streams = &set.streams;
    let stream = req
        .stream_url
        .as_deref()
        .and_then(|u| streams.iter().find(|s| s.url == u))
        .or_else(|| {
            streams
                .iter()
                .filter(|s| s.format == "mp4" && s.resolution.unwrap_or(720) <= 1080)
                .max_by_key(|s| s.resolution.unwrap_or(0))
        })
        .or_else(|| streams.first())
        .cloned()
        .ok_or_else(|| mb_err("no playable stream"))?;

    let want = req.subtitle_lang.clone().unwrap_or_else(|| "en".into()).to_lowercase();
    let subtitle_url = if want == "none" {
        None
    } else {
        let subs = mb.subtitles_for(&req.id, &set).await;
        subs.iter()
            .find(|s| s.lang.to_lowercase() == want || s.name.to_lowercase().starts_with(&want))
            .or_else(|| subs.iter().find(|s| s.lang.starts_with("en")))
            .map(|s| s.url.clone())
    };

    let episode = req.season > 0 || req.episode > 0;
    let mode = req.mode.as_deref().unwrap_or("highlights");
    let mut segments = Vec::new();
    let (mut start_sec, mut duration_sec) = (None, None);
    match mode {
        "full" => {}
        "range" => {
            start_sec = req.start_sec.filter(|s| *s >= 0.0);
            duration_sec = Some(req.duration_sec.unwrap_or(60.0).clamp(2.0, 1800.0));
        }
        _ => {
            let total = match stream.duration_sec.map(|d| d as f64) {
                Some(d) if d > 60.0 => Some(d),
                _ => {
                    let blob: String = stream.headers.iter().map(|(k, v)| format!("{}: {}\r\n", k, v)).collect();
                    library_probe_duration(&stream.url, &blob).await
                }
            };
            match total {
                Some(t) => segments = highlight_windows(t, episode, req.clips),
                None => duration_sec = Some(120.0),
            }
        }
    }

    let ingest = library::IngestRequest {
        url: stream.url.clone(),
        headers: stream.headers.clone(),
        subtitle_url,
        title: req.title.clone(),
        provider: Some(format!("MovieBox {}", stream.resolution.map(|r| format!("{}p", r)).unwrap_or_default()).trim().to_string()),
        source: Some(match mode {
            "full" => "moviebox".into(),
            "range" => "moviebox · clip".into(),
            _ => "moviebox · highlights".into(),
        }),
        season: episode.then_some(req.season as u32),
        episode: episode.then_some(req.episode as u32),
        cover_url: req.cover_url.clone(),
        start_sec,
        duration_sec,
        segments,
        reencode: match mode {
            "full" => false,
            "range" => start_sec.unwrap_or(0.0) > 0.0,
            _ => true,
        },
    };
    tracing::info!("MovieBox → inbox: {} ({} mode)", req.title.as_deref().unwrap_or(&req.id), mode);
    Ok(Json(state.library.ingest(ingest, state.http.clone()).await))
}

async fn library_probe_duration(url: &str, header_blob: &str) -> Option<f64> {
    let mut cmd = tokio::process::Command::new("ffprobe");
    cmd.args(["-v", "error"]);
    if !header_blob.is_empty() {
        cmd.args(["-headers", header_blob]);
    }
    cmd.args(["-show_entries", "format=duration", "-of", "default=nw=1:nk=1", url]);
    let o = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await.ok()?.ok()?;
    String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok().filter(|d| *d > 0.0)
}

#[cfg(test)]
mod moviebox_route_tests {
    use super::highlight_windows;

    #[test]
    fn highlight_windows_cover_the_body() {
        let w = highlight_windows(7200.0, false, None);
        assert_eq!(w.len(), 14);
        assert!(w[0].0 > 300.0, "skips the opening");
        assert!(w.last().unwrap().0 + 12.0 < 7200.0 * 0.9, "skips credits");
        assert!(w.windows(2).all(|p| p[1].0 > p[0].0 + p[0].1));
        let e = highlight_windows(2700.0, true, Some(6));
        assert_eq!(e.len(), 6);
    }
}
