use crate::config::AppConfig;
use crate::exporters::{after_effects, extendscript, fcp7_xml, otio, srt};
use crate::usage::UsageTracker;
use crate::models::{
    CaptionCue, ChatRunRequest, ClipItem, JobExports, JobState, JobStatus, MediaAsset, MediaType,
    MotionTransform, ReferenceAnalysis, SkillManifest, StepStatus, TimelineIR, TimelineMarker,
    Track, VideoProbe, WorkflowStep,
};
use crate::pipeline::{assembler, audio, clip_miner, downloader, edit_grammar, edit_planner, sfx, show_brief, speech, subtitles, vision};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

pub type JobStore = Arc<RwLock<HashMap<String, JobState>>>;
pub type JobEvents = broadcast::Sender<JobState>;

pub struct SkillRunContext {
    pub project_root: PathBuf,
    pub job_id: String,
    pub jobs: JobStore,
    pub job_tx: JobEvents,
    pub config: AppConfig,
    pub usage: UsageTracker,
}

impl SkillRunContext {
    pub async fn update_step(
        &self,
        step_id: &str,
        status: StepStatus,
        progress_pct: u8,
        detail: Option<String>,
    ) {
        let mut map = self.jobs.write().await;
        if let Some(job) = map.get_mut(&self.job_id) {
            for s in &mut job.steps {
                if s.id == step_id {
                    s.status = status.clone();
                    s.progress_pct = progress_pct;
                    if detail.is_some() {
                        s.detail = detail.clone();
                    }
                }
            }
            job.updated_at = Utc::now();
            job.elapsed_sec = (job.updated_at - job.created_at).num_milliseconds() as f64 / 1000.0;
            let _ = self.job_tx.send(job.clone());
        }
    }
}

pub fn initial_steps_for_skill(skill: &SkillManifest) -> Vec<WorkflowStep> {
    match skill.builtin_pipeline.as_deref() {
        Some("reel-recreate") => vec![
            step("download", "Downloading video"),
            step("audio", "Extracting audio"),
            step("speech", "Detecting speech"),
            step("cuts", "Making cuts"),
            step("beats", "Matching beats"),
            step("effects", "Adding effects"),
            step("captions", "Building captions & XML"),
        ],
        Some("smart-clean") => vec![
            step("ingest", "Probing media"),
            step("vad", "Detecting silence & speech"),
            step("assemble", "Building jump-cut timeline"),
            step("export", "Compiling Premiere XML"),
        ],
        Some("auto-captions") => vec![
            step("ingest", "Extracting audio"),
            step("speech", "Transcribing word timestamps"),
            step("export", "Building SRT & Premiere XML"),
        ],
        Some("movie-edit") | Some("horror-edit") | Some("dark-psychology") | Some("ai-pov-story") => vec![
            step("ingest", "Ingesting raw footage, audio & subs"),
            step("mine", "Mining hero moments & 4x4 contact sheet"),
            step("beats", "Detecting BPM & beat drop"),
            step("curate", "AI Director curating Shot Sheet"),
            step("assemble", "Building 9:16 multi-layer timeline + Auto-SFX"),
            step("render", "Rendering 2026 60fps VFX MP4 + Premiere/AE"),
        ],
        Some(p) if p == "edit" || p.starts_with("edit:") => vec![
            step("ingest", "Ingesting clips, music & subtitles"),
            step("mine", "Finding hero moments"),
            step("beats", "Locking the beat grid & drop"),
            step("curate", "Directing shot order"),
            step("assemble", "Planning cuts, transitions & sound design"),
            step("render", "Rendering seamless 60fps edit"),
        ],
        Some("match-cut") => vec![
            step("ingest", "Analyzing clip motion & framing"),
            step("match", "Finding best match-cut order"),
            step("export", "Compiling Premiere XML"),
        ],
        _ => vec![
            step("plan", "Preparing skill inputs"),
            step("execute", "Running skill pipeline"),
            step("export", "Compiling Premiere XML"),
        ],
    }
}

fn step(id: &str, label: &str) -> WorkflowStep {
    WorkflowStep {
        id: id.to_string(),
        label: label.to_string(),
        status: StepStatus::Waiting,
        progress_pct: 0,
        detail: None,
    }
}

/// Executes a resolved skill (either native Rust pipeline or polyglot drop-in script)
/// and writes all Premiere Pro export artifacts to `data/jobs/<job_id>/exports/`.
pub async fn execute_skill_job(
    ctx: SkillRunContext,
    skill: SkillManifest,
    req: ChatRunRequest,
    llm_plan: Option<serde_json::Value>,
) {
    let job_dir = ctx.project_root.join("data").join("jobs").join(&ctx.job_id);
    let result = match skill.builtin_pipeline.as_deref() {
        Some("reel-recreate") => run_reel_recreate(&ctx, &job_dir, &req, llm_plan).await,
        Some("movie-edit") => run_niche_edit_pipeline(&ctx, &job_dir, &req, "movie_edit").await,
        Some("horror-edit") => run_niche_edit_pipeline(&ctx, &job_dir, &req, "horror_edit").await,
        Some("dark-psychology") => {
            run_niche_edit_pipeline(&ctx, &job_dir, &req, "dark_psychology").await
        }
        Some("ai-pov-story") => run_niche_edit_pipeline(&ctx, &job_dir, &req, "ai_pov").await,
        Some("smart-clean") => run_smart_clean(&ctx, &job_dir, &req).await,
        Some("auto-captions") => run_auto_captions(&ctx, &job_dir, &req).await,
        Some("match-cut") => run_match_cut(&ctx, &job_dir, &req).await,
        Some(p) if p == "edit" || p.starts_with("edit:") => {
            let style = resolve_edit_style(p, &req);
            run_universal_edit(&ctx, &job_dir, &req, style).await
        }
        _ => run_external_or_storyboard_skill(&ctx, &job_dir, &skill, &req, llm_plan).await,
    };

    let mut map = ctx.jobs.write().await;
    if let Some(job) = map.get_mut(&ctx.job_id) {
        job.updated_at = Utc::now();
        job.elapsed_sec = (job.updated_at - job.created_at).num_milliseconds() as f64 / 1000.0;
        match result {
            Ok((timeline, exports, summary, final_msg)) => {
                job.status = JobStatus::Completed;
                job.timeline = Some(timeline);
                job.exports = Some(exports);
                job.analysis_summary = Some(summary);
                job.assistant_message = final_msg;
            }
            Err(err) => {
                job.status = JobStatus::Failed;
                job.error = Some(err.to_string());
                job.assistant_message = format!("Pipeline failed: {}", err);
                for s in &mut job.steps {
                    if s.status == StepStatus::Working {
                        s.status = StepStatus::Failed;
                    }
                }
            }
        }
        let _ = ctx.job_tx.send(job.clone());
    }
}

async fn run_reel_recreate(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
    llm_plan: Option<serde_json::Value>,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;

    // Step 1: Download or locate reference video
    ctx.update_step("download", StepStatus::Working, 15, Some("Fetching reference media".into())).await;
    let (ref_path, replacement_paths) = resolve_media_inputs(req, job_dir).await?;
    let probe = downloader::probe_media(&ref_path).await?;
    ctx.update_step(
        "download",
        StepStatus::Done,
        100,
        Some(format!("{}x{} @ {:.2}fps ({:.1}s)", probe.width, probe.height, probe.fps, probe.duration_sec)),
    )
    .await;

    // Step 2: Extract audio WAV + run pure-Rust FFT beat/onset/VAD DSP
    ctx.update_step("audio", StepStatus::Working, 30, Some("Extracting PCM & running Rust FFT DSP".into())).await;
    let wav_path = job_dir.join("audio.wav");
    if probe.has_audio {
        let _ = audio::extract_audio_wav(&ref_path, &wav_path).await;
    }
    let audio_analysis = audio::analyze_audio(&ref_path, probe.duration_sec).await?;
    ctx.update_step(
        "audio",
        StepStatus::Done,
        100,
        Some(format!("{:.1} BPM • {} beats", audio_analysis.bpm, audio_analysis.beats_sec.len())),
    )
    .await;

    // Step 3: Speech detection / Whisper captions
    ctx.update_step("speech", StepStatus::Working, 40, Some("Detecting speech & building timed cues".into())).await;
    let captions = speech::transcribe_captions(&wav_path, &audio_analysis, &ctx.config).await?;
    ctx.update_step(
        "speech",
        StepStatus::Done,
        100,
        Some(format!("{} caption cues ready", captions.len())),
    )
    .await;

    // Step 4: Pure-Rust shot/cut boundary + framing + motion detection
    ctx.update_step("cuts", StepStatus::Working, 35, Some("Scanning RGB frames for scene cuts".into())).await;
    let kf_dir = job_dir.join("keyframes");
    let shots = vision::analyze_video_shots(&ref_path, &probe, Some(&kf_dir)).await?;
    ctx.update_step(
        "cuts",
        StepStatus::Done,
        100,
        Some(format!("{} cuts detected", shots.len())),
    )
    .await;

    // Step 5: Beat matching & probing user replacement B-roll clips
    ctx.update_step("beats", StepStatus::Working, 50, Some("Snapping cuts to musical beat grid".into())).await;
    let mut replacement_probes = Vec::new();
    for p in &replacement_paths {
        if let Ok(pr) = downloader::probe_media(p).await {
            replacement_probes.push(pr);
        }
    }
    ctx.update_step(
        "beats",
        StepStatus::Done,
        100,
        Some(format!(
            "Synced to {:.1} BPM ({} replacement clips)",
            audio_analysis.bpm,
            replacement_probes.len()
        )),
    )
    .await;

    // Step 6: Adding motion effects, transitions & AI Director creative pass (for smart frontier models)
    ctx.update_step("effects", StepStatus::Working, 45, Some("Applying Basic Motion keyframes & AI Director pass".into())).await;
    let analysis = ReferenceAnalysis {
        probe: probe.clone(),
        shots: shots.clone(),
        audio: audio_analysis.clone(),
        captions: captions.clone(),
    };

    let seq_name = llm_plan
        .as_ref()
        .and_then(|v| v["sequence_name"].as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("ReelRecreate_{}", &ctx.job_id[..6]));

    let opts = assembler::AssembleOptions {
        sequence_name: seq_name,
        ..Default::default()
    };
    let mut timeline = assembler::assemble_reel_recreate(&analysis, &replacement_probes, &opts);

    let director_plan = crate::agent::runtime::direct_timeline(
        req,
        &analysis,
        &ctx.config,
        &ctx.job_id,
        Some(&ctx.usage),
    )
    .await;
    let director_used = director_plan.is_some();
    if let Some(plan) = &director_plan {
        assembler::apply_director_plan(&mut timeline, plan);
    }

    ctx.update_step(
        "effects",
        StepStatus::Done,
        100,
        Some(if director_used {
            format!(
                "AI Director styled {} tracks • {} markers",
                timeline.video_tracks.len(),
                timeline.markers.len()
            )
        } else {
            format!(
                "{} video tracks • {} markers",
                timeline.video_tracks.len(),
                timeline.markers.len()
            )
        }),
    )
    .await;

    // Step 7: Attach Auto-SFX track (A2) & Compile Premiere XML, After Effects JSX, OTIO & SRT
    ctx.update_step("captions", StepStatus::Working, 70, Some("Adding Auto-SFX & compiling Premiere XML + AE JSX".into())).await;
    let sfx_bank = sfx::ensure_sfx_bank(&ctx.project_root);
    let (sfx_assets, sfx_track) = sfx::build_sfx_audio_track(&timeline, "reel_recreate", &sfx_bank);
    timeline.assets.extend(sfx_assets);
    if let Some(track) = sfx_track {
        timeline.audio_tracks.push(track);
    }
    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, "reel_recreate", Some(&ref_path)).await?;
    ctx.update_step("captions", StepStatus::Done, 100, Some("Premiere XML & AE JSX ready".into())).await;

    let keyframe_urls: Vec<String> = shots
        .iter()
        .filter_map(|s| s.keyframe_path.as_deref())
        .filter_map(|p| Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()))
        .map(|fname| format!("/api/jobs/{}/keyframes/{}", ctx.job_id, fname))
        .collect();

    let motion_sheet_url = kf_dir
        .join("motion_sheet.jpg")
        .exists()
        .then(|| format!("/api/jobs/{}/keyframes/motion_sheet.jpg", ctx.job_id));

    let summary = serde_json::json!({
        "bpm": audio_analysis.bpm,
        "shots": shots.len(),
        "beats": audio_analysis.beats_sec.len(),
        "captions": timeline.captions.len(),
        "duration_sec": probe.duration_sec,
        "resolution": format!("{}x{}", probe.width, probe.height),
        "fps": timeline.fps,
        "director_used": director_used,
        "director_notes": director_plan.as_ref().and_then(|d| d.director_notes.clone()),
        "motion_sheet": motion_sheet_url,
        "keyframes": keyframe_urls,
    });

    let msg = format!(
        "Completed! Detected **{} cuts** at **{:.1} BPM** ({}x{}, {:.1}s) and compiled an editable Premiere Pro timeline (`{}`). Click **Send to Premiere Pro** or download the `.xml` + `.srt` below.",
        shots.len(),
        audio_analysis.bpm,
        probe.width,
        probe.height,
        probe.duration_sec,
        timeline.name
    );

    Ok((timeline, exports, summary, msg))
}

