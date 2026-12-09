//! End to end: slate reference, synthetic footage, casting, compile, render, measure, compare.
//!
//! Needs python with the packages in `scripts/requirements.txt`, and ffmpeg. It takes a few minutes, so it
//! runs on request: `cargo test -- --ignored --nocapture compile_render_and_verify`.

use super::compile::{CompileInput, SourceFile, compile};
use super::fidelity::{Thresholds, run_loop};
use super::stage::SeamlessStage;
use super::{EditDna, runner};
use crate::brief::{BrandBrief, Brief, FootageBrief, MusicBrief, TextBrief, TextMode};
use crate::cast::{ClipWindow, Motion, ShotSize, Weights, cast, slots_from_dna};
use crate::pipeline::originality::OriginalityGuard;
use std::path::{Path, PathBuf};
use std::process::Command;

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn make_slate(root: &Path, out: &Path) {
    let script = format!(
        "import sys; sys.path.insert(0, r'{}'); from deconstruct import slate; slate.write_slate(slate.default_spec(30.0), r'{}')",
        root.join("backend").join("scripts").display(),
        out.display()
    );
    assert!(Command::new("python").args(["-c", &script]).status().unwrap().success());
}

/// Fifteen textured scenes, one per slot of the slate and a spare, written by `deconstruct/footage.py`. They are
/// vertical like phone footage. Landscape footage with no subject is fitted on a blurred backdrop by the renderer,
/// which shrinks the picture to a third of the frame and hides cuts and effects from the measurements.
fn make_footage(root: &Path, dir: &Path, count: usize) -> Vec<PathBuf> {
    let paths: Vec<PathBuf> = (0..count).map(|i| dir.join(format!("scene{i:02}.mp4"))).collect();
    let script = format!(
        "import sys; sys.path.insert(0, r'{}'); from deconstruct import footage\nfor i, p in enumerate({:?}): footage.write_clip(p, i, seconds=4.5, size=(720, 1280))",
        root.join("backend").join("scripts").display(),
        paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>()
    );
    assert!(Command::new("python").args(["-c", &script]).status().unwrap().success(), "could not write the footage");
    paths
}

#[tokio::test]
#[ignore]
async fn compile_render_and_verify_the_slate() {
    let root = project_root();
    let dir = crate::pipeline::originality::tests::scratch_dir("e2e");
    println!("working in {}", dir.display());

    // reference
    let ref_video = dir.join("reference.mp4");
    make_slate(&root, &ref_video);
    let reference: EditDna = runner::deconstruct(&root, &ref_video, &dir.join("ref_dna")).await.expect("deconstruct the reference");
    let hashes = runner::hash_reference(&root, &ref_video, &dir.join("ref_hash.npz")).await.expect("hash the reference");

    // the user's footage: one 4.5 s scene per source, one window per scene
    let scenes = make_footage(&root, &dir, 15);
    let mut sources = Vec::new();
    let mut pool = Vec::new();
    for (i, p) in scenes.iter().enumerate() {
        sources.push(SourceFile { id: format!("src-{i}"), path: p.to_string_lossy().to_string(), width: 1280, height: 720, fps: 30.0, duration_sec: 4.5, has_audio: false });
        pool.push(ClipWindow {
            id: format!("scene{i:02}"),
            source_id: format!("src-{i}"),
            origin: "user_library".into(),
            start_sec: 0.2,
            end_sec: 4.3,
            size: ShotSize::Unknown,
            motion: Some(Motion { dx: 0.0, dy: 0.0, zoom: 0.0, energy: 0.3 }),
            subject: "unknown".into(),
            action: "unknown".into(),
            emotion: "unknown".into(),
            quality: Some(0.8),
        });
    }
    let slots = slots_from_dna(&reference);
    let cast = cast(&slots, &pool, &Weights::default());
    assert!(cast.unfilled.is_empty(), "{:?}", cast.notes);

    let brief = Brief {
        footage: FootageBrief { extra_sources: vec![], query: None },
        text: TextBrief { mode: TextMode::Own, lines: vec!["NEVER AGAIN".into(), "BACK FOR MORE".into()] },
        brand: BrandBrief::Handle { handle: "maya.cuts".into() },
        music: MusicBrief::SameAsReference,
        notes: vec![],
        questions_asked: 0,
    };
    let compiled = compile(&CompileInput { dna: &reference, cast: &cast, pool: &pool, sources: &sources, brief: &brief, brand_file: None, soundtrack: None, name: "E2E edit", target_sec: None }).expect("compile");
    println!("compiled: {:?}", compiled.report);

    let guard = OriginalityGuard::new().with_reference_path(&ref_video).with_branding(reference.branding_handles());
    guard.check_timeline(&compiled.timeline).expect("the guard accepts the compiled edit");
    let stage = SeamlessStage { project_root: root.clone(), job_dir: dir.join("job"), timeline: compiled.timeline.clone(), quality: "preview".into(), originality: guard.to_spec(), reference: Some(hashes) };
    let result = run_loop(&reference, &compiled.fx, &stage, 3, &Thresholds::default()).await.expect("loop");
    for r in &result.rounds {
        println!("--- round {} gains {:?}", r.round, r.gains);
        println!("{}", serde_json::to_string_pretty(&r.comparison).unwrap());
    }
    println!("{}", result.summary());
    assert!(result.rounds.iter().all(|r| r.comparison.original != Some(false)), "the edit must not contain reference frames");
    assert!(result.passed, "{}", result.summary());
}
