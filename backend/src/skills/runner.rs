use crate::config::AppConfig;
use crate::exporters::{extendscript, fcp7_xml, otio, srt};
use crate::usage::UsageTracker;
use crate::models::{
    CaptionCue, ChatRunRequest, ClipItem, JobExports, JobState, JobStatus, MediaAsset, MediaType,
    MotionTransform, ReferenceAnalysis, SkillManifest, StepStatus, TimelineIR, TimelineMarker,
    Track, VideoProbe, WorkflowStep,
};
use crate::pipeline::{assembler, audio, downloader, speech, vision};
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
        Some("smart-clean") => run_smart_clean(&ctx, &job_dir, &req).await,
        Some("auto-captions") => run_auto_captions(&ctx, &job_dir, &req).await,
        Some("match-cut") => run_match_cut(&ctx, &job_dir, &req).await,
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

    // Step 7: Compile Premiere XML, OTIO, SRT, ExtendScript & Timeline JSON
    ctx.update_step("captions", StepStatus::Working, 70, Some("Compiling Premiere Pro XML, OTIO & SRT".into())).await;
    let exports = write_all_exports(job_dir, &timeline, Some(&ref_path)).await?;
    ctx.update_step("captions", StepStatus::Done, 100, Some("Premiere timeline ready".into())).await;

    let keyframe_urls: Vec<String> = shots
        .iter()
        .filter_map(|s| s.keyframe_path.as_deref())
        .filter_map(|p| Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()))
        .map(|fname| format!("/api/jobs/{}/keyframes/{}", ctx.job_id, fname))
        .collect();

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
    let exports = write_all_exports(job_dir, &timeline, Some(&src_path)).await?;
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

    let exports = write_all_exports(job_dir, &timeline, Some(&src_path)).await?;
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

    let exports = write_all_exports(job_dir, &timeline, None).await?;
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
    let exports = write_all_exports(job_dir, &timeline, None).await?;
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
    job_dir: &Path,
    timeline: &TimelineIR,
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
    let otio_path = exp_dir.join(format!("{}.otio", safe_name));
    let json_path = exp_dir.join(format!("{}.timeline.json", safe_name));
    let srt_path = exp_dir.join(format!("{}.srt", safe_name));
    let jsx_path = exp_dir.join(format!("{}.jsx", safe_name));

    let xml_str = fcp7_xml::export_fcp7_xml(timeline);
    let otio_str = otio::export_otio_json(timeline);
    let json_str = serde_json::to_string_pretty(timeline)?;

    tokio::fs::write(&xml_path, &xml_str).await?;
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
        otio_json: Some(downloader::strip_win_prefix(&otio_path)),
        extendscript_jsx: Some(downloader::strip_win_prefix(&jsx_path)),
        captions_srt: srt_opt,
        timeline_json: Some(downloader::strip_win_prefix(&json_path)),
        preview_video: preview_video.map(downloader::strip_win_prefix),
    })
}