async fn run_smart_clean(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;
    ctx.update_step("ingest", StepStatus::Working, 30, None).await;
    let (src_path, _) = resolve_media_inputs(req, job_dir).await?;
    let probe = downloader::probe_media(&src_path).await?;
    ctx.update_step("ingest", StepStatus::Done, 100, Some(probe.filename.clone())).await;

    ctx.update_step("vad", StepStatus::Working, 50, Some("Running adaptive RMS silence detector".into())).await;
    let audio_analysis = audio::analyze_audio(&src_path, probe.duration_sec).await?;
    ctx.update_step(
        "vad",
        StepStatus::Done,
        100,
        Some(format!(
            "{} speech clips • {} silences cut",
            audio_analysis.speech_segments.len(),
            audio_analysis.silence_segments.len()
        )),
    )
    .await;

    ctx.update_step("assemble", StepStatus::Working, 60, None).await;
    let timeline = assembler::assemble_smart_clean(&probe, &audio_analysis.speech_segments);
    ctx.update_step("assemble", StepStatus::Done, 100, Some(format!("New duration: {:.1}s", timeline.duration_sec))).await;

    ctx.update_step("export", StepStatus::Working, 80, None).await;
    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, "smart_clean", Some(&src_path)).await?;
    ctx.update_step("export", StepStatus::Done, 100, Some("XML ready".into())).await;

    let saved = (probe.duration_sec - timeline.duration_sec).max(0.0);
    let summary = serde_json::json!({
        "original_sec": probe.duration_sec,
        "cleaned_sec": timeline.duration_sec,
        "saved_sec": saved,
        "clips": audio_analysis.speech_segments.len(),
    });
    let msg = format!(
        "Smart Clean finished: trimmed **{:.1}s** of dead air across **{} speech segments** ({:.1}s -> {:.1}s). Ready for Premiere Pro.",
        saved,
        audio_analysis.speech_segments.len(),
        probe.duration_sec,
        timeline.duration_sec
    );
    Ok((timeline, exports, summary, msg))
}

async fn run_auto_captions(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;
    ctx.update_step("ingest", StepStatus::Working, 30, None).await;
    let (src_path, _) = resolve_media_inputs(req, job_dir).await?;
    let probe = downloader::probe_media(&src_path).await?;
    let wav_path = job_dir.join("audio.wav");
    if probe.has_audio {
        let _ = audio::extract_audio_wav(&src_path, &wav_path).await;
    }
    let audio_analysis = audio::analyze_audio(&src_path, probe.duration_sec).await?;
    ctx.update_step("ingest", StepStatus::Done, 100, None).await;

    ctx.update_step("speech", StepStatus::Working, 50, None).await;
    let captions = speech::transcribe_captions(&wav_path, &audio_analysis, &ctx.config).await?;
    ctx.update_step("speech", StepStatus::Done, 100, Some(format!("{} cues", captions.len()))).await;

    ctx.update_step("export", StepStatus::Working, 70, None).await;
    let asset_id = "asset-cap-0".to_string();
    let asset = assembler::probe_to_asset(&asset_id, &probe);
    let timeline = TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: "CutCraft_Auto_Captions".to_string(),
        width: probe.width,
        height: probe.height,
        fps: assembler::normalize_fps(probe.fps),
        ntsc: assembler::is_ntsc(assembler::normalize_fps(probe.fps)),
        sample_rate: probe.sample_rate.max(48000),
        duration_sec: probe.duration_sec,
        assets: vec![asset],
        video_tracks: vec![Track {
            index: 1,
            name: "V1 - Source".to_string(),
            clips: vec![ClipItem {
                id: "v1-cap-1".to_string(),
                name: probe.filename.clone(),
                asset_id: asset_id.clone(),
                start_sec: 0.0,
                end_sec: probe.duration_sec,
                source_in_sec: 0.0,
                source_out_sec: probe.duration_sec,
                speed: 1.0,
                motion: None,
                opacity: Some(100.0),
                volume_db: None,
                label: None,
                notes: None,
                linked_clip_id: None,
            }],
            transitions: Vec::new(),
        }],
        audio_tracks: if probe.has_audio {
            vec![Track {
                index: 1,
                name: "A1 - Audio".to_string(),
                clips: vec![ClipItem {
                    id: "a1-cap-1".to_string(),
                    name: probe.filename.clone(),
                    asset_id,
                    start_sec: 0.0,
                    end_sec: probe.duration_sec,
                    source_in_sec: 0.0,
                    source_out_sec: probe.duration_sec,
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(0.0),
                    label: None,
                    notes: None,
                    linked_clip_id: None,
                }],
                transitions: Vec::new(),
            }]
        } else {
            Vec::new()
        },
        captions: captions.clone(),
        markers: captions
            .iter()
            .take(40)
            .map(|c| TimelineMarker {
                name: format!("Cap {}", c.index),
                comment: c.text.clone(),
                time_sec: c.start_sec,
                color: "yellow".to_string(),
            })
            .collect(),
        metadata: HashMap::new(),
    };

    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, "smart_clean", Some(&src_path)).await?;
    ctx.update_step("export", StepStatus::Done, 100, Some("SRT + XML ready".into())).await;

    let summary = serde_json::json!({ "captions": captions.len(), "duration_sec": probe.duration_sec });
    let msg = format!(
        "Built **{} timed caption cues** + Premiere Pro `.xml` and `.srt`.",
        captions.len()
    );
    Ok((timeline, exports, summary, msg))
}

async fn run_match_cut(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;
    ctx.update_step("ingest", StepStatus::Working, 30, None).await;
    let mut probes = Vec::new();
    for f in &req.local_files {
        let p = PathBuf::from(f);
        if p.exists() {
            probes.push(downloader::probe_media(&p).await?);
        }
    }
    if probes.is_empty() {
        let (first, _) = resolve_media_inputs(req, job_dir).await?;
        probes.push(downloader::probe_media(&first).await?);
    }
    ctx.update_step("ingest", StepStatus::Done, 100, Some(format!("{} clips probed", probes.len()))).await;

    ctx.update_step("match", StepStatus::Working, 50, Some("Ranking motion continuity".into())).await;
    let mut scored: Vec<(VideoProbe, f64)> = Vec::new();
    for pr in probes {
        let shots = vision::analyze_video_shots(Path::new(&pr.path), &pr, None).await?;
        let avg_m = shots.iter().map(|s| s.avg_motion).sum::<f64>() / shots.len().max(1) as f64;
        scored.push((pr, avg_m));
    }
    // Sort by ascending motion energy for smooth escalating match-cut pacing
    scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    ctx.update_step("match", StepStatus::Done, 100, Some("Optimal sequence ordered".into())).await;

    ctx.update_step("export", StepStatus::Working, 75, None).await;
    let first = &scored[0].0;
    let fps = assembler::normalize_fps(first.fps);
    let mut assets = Vec::new();
    let mut v_clips = Vec::new();
    let mut cursor = 0.0f64;

    for (idx, (pr, energy)) in scored.iter().enumerate() {
        let aid = format!("asset-mc-{}", idx + 1);
        assets.push(assembler::probe_to_asset(&aid, pr));
        let seg_dur = pr.duration_sec.min(2.5).max(0.5);
        v_clips.push(ClipItem {
            id: format!("v1-mc-{}", idx + 1),
            name: format!("Match_{:02}_{}", idx + 1, pr.filename),
            asset_id: aid,
            start_sec: cursor,
            end_sec: cursor + seg_dur,
            source_in_sec: 0.0,
            source_out_sec: seg_dur,
            speed: 1.0,
            motion: Some(MotionTransform {
                scale: 100.0,
                center_x: 0.0,
                center_y: 0.0,
                rotation: 0.0,
                scale_keyframes: Vec::new(),
                position_keyframes: Vec::new(),
            }),
            opacity: Some(100.0),
            volume_db: None,
            label: Some("Violet".to_string()),
            notes: Some(format!("motion_energy={:.4}", energy)),
            linked_clip_id: None,
        });
        cursor += seg_dur;
    }

    let timeline = TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: "CutCraft_Match_Cut".to_string(),
        width: first.width,
        height: first.height,
        fps,
        ntsc: assembler::is_ntsc(fps),
        sample_rate: 48000,
        duration_sec: cursor.max(0.5),
        assets,
        video_tracks: vec![Track {
            index: 1,
            name: "V1 - Match Cut Sequence".to_string(),
            clips: v_clips,
            transitions: Vec::new(),
        }],
        audio_tracks: Vec::new(),
        captions: Vec::new(),
        markers: Vec::new(),
        metadata: HashMap::new(),
    };

    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, "match_cut", None).await?;
    ctx.update_step("export", StepStatus::Done, 100, Some("XML ready".into())).await;

    let summary = serde_json::json!({ "clips_matched": scored.len(), "duration_sec": cursor });
    let msg = format!(
        "Arranged **{} clips** by motion continuity into a Premiere Pro match-cut sequence.",
        scored.len()
    );
    Ok((timeline, exports, summary, msg))
}

