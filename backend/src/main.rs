mod agent;
mod config;
mod exporters;
mod models;
mod pipeline;
mod skills;
mod usage;

use crate::config::AppConfig;
use crate::exporters::premiere_bridge::{BridgeStatus, PremiereBridge};
use crate::models::{ChatRunRequest, JobState, JobStatus, SkillManifest, VideoProbe};
use crate::skills::runner::{JobEvents, JobStore, SkillRunContext};
use crate::usage::{UsageBudget, UsageSnapshot, UsageTracker};
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Multipart, Path as AxumPath, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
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

async fn list_skills(State(state): State<AppState>) -> Json<Vec<SkillManifest>> {
    Json(state.skills.read().await.clone())
}

async fn reload_skills(State(state): State<AppState>) -> Json<Vec<SkillManifest>> {
    let extra = state.config.read().await.extra_skill_dirs.clone();
    let refreshed = skills::loader::discover_skills(&state.project_root, &extra);
    *state.skills.write().await = refreshed.clone();
    Json(refreshed)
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
    Ok(Json(refreshed))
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
        assistant_message: decision.assistant_intro,
        error: None,
        timeline: None,
        exports: None,
        analysis_summary: None,
    };

    state.jobs.write().await.insert(job_id.clone(), job.clone());
    let _ = state.job_tx.send(job.clone());

    let ctx = SkillRunContext {
        project_root: state.project_root.clone(),
        job_id,
        jobs: state.jobs.clone(),
        job_tx: state.job_tx.clone(),
        config: cfg,
        usage: state.usage.clone(),
    };

    tokio::spawn(async move {
        skills::runner::execute_skill_job(ctx, skill, req, decision.plan_json).await;
    });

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
        "preview_video" | "video" => "video/mp4",
        _ => "application/octet-stream",
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if kind != "preview_video" && kind != "video" {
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

async fn premiere_status(State(state): State<AppState>) -> Json<BridgeStatus> {
    Json(state.premiere_bridge.status().await)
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
        assert!(found.iter().any(|s| s.id == "reel-recreate"));
        assert!(found.iter().any(|s| s.id == "movie-edit"));
        assert!(found.iter().any(|s| s.id == "horror-edit"));
        assert!(found.iter().any(|s| s.id == "dark-psychology"));
        assert!(found.iter().any(|s| s.id == "ai-pov-story"));
        assert!(found.iter().any(|s| s.id == "smart-clean"));
        assert!(found.iter().any(|s| s.id == "craftee-flims"));
    }
}
