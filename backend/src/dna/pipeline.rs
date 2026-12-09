//! The reference edit, start to finish: reference DNA and the user's brief in, a rendered and verified edit out.
//!
//!   1. read the reference's Edit DNA and its audio analysis
//!   2. probe the user's footage and cut it into casting windows
//!   3. cast the windows into the reference's slots (Hungarian)
//!   4. mix the soundtrack from the audio plan
//!   5. compile the timeline (deterministic)
//!   6. check the originality guard, render, measure, compare, correct (the fidelity loop)
//!
//! Every step reports progress through `Progress`, so the job card and the chat can say what is happening.

use super::brand::BrandFile;
use super::compile::{CompileInput, CompileReport, SourceFile, compile};
use super::fidelity::{LoopResult, Thresholds, run_loop};
use super::ir::FxSpec;
use super::soundtrack::{self, SoundtrackFile};
use super::stage::SeamlessStage;
use super::EditDna;
use crate::brief::{BrandBrief, Brief, MusicBrief, brand_path};
use crate::cast::windows::{source_id, windows_from_sheet};
use crate::cast::{CastResult, ClipWindow, Weights, cast, slots_from_dna};
use crate::models::{TimelineIR, VideoProbe};
use crate::pipeline::audio_id::{AudioPlan, AudioRequest, ReferenceAudio};
use crate::pipeline::clip_miner::mine_hero_clips;
use crate::pipeline::downloader::probe_media;
use crate::reference::ReferenceRecord;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The most renders the loop may spend on one edit.
pub const DEFAULT_ROUNDS: usize = 3;

pub trait Progress: Send + Sync {
    /// `step` is one of `ingest`, `cast`, `audio`, `compile`, `render`.
    fn report<'a>(&'a self, step: &'static str, pct: u8, detail: String) -> futures_util::future::BoxFuture<'a, ()>;
}

pub struct NoProgress;

impl Progress for NoProgress {
    fn report<'a>(&'a self, _step: &'static str, _pct: u8, _detail: String) -> futures_util::future::BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

pub struct DnaEditRequest<'a> {
    pub project_root: &'a Path,
    pub job_dir: &'a Path,
    pub reference: &'a ReferenceRecord,
    pub brief: &'a Brief,
    /// The user's footage on disk.
    pub footage: &'a [PathBuf],
    /// A track the user supplied or linked, already downloaded.
    pub music_file: Option<PathBuf>,
    pub name: String,
    pub target_sec: Option<f64>,
    /// `preview` or `final`. The loop always runs at preview size. A final request renders once more at full
    /// size with the strengths the loop settled on.
    pub quality: &'a str,
    pub max_rounds: usize,
}

#[derive(Debug, Serialize)]
pub struct DnaEditOutput {
    #[serde(skip)]
    pub timeline: TimelineIR,
    #[serde(skip)]
    pub fx: FxSpec,
    pub video: PathBuf,
    pub compile: CompileReport,
    pub cast_mean_score: f64,
    pub cast_notes: Vec<String>,
    pub audio_notes: Vec<String>,
    pub fidelity: Option<LoopResult>,
    pub fidelity_summary: Option<String>,
    pub passed: bool,
}