/// Runs any drop-in custom skill (such as `craftee-flims` or user's existing laptop skills!).
/// - If the skill folder has an executable script (`handler.py`, `handler.ts`, `handler.js`, `handler.ps1`),
///   Rust pipes JSON `{ prompt, media_urls, local_files, options, skill_dir, job_dir, llm_plan }` to stdin
///   and reads back a `TimelineIR` JSON on stdout!
/// - If the skill is a pure `SKILL.md` (no script), compiles a multi-track storyboard Premiere timeline
///   directly from the LLM plan / prompt beats + attached assets!
/// Token-efficient niche editing pipeline for `/movie-edit` (e.g. Lanterns), `/horror-edit`,
/// `/dark-psychology`, and `/ai-pov-story`:
/// 1. Ingests 1..N raw source video clips + optional audio/reference URL.
/// 2. Pure Rust mines top hero moments (0 LLM tokens!) into a ~300-token Shot Sheet.
/// 3. Rust FFT extracts BPM & beat drop.
/// 4. AI Director reads ONLY the ~300-token Shot Sheet to curate human-style cut order & pacing.
/// 5. Compiles a true 9:16 60fps sequence with Auto-SFX (`A2`), Premiere XML, and After Effects Bezier speed-ramp `.ae.jsx`.
async fn run_niche_edit_pipeline(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
    style_preset: &str,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;

    // Step 1: Ingest all local files (video, audio, .srt/.vtt/.lrc) + optional URL download
    ctx.update_step("ingest", StepStatus::Working, 25, Some("Loading raw clips, audio & subtitles".into())).await;
    let mut video_probes: Vec<VideoProbe> = Vec::new();
    let mut audio_probe: Option<VideoProbe> = None;
    let mut subtitle_paths: Vec<PathBuf> = Vec::new();

    for f in &req.local_files {
        let p = PathBuf::from(f);
        if p.exists() {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "srt" | "vtt" | "lrc") {
                if !subtitle_paths.contains(&p) {
                    subtitle_paths.push(p);
                }
                continue;
            }
            if let Ok(pr) = downloader::probe_media(&p).await {
                if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac" | "ogg" | "flac") {
                    audio_probe = Some(pr);
                } else {
                    // Auto-discover sidecar subtitles next to the source video
                    for suffix in ["en.srt", "srt", "en.vtt", "vtt"] {
                        let cand = p.with_extension(suffix);
                        if cand.exists() && !subtitle_paths.contains(&cand) {
                            subtitle_paths.push(cand);
                        }
                    }
                    video_probes.push(pr);
                }
            }
        }
    }

    let url = req
        .media_urls
        .first()
        .cloned()
        .or_else(|| extract_first_url(&req.message));
    if let Some(u) = url {
        let dl_dir = job_dir.join("download");
        let dl_path = downloader::download_url(&u, &dl_dir).await?;
        let pr = downloader::probe_media(&dl_path).await?;
        video_probes.push(pr);
    }

    if video_probes.is_empty() {
        bail!("Attach at least one raw clip or paste a YouTube/Instagram URL to build a {} edit.", style_preset);
    }

    let mut all_sub_lines: Vec<subtitles::TimedLine> = Vec::new();
    for sp in &subtitle_paths {
        if let Ok(lines) = subtitles::parse_subtitles_file(sp) {
            all_sub_lines.extend(lines);
        }
    }
    let hook_quotes = subtitles::extract_hook_quotes(&all_sub_lines, 6);

    let primary_path = PathBuf::from(&video_probes[0].path);
    ctx.update_step(
        "ingest",
        StepStatus::Done,
        100,
        Some(format!(
            "{} video(s) • {} sub lines",
            video_probes.len(),
            all_sub_lines.len()
        )),
    )
    .await;

    // Step 2: Zero-token Rust Hero Clip Mining + 4x4 Visual Contact Sheet + Subtitle Alignment
    ctx.update_step("mine", StepStatus::Working, 35, Some("Scanning hero frames & building 4x4 contact sheet".into())).await;
    let sheet = clip_miner::mine_hero_clips(&video_probes, 20).await?;
    let aligned_quotes = subtitles::align_subtitles_to_candidates(&sheet.candidates, &all_sub_lines);
    let mut compact_sheet = clip_miner::compact_shot_sheet_prompt(&sheet);
    let quote_lines: Vec<String> = aligned_quotes
        .iter()
        .enumerate()
        .filter_map(|(i, q)| q.as_ref().map(|t| format!("#{:02}: \"{}\"", i, t)))
        .take(10)
        .collect();
    if !quote_lines.is_empty() {
        compact_sheet.push_str("\nDIALOGUE/LYRIC HOOKS:\n");
        compact_sheet.push_str(&quote_lines.join("\n"));
    }

    let kf_dir = job_dir.join("keyframes");
    tokio::fs::create_dir_all(&kf_dir).await?;
    let contact_sheet_path = kf_dir.join("contact_sheet.jpg");
    let contact_sheet_url = match subtitles::generate_contact_sheet(
        &sheet.candidates,
        &video_probes,
        &contact_sheet_path,
    )
    .await
    {
        Ok(Some(_)) => Some(format!("/api/jobs/{}/keyframes/contact_sheet.jpg", ctx.job_id)),
        _ => None,
    };
    let motion_sheet_path = kf_dir.join("motion_sheet.jpg");
    let motion_sheet_url = match subtitles::generate_motion_filmstrip(
        &sheet.candidates,
        &video_probes,
        &motion_sheet_path,
    )
    .await
    {
        Ok(Some(_)) => Some(format!("/api/jobs/{}/keyframes/motion_sheet.jpg", ctx.job_id)),
        _ => None,
    };
    let mut sheet_images: Vec<String> = Vec::new();
    if contact_sheet_url.is_some() {
        sheet_images.push(contact_sheet_path.to_string_lossy().to_string());
    }
    if motion_sheet_url.is_some() {
        sheet_images.push(motion_sheet_path.to_string_lossy().to_string());
    }

    let est_tokens = (compact_sheet.len() / 4).max(1);
    ctx.update_step(
        "mine",
        StepStatus::Done,
        100,
        Some(format!(
            "{} hero moments (~{} tok from {:.0}s)",
            sheet.candidates.len(),
            est_tokens,
            sheet.total_source_sec
        )),
    )
    .await;

    // Step 3: Audio FFT BPM & Beat Drop detection
    ctx.update_step("beats", StepStatus::Working, 45, Some("Running Rust FFT beat & drop detector".into())).await;
    let audio_src = audio_probe
        .as_ref()
        .map(|p| PathBuf::from(&p.path))
        .unwrap_or_else(|| primary_path.clone());
    let audio_dur = audio_probe
        .as_ref()
        .map(|p| p.duration_sec)
        .unwrap_or(video_probes[0].duration_sec);
    let audio_analysis = audio::analyze_audio(&audio_src, audio_dur).await?;
    ctx.update_step(
        "beats",
        StepStatus::Done,
        100,
        Some(format!("{:.1} BPM • {} beats", audio_analysis.bpm, audio_analysis.beats_sec.len())),
    )
    .await;

    // Step 4: Token-Efficient AI Director Curation (~300 tokens!)
    ctx.update_step("curate", StepStatus::Working, 50, Some("AI Director selecting hero cuts & pacing".into())).await;
    let default_target_sec = match style_preset {
        "horror_edit" => 20.0,
        "dark_psychology" => 26.0,
        "ai_pov" => 32.0,
        _ => 22.0, // movie_edit sweet spot
    };
    let curated = crate::agent::runtime::curate_clip_sheet(
        req,
        &compact_sheet,
        style_preset,
        audio_analysis.bpm,
        default_target_sec,
        &sheet_images,
        &ctx.config,
        &ctx.job_id,
        Some(&ctx.usage),
    )
    .await;
    let director_used = curated.is_some();
    ctx.update_step(
        "curate",
        StepStatus::Done,
        100,
        Some(if director_used {
            "AI curated hero edit order".into()
        } else {
            "Ranked by Rust drama score".into()
        }),
    )
    .await;

    // Step 5: Assemble 9:16 60fps Timeline + Auto-SFX (A2) + Captions
    ctx.update_step("assemble", StepStatus::Working, 60, Some("Assembling 9:16 sequence + Auto-SFX".into())).await;
    let selected_indices = curated
        .as_ref()
        .map(|c| c.selected_indices.as_slice())
        .filter(|s| !s.is_empty());
    let target_sec = curated
        .as_ref()
        .and_then(|c| c.target_duration_sec)
        .unwrap_or(default_target_sec)
        .clamp(10.0, 55.0);

    let effective_audio_probe = audio_probe.as_ref().or_else(|| {
        if video_probes[0].has_audio {
            Some(&video_probes[0])
        } else {
            None
        }
    });

    let mut timeline = clip_miner::assemble_human_edit_from_sheet(
        &sheet,
        &video_probes,
        effective_audio_probe,
        Some(&audio_analysis),
        style_preset,
        selected_indices,
        target_sec,
    );

    if let Some(plan) = &curated {
        if let Some(name) = &plan.sequence_name {
            if !name.trim().is_empty() {
                timeline.name = name.trim().to_string();
            }
        }
        if !plan.hook_captions.is_empty() {
            let step_dur = (timeline.duration_sec / plan.hook_captions.len().max(1) as f64).min(3.0);
            timeline.captions = plan
                .hook_captions
                .iter()
                .enumerate()
                .map(|(i, txt)| CaptionCue {
                    index: i + 1,
                    start_sec: (i as f64 * step_dur * 1000.0).round() / 1000.0,
                    end_sec: (((i + 1) as f64 * step_dur).min(timeline.duration_sec) * 1000.0).round() / 1000.0,
                    text: txt.clone(),
                    style: Some(style_preset.to_string()),
                })
                .collect();
        }
    }

    // Attach Auto-SFX track (A2)
    let sfx_bank = sfx::ensure_sfx_bank(&ctx.project_root);
    let (sfx_assets, sfx_track) = sfx::build_sfx_audio_track(&timeline, style_preset, &sfx_bank);
    timeline.assets.extend(sfx_assets);
    if let Some(track) = sfx_track {
        timeline.audio_tracks.push(track);
    }

    // Extract keyframes for up to 12 V1 clips so the monitor filmstrip shows the curated shots
    let kf_dir = job_dir.join("keyframes");
    tokio::fs::create_dir_all(&kf_dir).await?;
    let mut keyframe_urls = Vec::new();
    if let Some(v1) = timeline.video_tracks.first() {
        for (idx, clip) in v1.clips.iter().take(12).enumerate() {
            if let Some(asset) = timeline.assets.iter().find(|a| a.id == clip.asset_id) {
                let mid = (clip.source_in_sec + clip.source_out_sec) * 0.5;
                let kf_file = format!("shot_{:03}.jpg", idx);
                let kf_path = kf_dir.join(&kf_file);
                let res = Command::new("ffmpeg")
                    .args([
                        "-y",
                        "-v",
                        "error",
                        "-ss",
                        &format!("{:.3}", mid),
                        "-i",
                        &asset.path,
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
                        keyframe_urls.push(format!("/api/jobs/{}/keyframes/{}", ctx.job_id, kf_file));
                    }
                }
            }
        }
    }

    ctx.update_step(
        "assemble",
        StepStatus::Done,
        100,
        Some(format!(
            "{} cuts • {} audio tracks • 1080×1920 60fps",
            timeline.video_tracks.first().map(|t| t.clips.len()).unwrap_or(0),
            timeline.audio_tracks.len()
        )),
    )
    .await;

    // Step 6: Render 2026 Multi-Layer 60fps VFX MP4 Preview + Export Premiere XML & After Effects JSX
    ctx.update_step("render", StepStatus::Working, 40, Some("Rendering 60fps 2026 VFX MP4 (collage, text-matte, RGB split, speed ramps)".into())).await;

    let beat_drop_sec = timeline
        .markers
        .iter()
        .find(|m| {
            let l = m.name.to_lowercase();
            l.contains("drop") || l.contains("impact") || l.contains("scare")
        })
        .map(|m| m.time_sec)
        .unwrap_or_else(|| (timeline.duration_sec * 0.28).clamp(2.5, 6.0));

    let title_matte_text = derive_title_matte(&req.message, &timeline.name, style_preset);
    let subtitle_hook = curated
        .as_ref()
        .and_then(|c| c.hook_captions.first().cloned())
        .or_else(|| hook_quotes.first().map(|q| q.text.clone()))
        .unwrap_or_else(|| match style_preset {
            "horror_edit" => "Do not look behind you.".to_string(),
            "dark_psychology" => "Stay silent. Watch everything.".to_string(),
            "ai_pov" => "You wake up in another century.".to_string(),
            _ => "No evil shall escape my sight.".to_string(),
        });

    let sfx_cues_planned = sfx::plan_sfx_cues(&timeline, style_preset, &sfx_bank);
    let rendered_mp4 = render_vfx_preview(
        &ctx.project_root,
        job_dir,
        &timeline,
        style_preset,
        &title_matte_text,
        &subtitle_hook,
        beat_drop_sec,
        &audio_analysis.beats_sec,
        &sfx_cues_planned,
    )
    .await;

    let preview_for_ui = rendered_mp4.as_deref().unwrap_or(primary_path.as_path());
    let exports = write_all_exports(
        &ctx.project_root,
        job_dir,
        &timeline,
        style_preset,
        Some(preview_for_ui),
    )
    .await?;

    let rendered_ok = rendered_mp4.is_some();
    ctx.update_step(
        "render",
        StepStatus::Done,
        100,
        Some(if rendered_ok {
            "60fps VFX MP4 + Premiere XML + AE JSX ready".into()
        } else {
            "Premiere XML + AE JSX ready".into()
        }),
    )
    .await;

    let summary = serde_json::json!({
        "style": style_preset,
        "bpm": audio_analysis.bpm,
        "beats": audio_analysis.beats_sec.len(),
        "shots": timeline.video_tracks.first().map(|t| t.clips.len()).unwrap_or(0),
        "hero_candidates_mined": sheet.candidates.len(),
        "shot_sheet_tokens_est": est_tokens,
        "duration_sec": timeline.duration_sec,
        "resolution": format!("{}x{}", timeline.width, timeline.height),
        "fps": timeline.fps,
        "director_used": director_used,
        "director_notes": curated.as_ref().and_then(|c| c.director_notes.clone()),
        "rendered_vfx_mp4": rendered_ok,
        "title_matte": title_matte_text,
        "subtitle_hook": subtitle_hook,
        "contact_sheet": contact_sheet_url,
        "motion_sheet": motion_sheet_url,
        "keyframes": keyframe_urls,
    });

    let msg = format!(
        "Rendered 2026 multi-layer **{}** edit (`{}`) with footage-inside-text matte (`{}`), 3-panel triptych, Bezier velocity ramps, RGB split, whip-blur & Auto-SFX (~{} Shot Sheet tokens). Play it in the monitor now or export **Premiere .xml** / **AE .jsx**.",
        style_preset, timeline.name, title_matte_text, est_tokens
    );

    Ok((timeline, exports, summary, msg))
}

fn derive_title_matte(prompt: &str, seq_name: &str, style_preset: &str) -> String {
    let lower = prompt.to_lowercase();
    if lower.contains("lantern") {
        return "LANTERNS".to_string();
    }
    if lower.contains("batman") {
        return "VENGEANCE".to_string();
    }
    if lower.contains("chess") {
        return "CHECKMATE".to_string();
    }
    if lower.contains("dune") {
        return "ARRIVAL".to_string();
    }
    match style_preset {
        "horror_edit" => "DREAD".to_string(),
        "dark_psychology" => "SILENCE".to_string(),
        "ai_pov" => "REBORN".to_string(),
        _ => seq_name
            .split('_')
            .next()
            .filter(|s| s.len() >= 3)
            .unwrap_or("CINEMA")
            .to_uppercase(),
    }
}

