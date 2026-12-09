//! Runs the Python deconstructor and the perceptual originality check.
//!
//! Both are scripts under `backend/scripts/`, called the way `skills/runner.rs` calls the renderer:
//! `python <script> <args>`. A missing Python package makes the script exit non-zero with a message on
//! stderr, which becomes the error here. Callers that can live without the result (the reference card
//! falls back to the coarse preview) treat the error as non-fatal.

use super::EditDna;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

/// A 60 s reel takes about 100 s: features, OCR, camera tracking and the fits.
pub const DECONSTRUCT_TIMEOUT: Duration = Duration::from_secs(900);
const HASH_TIMEOUT: Duration = Duration::from_secs(300);

fn scripts_dir(project_root: &Path) -> PathBuf {
    project_root.join("backend").join("scripts")
}

fn tail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('{')).collect();
    let start = lines.len().saturating_sub(4);
    lines[start..].join(" | ")
}

/// Measures `video` and returns its Edit DNA. Writes `dna.json` and `grade.cube` into `out_dir`.
pub async fn deconstruct(project_root: &Path, video: &Path, out_dir: &Path) -> Result<EditDna> {
    let script = scripts_dir(project_root).join("deconstruct_reference.py");
    if !script.is_file() {
        bail!("deconstruct_reference.py not found");
    }
    tokio::fs::create_dir_all(out_dir).await?;
    let out = out_dir.join("dna.json");
    let run = tokio::time::timeout(
        DECONSTRUCT_TIMEOUT,
        Command::new("python").arg(&script).arg(video).arg("--out").arg(&out).output(),
    )
    .await
    .context("deconstructing the reference timed out")?
    .context("could not start python")?;
    if !run.status.success() {
        bail!("deconstruct failed: {}", tail(&run.stderr));
    }
    EditDna::load(&out).map_err(anyhow::Error::msg)
}

/// Stores the reference's frame hashes so the output can be compared with it later without decoding
/// the reference again.
pub async fn hash_reference(project_root: &Path, video: &Path, out: &Path) -> Result<PathBuf> {
    let script = scripts_dir(project_root).join("visual_originality.py");
    if !script.is_file() {
        bail!("visual_originality.py not found");
    }
    let run = tokio::time::timeout(
        HASH_TIMEOUT,
        Command::new("python").arg(&script).arg("hash").arg(video).arg("--out").arg(out).output(),
    )
    .await
    .context("hashing the reference timed out")?
    .context("could not start python")?;
    if !run.status.success() {
        bail!("hash failed: {}", tail(&run.stderr));
    }
    let written = if out.extension().is_some_and(|e| e == "npz") { out.to_path_buf() } else { PathBuf::from(format!("{}.npz", out.display())) };
    Ok(written)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VisualVerdict {
    pub original: bool,
    pub matched: usize,
    pub sampled: usize,
    pub fraction: f64,
    #[serde(default)]
    pub mirrored_matches: usize,
}

/// Compares what the frames of `candidate` look like with the reference. `reference` is the reference video
/// or the `.npz` written by `hash_reference`. Re-encoded, scaled, mirrored, graded and lightly cropped copies
/// are caught. The reference's audio is not examined.
pub async fn visual_check(project_root: &Path, reference: &Path, candidate: &Path) -> Result<VisualVerdict> {
    let script = scripts_dir(project_root).join("visual_originality.py");
    if !script.is_file() {
        bail!("visual_originality.py not found");
    }
    let run = tokio::time::timeout(
        HASH_TIMEOUT,
        Command::new("python")
            .arg(&script)
            .args(["check", "--json", "--reference"])
            .arg(reference)
            .arg("--candidate")
            .arg(candidate)
            .output(),
    )
    .await
    .context("visual check timed out")?
    .context("could not start python")?;
    // exit 0 means original and 3 means reference pixels were found. Both print the verdict.
    match run.status.code() {
        Some(0) | Some(3) => {
            let stdout = String::from_utf8_lossy(&run.stdout);
            let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).context("no verdict printed")?;
            serde_json::from_str(line).context("unreadable verdict")
        }
        _ => bail!("visual check failed: {}", tail(&run.stderr)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stderr_tail_drops_progress_json_and_keeps_the_last_lines() {
        let err = b"{\"stage\": \"features\"}\nTraceback (most recent call last):\n  File x\nImportError: no module named cv2\n";
        let t = tail(err);
        assert!(t.contains("ImportError"));
        assert!(!t.contains("stage"));
    }

    #[test]
    fn verdict_parses_the_script_output() {
        let v: VisualVerdict = serde_json::from_str(
            r#"{"original": false, "matched": 12, "sampled": 80, "fraction": 0.15, "mirrored_matches": 0, "closest": []}"#,
        )
        .unwrap();
        assert!(!v.original && v.matched == 12);
    }
}

#[cfg(test)]
mod integration {
    use super::*;

    fn project_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    /// Renders the slate with Python, deconstructs it and checks the cut grid and the typed effects.
    /// Needs python, ffmpeg and the packages in the repo's requirements, so it only runs on request:
    /// `cargo test -- --ignored deconstructs_a_rendered_slate`
    #[tokio::test]
    #[ignore]
    async fn deconstructs_a_rendered_slate() {
        let dir = crate::pipeline::originality::tests::scratch_dir("slate");
        let root = project_root();
        let video = dir.join("slate.mp4");
        let script = format!(
            "import sys; sys.path.insert(0, r'{}'); from deconstruct import slate; slate.write_slate(slate.default_spec(30.0), r'{}')",
            root.join("backend").join("scripts").display(),
            video.display()
        );
        let st = Command::new("python").args(["-c", &script]).status().await.unwrap();
        assert!(st.success());
        let dna = deconstruct(&root, &video, &dir.join("dna")).await.unwrap();
        assert_eq!(dna.cut_frames().len(), 13);
        assert_eq!(dna.events_of("zoom_punch").count(), 6);
        assert!(dna.branding_handles().contains(&"editking".to_string()));
        let hashes = hash_reference(&root, &video, &dir.join("h.npz")).await.unwrap();
        let same = visual_check(&root, &hashes, &video).await.unwrap();
        assert!(!same.original);
        std::fs::remove_dir_all(&dir).ok();
    }
}
