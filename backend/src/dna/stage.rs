//! The production stage of the fidelity loop: render with `seamless_engine.py`, measure with the
//! deconstructor, check the frames against the reference with the perceptual hash.

use super::fidelity::Stage;
use super::ir::FxSpec;
use super::{EditDna, runner};
use crate::models::TimelineIR;
use crate::skills::runner::{run_seamless_engine, seamless_spec};
use anyhow::Result;
use futures_util::future::BoxFuture;
use std::path::{Path, PathBuf};

pub struct SeamlessStage {
    pub project_root: PathBuf,
    pub job_dir: PathBuf,
    pub timeline: TimelineIR,
    /// `preview` (720 wide) or `final`.
    pub quality: String,
    /// `OriginalityGuard::to_spec()` for the renderer's own gate.
    pub originality: serde_json::Value,
    /// The reference video or the `.npz` its frame hashes were saved to. `None` skips the visual check.
    pub reference: Option<PathBuf>,
}

impl Stage for SeamlessStage {
    fn render<'a>(&'a self, fx: &'a FxSpec, round: usize) -> BoxFuture<'a, Result<PathBuf>> {
        Box::pin(async move {
            let fx_json = serde_json::to_value(fx)?;
            let mut tl = self.timeline.clone();
            tl.metadata.insert("fx".into(), fx_json.clone());
            let spec = seamless_spec(&tl, fx_json, &self.quality, self.originality.clone());
            tokio::fs::create_dir_all(&self.job_dir).await?;
            let spec_path = self.job_dir.join(format!("fidelity_spec_{round}.json"));
            tokio::fs::write(&spec_path, serde_json::to_string(&spec)?).await?;
            run_seamless_engine(&self.project_root, &spec_path, &self.job_dir, &self.timeline.name, &format!("fidelity{round}"), |_p| async {}).await
        })
    }

    fn measure<'a>(&'a self, video: &'a Path) -> BoxFuture<'a, Result<EditDna>> {
        Box::pin(async move {
            let name = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "out".into());
            runner::deconstruct(&self.project_root, video, &self.job_dir.join(format!("measure_{name}"))).await
        })
    }

    fn original<'a>(&'a self, video: &'a Path) -> BoxFuture<'a, Result<Option<bool>>> {
        Box::pin(async move {
            let Some(reference) = &self.reference else { return Ok(None) };
            let v = runner::visual_check(&self.project_root, reference, video).await?;
            Ok(Some(v.original))
        })
    }
}