async fn render_vfx_preview(
    project_root: &Path,
    job_dir: &Path,
    timeline: &TimelineIR,
    style_preset: &str,
    title_matte_text: &str,
    subtitle_hook: &str,
    beat_drop_sec: f64,
    beats_sec: &[f64],
    sfx_cues: &[sfx::PlannedSfxCue],
) -> Option<PathBuf> {
    let script = project_root
        .join("backend")
        .join("scripts")
        .join("vfx_compositor.py");
    if !script.exists() {
        return None;
    }
    let exp_dir = job_dir.join("exports");
    let _ = tokio::fs::create_dir_all(&exp_dir).await;
    let spec_path = job_dir.join("vfx_spec.json");
    let safe_name: String = timeline
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let out_mp4 = exp_dir.join(format!("{}_2026_VFX.mp4", safe_name));

    let sfx_json: Vec<serde_json::Value> = sfx_cues
        .iter()
        .map(|c| {
            serde_json::json!({
                "path": c.path,
                "start_sec": c.start_sec,
                "volume_db": c.volume_db,
            })
        })
        .collect();

    let spec = serde_json::json!({
        "timeline": timeline,
        "style_preset": style_preset,
        "title_matte_text": title_matte_text,
        "subtitle_hook": subtitle_hook,
        "beat_drop_sec": beat_drop_sec,
        "beats_sec": beats_sec,
        "sfx_cues": sfx_json,
        "width": 720,
        "height": 1280,
        "fps": 60,
        "fast_preview": true
    });

    if tokio::fs::write(&spec_path, serde_json::to_string_pretty(&spec).ok()?)
        .await
        .is_err()
    {
        return None;
    }

    let output = Command::new("python")
        .args([
            script.to_string_lossy().as_ref(),
            spec_path.to_string_lossy().as_ref(),
            out_mp4.to_string_lossy().as_ref(),
        ])
        .output()
        .await
        .ok()?;

    if output.status.success() && out_mp4.exists() {
        Some(out_mp4)
    } else {
        tracing::warn!(
            "vfx_compositor failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        None
    }
}

async fn run_external_or_storyboard_skill(
    ctx: &SkillRunContext,
    job_dir: &Path,
    skill: &SkillManifest,
    req: &ChatRunRequest,
    llm_plan: Option<serde_json::Value>,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;
    ctx.update_step("plan", StepStatus::Working, 40, Some(format!("Loading skill '{}'", skill.name))).await;
    ctx.update_step("plan", StepStatus::Done, 100, Some(skill.slash_command.clone())).await;

    ctx.update_step("execute", StepStatus::Working, 40, Some("Executing skill handler".into())).await;

    let timeline = if let Some(script_path) = &skill.entry_script {
        let payload = serde_json::json!({
            "prompt": req.message,
            "media_urls": req.media_urls,
            "local_files": req.local_files,
            "options": req.options,
            "skill_dir": skill.source_dir,
            "job_dir": job_dir.to_string_lossy(),
            "llm_plan": llm_plan,
        });
        run_polyglot_handler(Path::new(script_path), &payload).await?
    } else {
        build_storyboard_timeline(skill, req, llm_plan).await?
    };

    ctx.update_step(
        "execute",
        StepStatus::Done,
        100,
        Some(format!(
            "{} video tracks • {} captions",
            timeline.video_tracks.len(),
            timeline.captions.len()
        )),
    )
    .await;

    ctx.update_step("export", StepStatus::Working, 75, Some("Compiling Premiere XML, OTIO & SRT".into())).await;
    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, "match_cut", None).await?;
    ctx.update_step("export", StepStatus::Done, 100, Some("Premiere timeline ready".into())).await;

    let summary = serde_json::json!({
        "skill": skill.id,
        "video_tracks": timeline.video_tracks.len(),
        "audio_tracks": timeline.audio_tracks.len(),
        "captions": timeline.captions.len(),
        "duration_sec": timeline.duration_sec,
    });
    let msg = format!(
        "Skill **{}** generated a {:.1}s multi-track Premiere Pro timeline (`{}`).",
        skill.name, timeline.duration_sec, timeline.name
    );

    Ok((timeline, exports, summary, msg))
}

async fn run_polyglot_handler(script_path: &Path, input: &serde_json::Value) -> Result<TimelineIR> {
    let ext = script_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    let (program, args): (&str, Vec<String>) = match ext.as_str() {
        "py" => ("python", vec![script_path.to_string_lossy().to_string()]),
        "ts" | "js" => ("bun", vec!["run".into(), script_path.to_string_lossy().to_string()]),
        "ps1" => (
            "powershell",
            vec!["-ExecutionPolicy".into(), "Bypass".into(), "-File".into(), script_path.to_string_lossy().to_string()],
        ),
        _ => bail!("Unsupported skill handler extension: .{}", ext),
    };

    let mut child = Command::new(program)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to spawn {} for skill script {:?}", program, script_path))?;

    if let Some(mut stdin) = child.stdin.take() {
        let bytes = serde_json::to_vec(input)?;
        stdin.write_all(&bytes).await?;
    }

    let output = child.wait_with_output().await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("Skill handler {:?} failed: {}", script_path, stderr.trim());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let timeline: TimelineIR = serde_json::from_str(stdout.trim())
        .with_context(|| format!("Skill handler {:?} did not return valid TimelineIR JSON", script_path))?;
    Ok(timeline)
}

async fn build_storyboard_timeline(
    skill: &SkillManifest,
    req: &ChatRunRequest,
    llm_plan: Option<serde_json::Value>,
) -> Result<TimelineIR> {
    let mut assets = Vec::new();
    for (i, f) in req.local_files.iter().enumerate() {
        let p = Path::new(f);
        if p.exists() {
            if let Ok(pr) = downloader::probe_media(p).await {
                assets.push(assembler::probe_to_asset(&format!("asset-{}", i + 1), &pr));
            }
        }
    }
    if assets.is_empty() {
        assets.push(MediaAsset {
            id: "asset-placeholder-1".to_string(),
            name: "Scene_Placeholder.mp4".to_string(),
            path: "C:/CutCraft/placeholders/Scene_Placeholder.mp4".to_string(),
            media_type: MediaType::Placeholder,
            duration_sec: 60.0,
            fps: 30.0,
            width: 1080,
            height: 1920,
            has_audio: true,
            sample_rate: 48000,
            audio_channels: 2,
        });
    }

    // Build scenes from LLM plan beats or prompt sentences
    let scenes: Vec<String> = llm_plan
        .as_ref()
        .and_then(|v| v["scenes"].as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            let parts: Vec<String> = req
                .message
                .split(['.', '\n', '!'])
                .map(|s| s.trim().to_string())
                .filter(|s| s.len() > 3)
                .collect();
            if parts.is_empty() {
                vec![
                    "Hook: Establishing 3D city shot".to_string(),
                    "Action: Character reaction cut".to_string(),
                    "Punchline: Zoom-in payoff".to_string(),
                ]
            } else {
                parts
            }
        });

    let mut v1_clips = Vec::new();
    let mut captions = Vec::new();
    let mut markers = Vec::new();
    let mut cursor = 0.0f64;

    for (idx, line) in scenes.iter().enumerate() {
        let dur = 2.5f64;
        let asset = &assets[idx % assets.len()];
        v1_clips.push(ClipItem {
            id: format!("v1-scene-{}", idx + 1),
            name: format!("Scene_{:02}", idx + 1),
            asset_id: asset.id.clone(),
            start_sec: cursor,
            end_sec: cursor + dur,
            source_in_sec: 0.0,
            source_out_sec: dur.min(asset.duration_sec),
            speed: 1.0,
            motion: Some(MotionTransform {
                scale: 100.0,
                center_x: 0.0,
                center_y: 0.0,
                rotation: 0.0,
                scale_keyframes: Vec::new(),
                position_keyframes: Vec::new(),
            }),
            opacity: Some(100.0),
            volume_db: None,
            label: Some("Mango".to_string()),
            notes: Some(line.clone()),
            linked_clip_id: None,
        });
        captions.push(CaptionCue {
            index: idx + 1,
            start_sec: cursor,
            end_sec: cursor + dur,
            text: line.clone(),
            style: Some("reel_bold_center".to_string()),
        });
        markers.push(TimelineMarker {
            name: format!("Scene {:02}", idx + 1),
            comment: line.clone(),
            time_sec: cursor,
            color: "green".to_string(),
        });
        cursor += dur;
    }

    Ok(TimelineIR {
        id: Uuid::new_v4().to_string(),
        name: format!("CutCraft_{}", skill.id.replace('-', "_")),
        width: 1080,
        height: 1920,
        fps: 30.0,
        ntsc: false,
        sample_rate: 48000,
        duration_sec: cursor.max(1.0),
        assets,
        video_tracks: vec![Track {
            index: 1,
            name: "V1 - Storyboard".to_string(),
            clips: v1_clips,
            transitions: Vec::new(),
        }],
        audio_tracks: Vec::new(),
        captions,
        markers,
        metadata: HashMap::new(),
    })
}

/// Resolves the primary reference media (URL via yt-dlp or first local file) + optional replacement clips.
async fn resolve_media_inputs(req: &ChatRunRequest, job_dir: &Path) -> Result<(PathBuf, Vec<PathBuf>)> {
    let url = req
        .media_urls
        .first()
        .cloned()
        .or_else(|| extract_first_url(&req.message));

    if let Some(u) = url {
        let dl_dir = job_dir.join("download");
        let ref_path = downloader::download_url(&u, &dl_dir).await?;
        let replacements: Vec<PathBuf> = req
            .local_files
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect();
        return Ok((ref_path, replacements));
    }

    let existing: Vec<PathBuf> = req
        .local_files
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect();

    if let Some((first, rest)) = existing.split_first() {
        return Ok((first.clone(), rest.to_vec()));
    }

    bail!("Please paste a reference video URL (Instagram/TikTok/YouTube) or attach a local video file.")
}

pub fn extract_first_url(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let cleaned = token.trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | ',' | ')' | '('));
        if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
            return Some(cleaned.to_string());
        }
    }
    None
}

pub async fn write_all_exports(
    project_root: &Path,
    job_dir: &Path,
    timeline: &TimelineIR,
    style_preset: &str,
    preview_video: Option<&Path>,
) -> Result<JobExports> {
    let exp_dir = job_dir.join("exports");
    tokio::fs::create_dir_all(&exp_dir).await?;

    let safe_name: String = timeline
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();

    let xml_path = exp_dir.join(format!("{}.xml", safe_name));
    let ae_jsx_path = exp_dir.join(format!("{}.ae.jsx", safe_name));
    let otio_path = exp_dir.join(format!("{}.otio", safe_name));
    let json_path = exp_dir.join(format!("{}.timeline.json", safe_name));
    let srt_path = exp_dir.join(format!("{}.srt", safe_name));
    let jsx_path = exp_dir.join(format!("{}.jsx", safe_name));

    let sfx_bank = sfx::ensure_sfx_bank(project_root);
    let xml_str = fcp7_xml::export_fcp7_xml(timeline);
    let ae_str = after_effects::export_after_effects_jsx(timeline, style_preset, &sfx_bank);
    let otio_str = otio::export_otio_json(timeline);
    let json_str = serde_json::to_string_pretty(timeline)?;

    tokio::fs::write(&xml_path, &xml_str).await?;
    tokio::fs::write(&ae_jsx_path, &ae_str).await?;
    tokio::fs::write(&otio_path, &otio_str).await?;
    tokio::fs::write(&json_path, &json_str).await?;

    let srt_opt = if !timeline.captions.is_empty() {
        let srt_str = srt::export_srt(&timeline.captions);
        tokio::fs::write(&srt_path, &srt_str).await?;
        Some(downloader::strip_win_prefix(&srt_path))
    } else {
        None
    };

    let xml_clean = downloader::strip_win_prefix(&xml_path);
    let jsx_str = extendscript::export_extendscript(timeline, &xml_clean, srt_opt.as_deref());
    tokio::fs::write(&jsx_path, &jsx_str).await?;

    Ok(JobExports {
        premiere_xml: Some(xml_clean),
        after_effects_jsx: Some(downloader::strip_win_prefix(&ae_jsx_path)),
        otio_json: Some(downloader::strip_win_prefix(&otio_path)),
        extendscript_jsx: Some(downloader::strip_win_prefix(&jsx_path)),
        captions_srt: srt_opt,
        timeline_json: Some(downloader::strip_win_prefix(&json_path)),
        preview_video: preview_video.map(downloader::strip_win_prefix),
        final_video: None,
    })
}