fn read_audio(path: &Option<String>) -> Option<ReferenceAudio> {
    let raw = std::fs::read_to_string(path.as_ref()?).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Probes the footage and builds casting windows. A file that cannot be read is skipped with a note.
async fn ingest(footage: &[PathBuf], notes: &mut Vec<String>) -> Result<(Vec<SourceFile>, Vec<ClipWindow>)> {
    let mut probes: Vec<VideoProbe> = Vec::new();
    for p in footage {
        match probe_media(p).await {
            Ok(pr) if pr.width > 0 && pr.duration_sec > 0.3 => probes.push(pr),
            Ok(_) => notes.push(format!("{} has no usable picture and was skipped.", p.display())),
            Err(e) => notes.push(format!("{} could not be read ({e}) and was skipped.", p.display())),
        }
    }
    if probes.is_empty() {
        bail!("None of the footage could be read. Add clips the editor can open.");
    }
    let sheet = mine_hero_clips(&probes, 120).await.context("cutting the footage into windows failed")?;
    let sources: Vec<SourceFile> = probes
        .iter()
        .enumerate()
        .map(|(i, p)| SourceFile { id: source_id(i), path: p.path.clone(), width: p.width, height: p.height, fps: p.fps, duration_sec: p.duration_sec, has_audio: p.has_audio })
        .collect();
    let windows = windows_from_sheet(&sheet);
    if windows.is_empty() {
        bail!("No stretch of the footage is usable. It may be too dark, too flat or too short.");
    }
    Ok((sources, windows))
}

fn audio_request(brief: &Brief, music_file: &Option<PathBuf>) -> AudioRequest {
    let mut opts = serde_json::Map::new();
    if let Some(p) = music_file {
        opts.insert("music_path".into(), json!(p.to_string_lossy()));
    } else if matches!(&brief.music, MusicBrief::File { .. }) {
        if let MusicBrief::File { path } = &brief.music {
            opts.insert("music_path".into(), json!(path));
        }
    }
    AudioRequest::from_options(&serde_json::Value::Object(opts))
}

/// Everything before the render: the cast, the soundtrack and the compiled timeline. Split out so the
/// preview step and the tests can run it without a renderer.
pub async fn prepare(req: &DnaEditRequest<'_>, progress: &dyn Progress) -> Result<(EditDna, super::compile::Compiled, CastResult, Vec<String>)> {
    let r = req.reference;
    let dna_path = r.dna_path.as_ref().context("The reference has no Edit DNA yet. Wait for its analysis, or add it again.")?;
    let dna = EditDna::load(Path::new(dna_path)).map_err(anyhow::Error::msg)?;

    progress.report("ingest", 5, format!("Reading {} clip(s)", req.footage.len())).await;
    let mut notes: Vec<String> = Vec::new();
    let (sources, windows) = ingest(req.footage, &mut notes).await?;
    progress.report("ingest", 100, format!("{} usable windows from {} file(s)", windows.len(), sources.len())).await;

    progress.report("cast", 10, format!("Casting {} slots", slots_from_dna(&dna).len())).await;
    let slots = slots_from_dna(&dna);
    let cast = cast(&slots, &windows, &Weights::default());
    progress.report("cast", 100, format!("{} of {} slots filled, mean score {:.2}", slots.len() - cast.unfilled.len(), slots.len(), cast.mean_score)).await;

    // ---- audio ------------------------------------------------------------------------------------
    progress.report("audio", 10, "Mixing the soundtrack".into()).await;
    let total_hint = req.target_sec.filter(|t| *t > 0.5).map(|t| t.min(dna.source.duration_sec)).unwrap_or(dna.source.duration_sec);
    let reference_audio = read_audio(&r.audio_path);
    let plan = AudioPlan::build(reference_audio.as_ref(), &audio_request(req.brief, &req.music_file));
    let mut audio_notes = plan.notes.clone();
    audio_notes.push(plan.music.reason.clone());
    let soundtrack: Option<SoundtrackFile> = match soundtrack::build(&plan, total_hint, &req.job_dir.join("soundtrack.wav")).await {
        Ok(s) => s,
        Err(e) => {
            // a missing soundtrack file must not hide the picture, but it must be said
            audio_notes.push(format!("The soundtrack could not be mixed: {e}. The edit has no sound."));
            None
        }
    };
    progress.report("audio", 100, plan.music.title.clone().unwrap_or_else(|| "no music".into())).await;

    // ---- compile ----------------------------------------------------------------------------------
    progress.report("compile", 20, "Compiling the timeline".into()).await;
    let brand_file: Option<BrandFile> = if matches!(req.brief.brand, BrandBrief::BrandFile) {
        Some(BrandFile::load(&brand_path(req.project_root), req.project_root).map_err(anyhow::Error::msg)?)
    } else {
        None
    };
    let compiled = compile(&CompileInput {
        dna: &dna,
        cast: &cast,
        pool: &windows,
        sources: &sources,
        brief: req.brief,
        brand_file: brand_file.as_ref(),
        soundtrack: soundtrack.as_ref(),
        name: &req.name,
        target_sec: req.target_sec,
    })
    .map_err(anyhow::Error::msg)?;
    progress.report("compile", 100, format!("{} clips, {} effects", compiled.report.clips, compiled.fx.events.len())).await;
    Ok((dna, compiled, cast, audio_notes))
}

/// The whole edit. Fails before rendering when the guard rejects the compiled timeline.
pub async fn run(req: &DnaEditRequest<'_>, progress: &dyn Progress) -> Result<DnaEditOutput> {
    let (dna, compiled, cast, audio_notes) = prepare(req, progress).await?;
    let guard = req.reference.guard(true);
    guard.check_timeline(&compiled.timeline).map_err(|e| anyhow::anyhow!("{e}"))?;

    progress.report("render", 2, "Rendering the first pass".into()).await;
    let mut stage = SeamlessStage {
        project_root: req.project_root.to_path_buf(),
        job_dir: req.job_dir.to_path_buf(),
        timeline: compiled.timeline.clone(),
        quality: "preview".into(),
        originality: guard.to_spec(),
        reference: req.reference.visual_reference(),
    };
    let result = run_loop(&dna, &compiled.fx, &stage, req.max_rounds.max(1), &Thresholds::default()).await;
    let (fidelity, mut video, mut fx, passed) = match result {
        Ok(l) => {
            let best = l.best_round();
            let fx = super::fidelity::apply_gains(&compiled.fx, &best.gains);
            let video = best.video.clone();
            let passed = l.passed;
            (Some(l), video, fx, passed)
        }
        // A measuring failure (the deconstructor missing a package, say) must not lose the edit. Render once
        // with the compiled strengths and say that the match was not verified.
        Err(e) => {
            progress.report("render", 60, format!("Verification unavailable ({e}). Rendering once without it.")).await;
            let video = super::fidelity::Stage::render(&stage, &compiled.fx, 0).await?;
            (None, video, compiled.fx.clone(), false)
        }
    };
    if req.quality == "final" {
        progress.report("render", 90, "Rendering at full size".into()).await;
        stage.quality = "final".into();
        video = super::fidelity::Stage::render(&stage, &fx, 99).await?;
    }
    // The timeline on the job carries the strengths that were rendered, so the exports match the video.
    let mut timeline = compiled.timeline.clone();
    timeline.metadata.insert("fx".into(), serde_json::to_value(&fx)?);
    fx = FxSpec::from_timeline(&timeline).unwrap_or(fx);
    // `render_final` reads this file to render the same edit at full size.
    let spec = crate::skills::runner::seamless_spec(&timeline, serde_json::to_value(&fx)?, "preview", guard.to_spec());
    tokio::fs::write(req.job_dir.join("seamless_spec.json"), serde_json::to_string_pretty(&spec)?).await?;
    let fidelity_summary = fidelity.as_ref().map(|l| l.summary());
    progress.report("render", 100, fidelity_summary.clone().unwrap_or_else(|| "Rendered. The match to the reference was not verified.".into())).await;
    Ok(DnaEditOutput {
        timeline,
        fx,
        video,
        cast_mean_score: cast.mean_score,
        cast_notes: cast.notes.clone(),
        audio_notes,
        compile: compiled.report,
        fidelity,
        fidelity_summary,
        passed,
    })
}