// =====================================================================================
// Universal seamless edit pipeline (any footage x any style)
// =====================================================================================

fn resolve_edit_style(pipeline: &str, req: &ChatRunRequest) -> &'static edit_planner::EditStyle {
    if let Some(s) = req.options.get("style").and_then(|v| v.as_str()) {
        return edit_planner::style_by_id(s);
    }
    if let Some(s) = pipeline.strip_prefix("edit:") {
        return edit_planner::style_by_id(s);
    }
    edit_planner::style_by_id(edit_planner::infer_style(&req.message).unwrap_or("velocity"))
}

fn opt_str<'a>(req: &'a ChatRunRequest, key: &str) -> Option<&'a str> {
    req.options.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

async fn download_music(url: &str, out_dir: &Path) -> Result<PathBuf> {
    tokio::fs::create_dir_all(out_dir).await?;
    let template = out_dir.join("music.%(ext)s");
    let output = Command::new("yt-dlp")
        .args(["--no-playlist", "-x", "--audio-format", "m4a", "-o"])
        .arg(&template)
        .arg(url)
        .output()
        .await
        .context("Failed to spawn yt-dlp for music")?;
    if !output.status.success() {
        bail!("yt-dlp (music) failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    let mut entries = tokio::fs::read_dir(out_dir).await?;
    while let Some(e) = entries.next_entry().await? {
        let p = e.path();
        if p.file_stem().map(|s| s == "music").unwrap_or(false) {
            return Ok(p);
        }
    }
    bail!("music download produced no file")
}

async fn run_universal_edit(
    ctx: &SkillRunContext,
    job_dir: &Path,
    req: &ChatRunRequest,
    style: &'static edit_planner::EditStyle,
) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    tokio::fs::create_dir_all(job_dir).await?;

    // ---- 1. ingest ---------------------------------------------------------------
    ctx.update_step("ingest", StepStatus::Working, 20, Some(format!("{} edit · loading media", style.label))).await;
    let mut video_probes: Vec<VideoProbe> = Vec::new();
    let mut music_probe: Option<VideoProbe> = None;
    let mut subtitle_paths: Vec<PathBuf> = Vec::new();
    for f in &req.local_files {
        let p = PathBuf::from(f);
        if !p.exists() {
            continue;
        }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if matches!(ext.as_str(), "srt" | "vtt" | "lrc") {
            if !subtitle_paths.contains(&p) {
                subtitle_paths.push(p);
            }
            continue;
        }
        if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp") {
            video_probes.push(VideoProbe {
                path: downloader::strip_win_prefix(&p),
                filename: p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                width: 1080,
                height: 1920,
                fps: 0.0,
                duration_sec: 0.0,
                has_audio: false,
                sample_rate: 0,
                audio_channels: 0,
                codec: ext.clone(),
            });
            continue;
        }
        if let Ok(pr) = downloader::probe_media(&p).await {
            if matches!(ext.as_str(), "mp3" | "wav" | "m4a" | "aac" | "ogg" | "flac" | "opus") || pr.width == 0 {
                music_probe = Some(pr);
            } else {
                for suffix in ["en.srt", "srt", "en.vtt", "vtt"] {
                    let cand = p.with_extension(suffix);
                    if cand.exists() && !subtitle_paths.contains(&cand) {
                        subtitle_paths.push(cand);
                    }
                }
                video_probes.push(pr);
            }
        }
    }
    if let Some(mu) = opt_str(req, "music_url") {
        ctx.update_step("ingest", StepStatus::Working, 45, Some("Downloading music".into())).await;
        let mp = download_music(mu, &job_dir.join("music")).await?;
        music_probe = Some(downloader::probe_media(&mp).await?);
    }
    let footage_urls: Vec<String> = if req.media_urls.is_empty() {
        extract_first_url(&req.message).into_iter().collect()
    } else {
        req.media_urls.clone()
    };
    for (i, u) in footage_urls.iter().enumerate().take(4) {
        if Some(u.as_str()) == opt_str(req, "music_url") {
            continue;
        }
        ctx.update_step("ingest", StepStatus::Working, 55, Some(format!("Downloading {}", u))).await;
        let dl = downloader::download_url(u, &job_dir.join(format!("download_{}", i))).await?;
        video_probes.push(downloader::probe_media(&dl).await?);
    }
    if video_probes.is_empty() {
        bail!("Attach clips (or send them from MovieBox / paste a link) to build a {} edit.", style.label);
    }
    let mut sub_lines: Vec<subtitles::TimedLine> = Vec::new();
    for sp in &subtitle_paths {
        if let Ok(lines) = subtitles::parse_subtitles_file(sp) {
            sub_lines.extend(lines);
        }
    }
    let hook_quotes = subtitles::extract_hook_quotes(&sub_lines, 6);
    ctx.update_step(
        "ingest",
        StepStatus::Done,
        100,
        Some(format!(
            "{} clip(s){}{}",
            video_probes.len(),
            if music_probe.is_some() { " · music" } else { "" },
            if sub_lines.is_empty() { String::new() } else { format!(" · {} sub lines", sub_lines.len()) }
        )),
    )
    .await;

    // ---- 2. mine -------------------------------------------------------------------
    ctx.update_step("mine", StepStatus::Working, 35, Some("Scanning every frame for hero moments".into())).await;
    let real_videos: Vec<VideoProbe> = video_probes.iter().filter(|p| p.duration_sec > 0.05).cloned().collect();
    let sheet = if real_videos.is_empty() {
        clip_miner::ClipSheet { total_source_sec: 0.0, source_count: 0, candidates: vec![] }
    } else {
        // Over-generate 96 coarse candidates so `hero_gate.py` (YuNet + YOLOX + SFace + dHash)
        // can strictly cull coolers, walls, doors, TV screens, and logos without running dry.
        // channel edits need 25-45 *distinct* shots after a strict person/face gate: mine deeper
        let n_mine = if edit_grammar::archetype_for_style(style.id).is_some() { 240 } else { 96 };
        let mut sh = clip_miner::mine_hero_clips(&real_videos, n_mine).await?;
        for c in &mut sh.candidates {
            let path = &real_videos[c.asset_index].path;
            c.asset_index = video_probes.iter().position(|p| &p.path == path).unwrap_or(0);
        }
        let dur_primary = video_probes.first().map(|p| p.duration_sec).unwrap_or(0.0);
        let excluded_windows = subtitles::detect_intro_and_credit_windows(&sub_lines, dur_primary);
        clip_miner::filter_excluded_windows(&mut sh, &excluded_windows);
        sh
    };
    let kf_dir = job_dir.join("keyframes");
    tokio::fs::create_dir_all(&kf_dir).await?;
    let contact_sheet_path = kf_dir.join("contact_sheet.jpg");
    let contact_sheet_url = match subtitles::generate_contact_sheet(&sheet.candidates, &video_probes, &contact_sheet_path).await {
        Ok(Some(_)) => Some(format!("/api/jobs/{}/keyframes/contact_sheet.jpg", ctx.job_id)),
        _ => None,
    };
    let motion_sheet_path = kf_dir.join("motion_sheet.jpg");
    let motion_sheet_url = match subtitles::generate_motion_filmstrip(&sheet.candidates, &video_probes, &motion_sheet_path).await {
        Ok(Some(_)) => Some(format!("/api/jobs/{}/keyframes/motion_sheet.jpg", ctx.job_id)),
        _ => None,
    };
    let mut sheet_images: Vec<String> = Vec::new();
    if contact_sheet_url.is_some() {
        sheet_images.push(contact_sheet_path.to_string_lossy().to_string());
    }
    if motion_sheet_url.is_some() {
        sheet_images.push(motion_sheet_path.to_string_lossy().to_string());
    }
    let mut compact = clip_miner::compact_shot_sheet_prompt(&sheet);
    let dur0 = video_probes.first().map(|p| p.duration_sec).unwrap_or(0.0);
    let script_block = subtitles::format_story_scenes_for_director(&sub_lines, dur0, 3800);
    if !script_block.is_empty() {
        compact.push('\n');
        compact.push_str(&script_block);
    } else {
        let aligned = subtitles::align_subtitles_to_candidates(&sheet.candidates, &sub_lines);
        let quotes: Vec<String> = aligned
            .iter()
            .enumerate()
            .filter_map(|(i, q)| q.as_ref().map(|t| format!("#{:02}: \"{}\"", i, t)))
            .take(10)
            .collect();
        if !quotes.is_empty() {
            compact.push_str("\nDIALOGUE HOOKS:\n");
            compact.push_str(&quotes.join("\n"));
        }
    }
    ctx.update_step(
        "mine",
        StepStatus::Done,
        100,
        Some(format!("{} hero moments from {:.0}s of footage", sheet.candidates.len(), sheet.total_source_sec)),
    )
    .await;

    // ---- 3. beats & drop -----------------------------------------------------------
    ctx.update_step("beats", StepStatus::Working, 40, Some("Analyzing music: BPM, beat grid, drop".into())).await;
    let music_mode = opt_str(req, "music_mode").unwrap_or("auto");
    let channel_arch = edit_grammar::archetype_for_style(style.id);
    let channel_dna = channel_arch.map(|_| edit_grammar::load_dna(&ctx.project_root));
    let bed_style: String = channel_arch
        .and_then(|a| channel_dna.as_ref().and_then(|d| d["archetypes"][a]["beat_style"].as_str().map(String::from)))
        .unwrap_or_else(|| style.id.to_string());
    let mut builtin_beat_info: Option<(f64, f64)> = None;
    let show_hint = video_probes
        .first()
        .map(|p| p.filename.clone())
        .unwrap_or_default();
    let bed = if music_probe.is_some() {
        music_probe.clone()
    } else if music_mode == "original" {
        video_probes
            .iter()
            .filter(|p| p.has_audio && p.duration_sec > 4.0)
            .max_by(|a, b| a.duration_sec.total_cmp(&b.duration_sec))
            .cloned()
    } else if let Some((beat_path, beat_bpm, beat_drop)) = channel_arch
        .and_then(|a| {
            // channel edits: archetype + BPM + mood, rotated, never a reference edit's song
            let av = &channel_dna.as_ref()?["archetypes"][a];
            let rng = (av["bpm_range"][0].as_f64().unwrap_or(90.0), av["bpm_range"][1].as_f64().unwrap_or(160.0));
            let moods: Vec<String> = av["moods"].as_array().map(|m| m.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let picked = sfx::pick_beat_for_archetype(&ctx.project_root, &bed_style, rng, &moods);
            if let Some((_, _, _, id)) = &picked {
                tracing::info!("channel edit beat bed: {} (archetype {})", id, a);
            }
            picked.map(|(p, b, d, _)| (p, b, d))
        })
        .or_else(|| sfx::ensure_beat_bed_for_style_and_show(&ctx.project_root, &bed_style, &show_hint))
    {
        builtin_beat_info = Some((beat_bpm, beat_drop));
        downloader::probe_media(Path::new(&beat_path)).await.ok()
    } else {
        video_probes
            .iter()
            .filter(|p| p.has_audio && p.duration_sec > 4.0)
            .max_by(|a, b| a.duration_sec.total_cmp(&b.duration_sec))
            .cloned()
    };
    let (analysis, drop_song) = match &bed {
        Some(b) => {
            let path = PathBuf::from(&b.path);
            let mut an = audio::analyze_audio(&path, b.duration_sec).await?;
            let detected_drop = match audio::energy_envelopes(&path).await {
                Ok((full, bass)) => audio::detect_drop_sec(&full, &bass, &an.beats_sec, 2.5),
                Err(_) => None,
            };
            if let Some((beat_bpm, beat_drop)) = builtin_beat_info {
                // Anchor to verified real-song catalog BPM & drop when song analysis half/double-times
                if (an.bpm / beat_bpm - 1.0).abs() > 0.35 && (an.bpm / (beat_bpm * 2.0) - 1.0).abs() > 0.15 {
                    an.bpm = beat_bpm;
                }
                (an, Some(beat_drop))
            } else {
                (an, detected_drop)
            }
        }
        None => (
            crate::models::AudioAnalysis {
                bpm: 120.0,
                beats_sec: (1..240).map(|i| i as f64 * 0.5).collect(),
                strong_onsets_sec: vec![],
                speech_segments: vec![],
                silence_segments: vec![],
                duration_sec: 120.0,
            },
            None,
        ),
    };
    ctx.update_step(
        "beats",
        StepStatus::Done,
        100,
        Some(format!(
            "{:.0} BPM{}",
            analysis.bpm,
            drop_song.map(|d| format!(" · drop at {:.1}s in the track", d)).unwrap_or_default()
        )),
    )
    .await;

    if let (Some(arch), Some(dna)) = (channel_arch, channel_dna.as_ref()) {
        return run_channel_edit(ChannelEditArgs {
            ctx,
            job_dir,
            req,
            style,
            archetype: arch,
            dna,
            video_probes: &video_probes,
            sheet: &sheet,
            sub_lines: &sub_lines,
            bed: bed.as_ref(),
            analysis: &analysis,
            drop_song,
        })
        .await;
    }

    // ---- 4. director ---------------------------------------------------------------
    ctx.update_step("curate", StepStatus::Working, 50, Some("Choosing shot order".into())).await;
    let target_opt = req.options.get("duration_sec").and_then(|v| v.as_f64());
    let curated = if sheet.candidates.is_empty() {
        None
    } else {
        crate::agent::runtime::curate_clip_sheet(
            req,
            &compact,
            &format!("{} ({})", style.id, style.tagline),
            analysis.bpm,
            target_opt.unwrap_or(style.target_sec),
            &sheet_images,
            &ctx.config,
            &ctx.job_id,
            Some(&ctx.usage),
        )
        .await
    };
    ctx.update_step(
        "curate",
        StepStatus::Done,
        100,
        Some(if curated.is_some() { "AI director picked the order".into() } else { "Ranked by drama & motion".into() }),
    )
    .await;

    // ---- 5. plan -------------------------------------------------------------------
    ctx.update_step("assemble", StepStatus::Working, 60, Some("Cutting on the beat & designing transitions".into())).await;
    let target = target_opt
        .or_else(|| curated.as_ref().and_then(|c| c.target_duration_sec))
        .unwrap_or(style.target_sec)
        .clamp(6.0, 180.0);
    let sfx_bank = sfx::ensure_sfx_bank(&ctx.project_root);
    let seq_name = curated
        .as_ref()
        .and_then(|c| c.sequence_name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| format!("CutCraft_{}_Edit", style.label.split_whitespace().next().unwrap_or("Seamless")));
    let dialogue_hook = req
        .options
        .get("dialogue_hook")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            music_mode != "beat"
                && (!sub_lines.is_empty() || video_probes.iter().any(|p| p.has_audio))
        });
    let excluded_ref_quotes = subtitles::load_excluded_ref_quotes(&ctx.project_root, &show_hint);
    let mut story_beats: Vec<subtitles::DialogueBeat> = curated
        .as_ref()
        .map(|c| {
            c.story_beats
                .iter()
                .filter_map(|sb| {
                    let st = sb.start_sec.max(0.0);
                    let max_en = if dur0 > 10.0 { dur0 - 1.2 } else { dur0 };
                    let en = if dur0 > 0.5 { sb.end_sec.min(max_en) } else { sb.end_sec };
                    let d = en - st;
                    if d < 1.8 || d > 48.0 || (dur0 > 10.0 && sb.end_sec > dur0 - 1.0) {
                        return None;
                    }
                    let txt = sub_lines
                        .iter()
                        .filter(|l| l.end_sec >= st && l.start_sec <= en)
                        .map(|l| l.text.trim())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if subtitles::overlaps_excluded_quote(&txt, &excluded_ref_quotes) {
                        return None;
                    }
                    Some(subtitles::DialogueBeat {
                        start_sec: st,
                        end_sec: en,
                        duration_sec: d,
                        text: txt,
                        score: 10.0,
                        is_exchange: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if story_beats.is_empty() {
        // Default to Viral Scene-Edit ratio: ONE full 26s-44s continuous scene (80-86% of edit)
        // followed by a tight 7.5s hero drop payoff (NOT 30 seconds of endless flashing clips!)
        let max_sc = (target - 7.5).clamp(26.0, 46.0);
        if let Some(viral_scene) = subtitles::extract_viral_scene_to_drop(
            &sub_lines,
            dur0,
            max_sc,
            &excluded_ref_quotes,
        ) {
            story_beats.push(viral_scene);
        } else {
            story_beats = subtitles::extract_story_beats(&sub_lines, dur0, 6);
        }
    }
    // Cap post-drop montage to a tight 7.5s-8.5s payoff burst in single-scene dialogue mode
    let target = if dialogue_hook && story_beats.len() == 1 && story_beats[0].duration_sec >= 14.0 {
        (story_beats[0].duration_sec + 8.0).clamp(24.0, 58.0)
    } else {
        target
    };
    // Run ML Hero-Shot Quality Gate (`hero_gate.py`: YuNet + YOLOX + SFace + dHash) so zero
    // coolers, fridges, doors, TV news screens, or walls survive into the montage pool!
    let (ds, de) = story_beats.first().map(|b| (b.start_sec, b.end_sec)).unwrap_or((-1.0, -1.0));
    let gated_sheet = run_hero_gate(&ctx.project_root, job_dir, &video_probes, &sheet, ds, de, false).await;
    let sheet = gated_sheet;
    let effective_drop_ratio = if dialogue_hook
        && story_beats.len() == 1
        && story_beats[0].duration_sec >= 8.0
    {
        ((story_beats[0].duration_sec + 0.60).clamp(8.5, (target - 6.0).max(8.5)) / target).clamp(0.22, 0.88)
    } else {
        style.drop_ratio
    };
    let offset = bed
        .as_ref()
        .map(|b| edit_planner::choose_music_offset(b.duration_sec, drop_song, target, effective_drop_ratio))
        .unwrap_or(0.0);
    let framing_override = opt_str(req, "framing");
    let animation_level = opt_str(req, "animation_level");
    let caption_anim = opt_str(req, "caption_anim");
    // Only render top header / bottom watermark if explicitly requested; default frames stay clean
    let top_title = opt_str(req, "top_title");
    let bottom_tag = opt_str(req, "bottom_tag");
    let selected_for_plan = if curated.is_some() && sheet.candidates.first().map(|c| c.gate.as_str()) != Some("PASS_FACE") {
        curated.as_ref().map(|c| c.selected_indices.as_slice())
    } else {
        None
    };
    let mut timeline = edit_planner::plan_edit(edit_planner::PlanInputs {
        sheet: &sheet,
        probes: &video_probes,
        music: bed.as_ref().map(|b| edit_planner::MusicBed { probe: b, offset_sec: offset, drop_song_sec: drop_song }),
        analysis: &analysis,
        style,
        selected: selected_for_plan,
        target_sec: target,
        sfx: &sfx_bank,
        name: seq_name,
        dialogue_hook,
        framing_override,
        animation_level,
        top_title,
        bottom_tag,
        caption_anim,
        story_beats: &story_beats,
    });
    if let Some(bw) = req.options.get("bw_post_drop").and_then(|v| v.as_bool()) {
        if let Some(fx_obj) = timeline.metadata.get_mut("fx").and_then(|v| v.as_object_mut()) {
            fx_obj.insert("bw_post_drop".to_string(), serde_json::json!(bw));
        }
    }

    // Captions: explicit option > exact V1-to-SRT lip-synced spoken lines > curator fallback
    let captions_mode = opt_str(req, "captions_mode").unwrap_or("auto");
    let explicit_captions: Vec<String> = opt_str(req, "captions")
        .map(|s| s.split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    if !captions_mode.eq_ignore_ascii_case("none")
        && req.options.get("captions_off").and_then(|v| v.as_bool()) != Some(true)
    {
        let max_words_per_pop = if matches!(style.id, "velocity" | "anime" | "hype" | "meme") {
            3usize
        } else {
            4usize
        };
        let mut synced_cues: Vec<(f64, f64, String)> = Vec::new();
        if explicit_captions.is_empty() && !sub_lines.is_empty() && dialogue_hook {
            if let Some(v1) = timeline.video_tracks.first() {
                // Merge contiguous spoken V1 cuts before mapping SRT so split dialogue scenes chunk once cleanly
                let mut merged_runs: Vec<(f64, f64, f64, f64, f64)> = Vec::new();
                for clip in &v1.clips {
                    let is_dlg_clip = clip
                        .label
                        .as_deref()
                        .map(|l| l.contains("dialogue"))
                        .unwrap_or(false)
                        || timeline.audio_tracks.iter().any(|t| {
                            t.name.contains("Dialogue")
                                && t.clips.iter().any(|a| {
                                    clip.start_sec >= a.start_sec - 0.05
                                        && clip.end_sec <= a.end_sec + 0.05
                                })
                        });
                    if !is_dlg_clip || clip.asset_id != "asset-src-0" {
                        continue;
                    }
                    if let Some(last) = merged_runs.last_mut() {
                        if (last.1 - clip.start_sec).abs() < 0.05
                            && (last.3 - clip.source_in_sec).abs() < 0.08
                            && (last.4 - clip.speed).abs() < 0.05
                        {
                            last.1 = clip.end_sec;
                            last.3 = clip.source_out_sec;
                            continue;
                        }
                    }
                    merged_runs.push((
                        clip.start_sec,
                        clip.end_sec,
                        clip.source_in_sec,
                        clip.source_out_sec,
                        clip.speed,
                    ));
                }
                for (tl_start, _, src_in, src_out, spd) in merged_runs {
                    for line in subtitles::map_clip_subtitles(
                        src_in,
                        src_out,
                        tl_start,
                        spd,
                        &sub_lines,
                        max_words_per_pop,
                    ) {
                        synced_cues.push((line.start_sec, line.end_sec, line.text));
                    }
                }
            }
        }
        if synced_cues.is_empty() {
            let mut fallback_lines = explicit_captions;
            if fallback_lines.is_empty() && sub_lines.is_empty() {
                if let Some(c) = &curated {
                    fallback_lines = c.hook_captions.clone();
                }
            }
            if fallback_lines.is_empty() && !hook_quotes.is_empty() && !matches!(style.id, "horror") {
                fallback_lines = hook_quotes.iter().take(2).map(|q| q.text.clone()).collect();
            }
            if captions_mode == "hook_only" && fallback_lines.len() > 1 {
                fallback_lines.truncate(1);
            }
            if !fallback_lines.is_empty() {
                let drop = timeline.metadata["fx"]["drop_sec"].as_f64().unwrap_or(timeline.duration_sec * 0.3);
                let hook_end = drop.min(3.2).max(1.2).min(timeline.duration_sec);
                let mut raw_slots: Vec<(f64, f64, String)> = vec![(0.20, hook_end - 0.05, fallback_lines[0].clone())];
                let rest = &fallback_lines[1..];
                if !rest.is_empty() {
                    let span = (timeline.duration_sec - drop - 0.45).max(1.0);
                    let each = (span / rest.len() as f64).min(2.6);
                    for (i, line) in rest.iter().enumerate() {
                        let st = drop + 0.12 + i as f64 * each;
                        raw_slots.push((st, (st + each - 0.08).min(timeline.duration_sec - 0.15), line.clone()));
                    }
                }
                for (st, en, text) in raw_slots {
                    if en <= st + 0.06 {
                        continue;
                    }
                    for ch in subtitles::chunk_caption_phrases(&text, st, en, max_words_per_pop) {
                        synced_cues.push((ch.start_sec, ch.end_sec, ch.text));
                    }
                }
            }
        }
        timeline.captions = synced_cues
            .into_iter()
            .filter(|(s, e, _)| *e > *s + 0.05)
            .enumerate()
            .map(|(i, (s, e, t))| CaptionCue {
                index: i + 1,
                start_sec: (s * 1000.0).round() / 1000.0,
                end_sec: (e * 1000.0).round() / 1000.0,
                text: t,
                style: Some(style.id.to_string()),
            })
            .collect();
    }

    // keyframes for the monitor filmstrip
    let mut keyframe_urls = Vec::new();
    if let Some(v1) = timeline.video_tracks.first() {
        for (idx, clip) in v1.clips.iter().take(14).enumerate() {
            if let Some(asset) = timeline.assets.iter().find(|a| a.id == clip.asset_id) {
                let mid = (clip.source_in_sec + clip.source_out_sec) * 0.5;
                let kf_file = format!("shot_{:03}.jpg", idx);
                let kf_path = kf_dir.join(&kf_file);
                let ok = Command::new("ffmpeg")
                    .args(["-y", "-v", "error", "-ss", &format!("{:.3}", mid), "-i", &asset.path, "-frames:v", "1", "-vf", "scale=360:-2", "-q:v", "5"])
                    .arg(&kf_path)
                    .output()
                    .await
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if ok && kf_path.exists() {
                    keyframe_urls.push(format!("/api/jobs/{}/keyframes/{}", ctx.job_id, kf_file));
                }
            }
        }
    }
    let n_cuts = timeline.video_tracks.first().map(|t| t.clips.len()).unwrap_or(0);
    ctx.update_step(
        "assemble",
        StepStatus::Done,
        100,
        Some(format!("{} shots · {:.1}s · drop @ {:.2}s", n_cuts, timeline.duration_sec, timeline.metadata["fx"]["drop_sec"].as_f64().unwrap_or(0.0))),
    )
    .await;

    // ---- 6. render -----------------------------------------------------------------
    let quality = opt_str(req, "quality").unwrap_or("preview").to_string();
    ctx.update_step("render", StepStatus::Working, 1, Some(format!("Rendering {} ({})", style.label, quality))).await;
    let rendered = render_seamless(ctx, job_dir, &timeline, &quality).await;
    let render_err = rendered.as_ref().err().map(|e| e.to_string());
    let rendered = rendered.ok();
    let preview_for_ui = rendered.clone().unwrap_or_else(|| PathBuf::from(&video_probes[0].path));
    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, style.legacy_preset, Some(&preview_for_ui)).await?;
    ctx.update_step(
        if rendered.is_some() { "render" } else { "render" },
        if rendered.is_some() { StepStatus::Done } else { StepStatus::Failed },
        100,
        Some(match &render_err {
            None => "MP4 + Premiere XML + AE JSX ready".into(),
            Some(e) => format!("Render failed: {}", e.chars().take(160).collect::<String>()),
        }),
    )
    .await;

    let fx = &timeline.metadata["fx"];
    let summary = serde_json::json!({
        "style": style.id,
        "style_label": style.label,
        "bpm": analysis.bpm,
        "drop_sec": fx["drop_sec"],
        "transitions": fx["cuts"].as_array().map(|a| a.iter().filter_map(|c| c["transition"].as_str()).map(String::from).collect::<Vec<_>>()).unwrap_or_default(),
        "shots": n_cuts,
        "hero_candidates_mined": sheet.candidates.len(),
        "overlays": fx["overlays"].as_array().map(|a| a.len()).unwrap_or(0),
        "animation_level": fx["animation_level"],
        "duration_sec": timeline.duration_sec,
        "resolution": if quality == "final" {
            format!("{}x{}", timeline.width, timeline.height)
        } else {
            let pw = 720u32;
            let ph = ((720.0 * timeline.height as f64 / timeline.width.max(1) as f64).round() as u32) & !1;
            format!("{}x{}", pw, ph)
        },
        "fps": 60,
        "director_used": curated.is_some(),
        "director_notes": curated.as_ref().and_then(|c| c.director_notes.clone()),
        "rendered_vfx_mp4": rendered.is_some(),
        "render_error": render_err,
        "quality": quality,
        "contact_sheet": contact_sheet_url,
        "motion_sheet": motion_sheet_url,
        "keyframes": keyframe_urls,
        "music": bed.as_ref().map(|b| b.filename.clone()),
        "music_offset_sec": offset,
    });
    let msg = if rendered.is_some() {
        format!(
            "Your **{}** edit is ready — {} shots cut on a {:.0} BPM grid with the drop at {:.1}s, velocity-matched transitions and sound design. Watch it, download the MP4, or export to Premiere/After Effects.",
            style.label, n_cuts, analysis.bpm, fx["drop_sec"].as_f64().unwrap_or(0.0)
        )
    } else {
        format!(
            "Built the **{}** timeline ({} shots) but the MP4 render failed — the Premiere XML / AE exports are ready. {}",
            style.label,
            n_cuts,
            render_err.unwrap_or_default()
        )
    };
    Ok((timeline, exports, summary, msg))
}

struct ChannelEditArgs<'a> {
    ctx: &'a SkillRunContext,
    job_dir: &'a Path,
    req: &'a ChatRunRequest,
    style: &'static edit_planner::EditStyle,
    archetype: &'static str,
    dna: &'a serde_json::Value,
    video_probes: &'a [VideoProbe],
    sheet: &'a clip_miner::ClipSheet,
    sub_lines: &'a [subtitles::TimedLine],
    bed: Option<&'a VideoProbe>,
    analysis: &'a crate::models::AudioAnalysis,
    drop_song: Option<f64>,
}

/// Builds a low-res labelled proxy reel of the candidate shots (`#NN t=SSSs` burned in, audio
/// kept) so a video-native model (Gemini) can *watch and hear* every option before tagging it.
async fn build_perception_reel(job_dir: &Path, probes: &[VideoProbe], cands: &[clip_miner::HeroCandidate]) -> Option<PathBuf> {
    let dir = job_dir.join("perception");
    tokio::fs::create_dir_all(&dir).await.ok()?;
    let font = "C\\:/Windows/Fonts/arialbd.ttf";
    let mut list = String::new();
    for (i, c) in cands.iter().enumerate().take(48) {
        let Some(p) = probes.get(c.asset_index) else { continue };
        let mid = (c.start_sec + c.end_sec) * 0.5;
        let len = (c.end_sec - c.start_sec).clamp(1.2, 2.6);
        let st = (mid - len * 0.5).max(0.0);
        let seg = dir.join(format!("seg_{:02}.mp4", i));
        let vf = format!(
            "scale=-2:270,fps=10,drawtext=fontfile='{}':text='#{:02}  t={:.0}s':x=8:y=8:fontsize=22:fontcolor=yellow:box=1:boxcolor=black@0.6",
            font, i, mid
        );
        let ok = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-ss", &format!("{:.3}", st), "-t", &format!("{:.3}", len), "-i", &p.path])
            .args(["-vf", &vf, "-af", "aresample=24000", "-ac", "1", "-c:v", "libx264", "-preset", "veryfast", "-crf", "33", "-c:a", "aac", "-b:a", "40k", "-shortest"])
            .arg(&seg)
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            list.push_str(&format!("file '{}'\n", seg.to_string_lossy().replace('\\', "/")));
        }
    }
    if list.is_empty() {
        return None;
    }
    let list_p = dir.join("list.txt");
    tokio::fs::write(&list_p, list).await.ok()?;
    let out = dir.join("perception_reel.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_p)
        .args(["-c", "copy"])
        .arg(&out)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok && out.exists() { Some(out) } else { None }
}

async fn run_channel_edit(a: ChannelEditArgs<'_>) -> Result<(TimelineIR, JobExports, serde_json::Value, String)> {
    let ChannelEditArgs { ctx, job_dir, req, style, archetype, dna, video_probes, sheet, sub_lines, bed, analysis, drop_song } = a;
    let dur0 = video_probes.first().map(|p| p.duration_sec).unwrap_or(0.0);
    let show_hint = video_probes.first().map(|p| p.filename.clone()).unwrap_or_default();

    // ---- 4a. show understanding --------------------------------------------------------------
    ctx.update_step("curate", StepStatus::Working, 15, Some("Understanding the show & characters".into())).await;
    let ref_quotes = subtitles::load_excluded_ref_quotes(&ctx.project_root, &show_hint);
    let allow_web = req.options.get("web_lookup").and_then(|v| v.as_bool()).unwrap_or(true);
    let brief = show_brief::build_show_brief(&ctx.project_root, &show_hint, sub_lines, dur0, &ref_quotes, opt_str(req, "focus_character"), allow_web).await;
    let _ = tokio::fs::write(job_dir.join("show_brief.json"), serde_json::to_string_pretty(&brief).unwrap_or_default()).await;

    // ---- 4b. hero gate + perception -----------------------------------------------------------
    ctx.update_step("curate", StepStatus::Working, 35, Some("Gating hero shots".into())).await;
    // Tiered gating: gate the best-ranked 110 mined windows first; when too few pass (dark
    // footage), gate the next tier too so the no-repeat planner has enough distinct shots.
    const TIER: usize = 110;
    const WANT_SHOTS: usize = 32;
    let tier1 = clip_miner::ClipSheet { candidates: sheet.candidates.iter().take(TIER).cloned().collect(), ..sheet.clone() };
    let mut gated = run_hero_gate(&ctx.project_root, job_dir, video_probes, &tier1, -1.0, -1.0, true).await;
    gated.candidates.retain(|c| c.gate.starts_with("PASS"));
    let mut tier_start = TIER;
    while gated.candidates.len() < WANT_SHOTS && tier_start < sheet.candidates.len() {
        ctx.update_step("curate", StepStatus::Working, 40, Some(format!("Only {} hero shots passed — mining deeper", gated.candidates.len()))).await;
        let tier = clip_miner::ClipSheet { candidates: sheet.candidates.iter().skip(tier_start).take(TIER).cloned().collect(), ..sheet.clone() };
        tier_start += TIER;
        let more = run_hero_gate(&ctx.project_root, job_dir, video_probes, &tier, -1.0, -1.0, true).await;
        for c in more.candidates.into_iter().filter(|c| c.gate.starts_with("PASS")) {
            let dup = gated.candidates.iter().any(|k| {
                (k.asset_index == c.asset_index && (k.start_sec - c.start_sec).abs() < 2.2)
                    || match (u64::from_str_radix(&k.dhash, 16), u64::from_str_radix(&c.dhash, 16)) {
                        (Ok(a), Ok(b)) => (a ^ b).count_ones() <= edit_grammar::SAME_SHOT_HAMMING,
                        _ => false,
                    }
            });
            if !dup {
                gated.candidates.push(c);
            }
        }
    }
    tracing::info!("channel edit: {} gated hero shots from {} mined windows", gated.candidates.len(), sheet.candidates.len());
    let mut shot_text = clip_miner::compact_shot_sheet_prompt(&gated);
    let script_block = subtitles::format_story_scenes_for_director(sub_lines, dur0, 3200);
    if !script_block.is_empty() {
        shot_text.push('\n');
        shot_text.push_str(&script_block);
    }
    let mut media: Vec<String> = Vec::new();
    ctx.update_step("curate", StepStatus::Working, 50, Some("Building perception reel".into())).await;
    if let Some(reel) = build_perception_reel(job_dir, video_probes, &gated.candidates).await {
        media.push(reel.to_string_lossy().to_string());
    }
    let cs = job_dir.join("keyframes").join("gated_contact_sheet.jpg");
    if let Ok(Some(_)) = subtitles::generate_contact_sheet(&gated.candidates, video_probes, &cs).await {
        media.push(cs.to_string_lossy().to_string());
    }
    ctx.update_step("curate", StepStatus::Working, 65, Some("Director watching the footage (perception only)".into())).await;
    let arch_label = dna["archetypes"][archetype]["label"].as_str().unwrap_or(archetype).to_string();
    let perception = if req.options.get("perception").and_then(|v| v.as_bool()) == Some(false) {
        None
    } else {
        crate::agent::runtime::perceive_for_edit(
            req,
            &brief.to_prompt_block(),
            &shot_text,
            &arch_label,
            &media,
            dur0,
            gated.candidates.len(),
            &ctx.config,
            &ctx.job_id,
            Some(&ctx.usage),
        )
        .await
    };
    let perceived = perception.is_some();
    let perception = perception.unwrap_or_default();
    let _ = tokio::fs::write(job_dir.join("perception.json"), serde_json::to_string_pretty(&perception).unwrap_or_default()).await;

    // focus character: explicit option > brief full name matching the model's pick > model > brief
    let focus = opt_str(req, "focus_character").map(String::from).or_else(|| {
        let model_pick = perception.focus_character.clone();
        match &model_pick {
            Some(m) => {
                let first = m.split_whitespace().next().unwrap_or(m).to_lowercase();
                brief
                    .characters
                    .iter()
                    .find(|c| c.name.to_lowercase().starts_with(&first) && c.name.len() >= m.len())
                    .map(|c| c.name.clone())
                    .or(model_pick)
            }
            None => brief.focus_character.clone(),
        }
    });
    // hook line: model pick snapped to whole subtitle lines > best brief line
    let hook_enabled = req.options.get("hook").and_then(|v| v.as_bool()).unwrap_or(true);
    let hook = if !hook_enabled {
        None
    } else {
        let model_hook = perception.hook.as_ref().and_then(|h| {
            let ls: Vec<&subtitles::TimedLine> =
                sub_lines.iter().filter(|l| l.start_sec >= h.start_sec - 0.4 && l.end_sec <= h.end_sec + 0.6).collect();
            let (f, l) = (ls.first()?, ls.last()?);
            let text = ls.iter().map(|x| x.text.replace('\n', " ")).collect::<Vec<_>>().join(" ");
            let ok_end = text.trim_end().ends_with(['.', '!', '?']);
            (ok_end && l.end_sec - f.start_sec <= 7.5 && !subtitles::overlaps_excluded_quote(&text, &ref_quotes))
                .then(|| show_brief::IconicLine { start_sec: f.start_sec, end_sec: l.end_sec, text, score: 9.0 })
        });
        // Hook brightness gate: the opening must be visible. Measure each candidate line's footage
        // and take the first (most iconic) one that clears the archetype's floor.
        let mut options: Vec<show_brief::IconicLine> = model_hook.into_iter().collect();
        for l in brief.iconic_lines.iter().take(6) {
            if !options.iter().any(|o| (o.start_sec - l.start_sec).abs() < 1.0) {
                options.push(l.clone());
            }
        }
        let min_luma = dna["archetypes"][archetype]["exposure"]["hook_min_source_luma"].as_f64().unwrap_or(0.09);
        let mut measured = Vec::new();
        for o in options {
            let y = match video_probes.first() {
                Some(p) => span_median_luma(&p.path, o.start_sec, o.end_sec.min(o.start_sec + 2.5)).await,
                None => None,
            };
            tracing::info!("hook option {:.1}s luma {:?}: {}", o.start_sec, y, o.text);
            measured.push((o, y));
        }
        edit_grammar::pick_bright_hook(&measured, min_luma)
    };
    ctx.update_step(
        "curate",
        StepStatus::Done,
        100,
        Some(format!(
            "{}{} · focus: {}",
            if perceived { "Director perceived the footage" } else { "Deterministic perception" },
            if brief.synopsis.is_some() { " · show synopsis loaded" } else { "" },
            focus.clone().unwrap_or_else(|| "?".into())
        )),
    )
    .await;

    // ---- 5. grammar -------------------------------------------------------------------------
    ctx.update_step("assemble", StepStatus::Working, 60, Some("Cutting hook → build → drop → main → outro".into())).await;
    let sfx_bank = sfx::ensure_sfx_bank(&ctx.project_root);
    let target_opt = req.options.get("duration_sec").and_then(|v| v.as_f64());
    let seq_name = format!(
        "CutCraft_{}_{}",
        archetype,
        focus.clone().unwrap_or_else(|| brief.title.clone()).chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').collect::<String>().replace(' ', "_")
    );
    let mut timeline = edit_grammar::build_channel_edit(edit_grammar::GrammarInputs {
        dna,
        archetype,
        probes: video_probes,
        cands: &gated.candidates,
        perception: &perception,
        hook: hook.clone(),
        music: bed,
        drop_song_sec: drop_song,
        analysis,
        target_sec: target_opt,
        sfx: &sfx_bank,
        name: seq_name,
        focus_character: focus.clone(),
    });
    // hook captions (verbatim, synced to the spoken line)
    if let (Some(h), Some(v1)) = (&hook, timeline.video_tracks.first()) {
        if let Some(c0) = v1.clips.first() {
            let caps = subtitles::map_clip_subtitles(c0.source_in_sec, c0.source_out_sec, 0.0, 1.0, sub_lines, 3);
            timeline.captions = caps
                .into_iter()
                .filter(|l| l.end_sec > l.start_sec + 0.05 && l.start_sec < c0.end_sec)
                .enumerate()
                .map(|(i, l)| CaptionCue {
                    index: i + 1,
                    start_sec: (l.start_sec * 1000.0).round() / 1000.0,
                    end_sec: (l.end_sec.min(c0.end_sec) * 1000.0).round() / 1000.0,
                    text: l.text.trim_start_matches(|ch: char| ch == '-' || ch.is_whitespace()).to_string(),
                    style: Some(style.id.to_string()),
                })
                .collect();
            let _ = h;
        }
    }
    let n_cuts = timeline.video_tracks.first().map(|t| t.clips.len()).unwrap_or(0);
    let fx = timeline.metadata["fx"].clone();
    ctx.update_step(
        "assemble",
        StepStatus::Done,
        100,
        Some(format!(
            "{} shots · {:.1}s · drop @ {:.2}s · {} fx events",
            n_cuts,
            timeline.duration_sec,
            fx["drop_sec"].as_f64().unwrap_or(0.0),
            fx["events"].as_array().map(|a| a.len()).unwrap_or(0)
        )),
    )
    .await;

    // ---- 6. render ----------------------------------------------------------------------------
    let quality = opt_str(req, "quality").unwrap_or("preview").to_string();
    ctx.update_step("render", StepStatus::Working, 1, Some(format!("Rendering {} ({})", style.label, quality))).await;
    let rendered = render_seamless(ctx, job_dir, &timeline, &quality).await;
    let render_err = rendered.as_ref().err().map(|e| e.to_string());
    let rendered = rendered.ok();
    let preview_for_ui = rendered.clone().unwrap_or_else(|| PathBuf::from(&video_probes[0].path));
    let exports = write_all_exports(&ctx.project_root, job_dir, &timeline, style.legacy_preset, Some(&preview_for_ui)).await?;
    ctx.update_step(
        "render",
        if rendered.is_some() { StepStatus::Done } else { StepStatus::Failed },
        100,
        Some(match &render_err {
            None => "MP4 + Premiere XML + AE JSX ready".into(),
            Some(e) => format!("Render failed: {}", e.chars().take(160).collect::<String>()),
        }),
    )
    .await;
    let summary = serde_json::json!({
        "style": style.id,
        "style_label": style.label,
        "archetype": archetype,
        "bpm": analysis.bpm,
        "drop_sec": fx["drop_sec"],
        "shots": n_cuts,
        "fx_events": fx["events"].as_array().map(|a| a.len()).unwrap_or(0),
        "sections": fx["sections"],
        "duration_sec": timeline.duration_sec,
        "focus_character": focus,
        "edit_thesis": perception.edit_thesis,
        "hook_line": hook.as_ref().map(|h| h.text.clone()),
        "show_title": brief.title,
        "synopsis_source": brief.synopsis_source,
        "director_used": perceived,
        "hero_candidates_mined": gated.candidates.len(),
        "rendered_vfx_mp4": rendered.is_some(),
        "render_error": render_err,
        "quality": quality,
        "music": bed.map(|b| b.filename.clone()),
        "music_offset_sec": timeline.metadata.get("music_offset_sec"),
        "fps": 60,
    });
    let msg = if rendered.is_some() {
        format!(
            "Your **{}** is ready: hook line, build, drop at {:.1}s and {} beat-locked shots about **{}**.",
            style.label,
            fx["drop_sec"].as_f64().unwrap_or(0.0),
            n_cuts,
            focus.clone().unwrap_or_else(|| brief.title.clone())
        )
    } else {
        format!("Built the **{}** timeline ({} shots) but the MP4 render failed. {}", style.label, n_cuts, render_err.unwrap_or_default())
    };
    Ok((timeline, exports, summary, msg))
}

/// Median luma (0..1) of the active picture (letterbox bars excluded) over `[a, b]` of a video.
async fn span_median_luma(path: &str, a: f64, b: f64) -> Option<f64> {
    let (w, h) = (64usize, 36usize);
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &format!("{:.3}", a.max(0.0)), "-i", path, "-t", &format!("{:.3}", (b - a).max(0.3))])
        .args(["-an", "-vf", &format!("fps=4,scale={}:{}", w, h), "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .await
        .ok()?;
    let px = &out.stdout;
    let n = px.len() / (w * h);
    if n == 0 {
        return None;
    }
    // rows that never rise above near-black across the span are letterbox bars
    let row_max: Vec<u8> = (0..h).map(|r| (0..n).flat_map(|f| px[f * w * h + r * w..f * w * h + (r + 1) * w].iter().copied()).max().unwrap_or(0)).collect();
    let rows: Vec<usize> = (0..h).filter(|r| row_max[*r] > 24).collect();
    if rows.is_empty() {
        return Some(0.0);
    }
    let mut meds: Vec<f64> = (0..n)
        .map(|f| {
            let mut v: Vec<u8> = rows.iter().flat_map(|r| px[f * w * h + r * w..f * w * h + (r + 1) * w].iter().copied()).collect();
            v.sort_unstable();
            v[v.len() / 2] as f64 / 255.0
        })
        .collect();
    meds.sort_by(|x, y| x.total_cmp(y));
    Some(meds[meds.len() / 2])
}

/// ML hero-shot quality gate (`hero_gate.py`: YuNet + YOLOX + SFace + dHash): culls coolers,
/// walls, doors, screens and logos and puts the protagonist's crispest close-up first.
/// Returns the input sheet unchanged when the gate is unavailable or keeps < 4 shots.
async fn run_hero_gate(
    project_root: &Path,
    job_dir: &Path,
    video_probes: &[VideoProbe],
    sheet: &clip_miner::ClipSheet,
    ds: f64,
    de: f64,
    relaxed: bool,
) -> clip_miner::ClipSheet {
    let mut gated_sheet = sheet.clone();
    if gated_sheet.candidates.is_empty() {
        return gated_sheet;
    }
    let gate_script = project_root.join("backend").join("scripts").join("hero_gate.py");
    if !gate_script.is_file() {
        return gated_sheet;
    }
    let in_p = job_dir.join("hero_gate_in.json");
    let out_p = job_dir.join("hero_gate_out.json");
    let payload = serde_json::json!({ "probes": video_probes, "candidates": &gated_sheet.candidates });
    if tokio::fs::write(&in_p, serde_json::to_string(&payload).unwrap_or_default()).await.is_err() {
        return gated_sheet;
    }
    let gate_res = tokio::process::Command::new("python")
        .arg(&gate_script)
        .arg(&in_p)
        .arg(&out_p)
        .arg(format!("{:.3}", ds))
        .arg(format!("{:.3}", de))
        .arg(if relaxed { "relaxed" } else { "strict" })
        .output()
        .await;
    if let Ok(out) = gate_res {
        if out.status.success() {
            if let Ok(raw_out) = tokio::fs::read_to_string(&out_p).await {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_out) {
                    if let Ok(cands) = serde_json::from_value::<Vec<clip_miner::HeroCandidate>>(val["candidates"].clone()) {
                        if cands.len() >= 4 {
                            tracing::info!("hero_gate kept {}/{} character hero candidates", cands.len(), gated_sheet.candidates.len());
                            gated_sheet.candidates = cands;
                        }
                    }
                }
            }
        }
    }
    gated_sheet
}

/// Runs `scripts/seamless_engine.py`, streaming its PROGRESS lines into the render step.
pub async fn render_seamless(ctx: &SkillRunContext, job_dir: &Path, timeline: &TimelineIR, quality: &str) -> Result<PathBuf> {
    let base_w = timeline.width.max(360);
    let base_h = timeline.height.max(360);
    let (w, h) = if quality == "final" {
        (base_w, base_h)
    } else {
        let pw = 720u32;
        let ph = ((720.0 * base_h as f64 / base_w as f64).round() as u32) & !1;
        (pw, ph.max(360))
    };
    let spec = serde_json::json!({
        "timeline": timeline,
        "fx": timeline.metadata.get("fx").cloned().unwrap_or_default(),
        "quality": quality,
        "width": w,
        "height": h,
        "fps": 60,
    });
    let spec_path = job_dir.join("seamless_spec.json");
    tokio::fs::write(&spec_path, serde_json::to_string_pretty(&spec)?).await?;
    let suffix = if quality == "final" { "1080p" } else { "preview" };
    let out = run_seamless_engine(&ctx.project_root, &spec_path, job_dir, &timeline.name, suffix, |pct| {
        let pct = pct.clamp(1, 99) as u8;
        async move { ctx.update_step("render", StepStatus::Working, pct, Some(format!("Rendering frames · {}%", pct))).await }
    })
    .await?;
    Ok(out)
}

pub async fn run_seamless_engine<F, Fut>(
    project_root: &Path,
    spec_path: &Path,
    job_dir: &Path,
    name: &str,
    suffix: &str,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(i64) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    use tokio::io::AsyncBufReadExt;
    let script = project_root.join("backend").join("scripts").join("seamless_engine.py");
    if !script.exists() {
        bail!("seamless_engine.py not found");
    }
    let exp_dir = job_dir.join("exports");
    tokio::fs::create_dir_all(&exp_dir).await?;
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let out = exp_dir.join(format!("{}_{}.mp4", safe, suffix));
    let mut child = Command::new("python")
        .arg(&script)
        .arg(spec_path)
        .arg(&out)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("spawn python seamless_engine")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let mut stderr = child.stderr.take().context("no stderr")?;
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = tokio::io::AsyncReadExt::read_to_string(&mut stderr, &mut s).await;
        s
    });
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let mut last = -1i64;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(v) = line.strip_prefix("PROGRESS ") {
            if let Ok(p) = v.trim().parse::<i64>() {
                if p >= last + 3 || p >= 99 {
                    last = p;
                    on_progress(p).await;
                }
            }
        }
    }
    let status = child.wait().await?;
    let err = err_task.await.unwrap_or_default();
    if !status.success() || !out.exists() {
        bail!("{}", err.trim().lines().rev().take(4).collect::<Vec<_>>().join(" | "));
    }
    tracing::info!("{}", err.trim());
    Ok(out)
}
