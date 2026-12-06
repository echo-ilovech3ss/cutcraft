use crate::models::{
    CaptionCue, ClipItem, MediaAsset, MediaType, MotionTransform, TimelineIR, TransitionKind,
};
use crate::pipeline::sfx::{
    is_beat_or_drop_marker, is_high_energy_clip, normalize_preset, plan_sfx_cues, SfxBankPaths,
    SfxKind,
};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

/// Generates a production-ready, ES3-compatible Adobe After Effects ExtendScript (`.jsx`)
/// that builds a full human-grade edit inside AE (ready for Dynamic Link into Premiere Pro
/// or direct render):
/// - Comp matching `tl.width x tl.height @ tl.fps` with Motion Blur (`shutterAngle = 180`)
/// - Deduplicated media & SFX imports organized into project bins
/// - Multi-track V1/V2 clip placement with auto-fit cover scaling & motion blur
/// - Real 4-keyframe Bezier Velocity Speed Ramps (`timeRemapEnabled`, `KeyframeEase`,
///   `FrameBlendingType.PIXEL_MOTION`)
/// - Basic Motion (`scale`, `position`, `rotation`) keyframes with Easy-Ease (`KeyframeEase(0, 65)`)
/// - Style-tuned Grade/Look Adjustment Layer + Beat-Drop Impact Shake (`ADBE Tile` + `wiggle`)
///   & Exposure Flash (`ADBE Exposure2` `+1.8 -> 0.0` over 6 frames) Adjustment Layer
/// - Styled Kinetic Captions (`TextLayer`) with 4-frame `88% -> 100%` pop-in ease in lower-third safe area
/// - Audio Track (`A1`) + Auto-SFX Track (`A2`) with beat-synced bass drops, whooshes, risers & stings
pub fn export_after_effects_jsx(
    tl: &TimelineIR,
    style_preset: &str,
    sfx_paths: &SfxBankPaths,
) -> String {
    let preset = normalize_preset(style_preset);
    let comp_name = if tl.name.trim().is_empty() {
        "CutCraft_Edit"
    } else {
        tl.name.as_str()
    };
    let width = tl.width.max(16);
    let height = tl.height.max(16);
    let fps = if tl.fps.is_finite() && tl.fps >= 1.0 {
        tl.fps
    } else {
        30.0
    };
    let duration = tl.duration_sec.max(1.0 / fps);

    let asset_map: HashMap<&str, &MediaAsset> =
        tl.assets.iter().map(|a| (a.id.as_str(), a)).collect();
    let has_dedicated_audio = !tl.audio_tracks.is_empty();
    let already_has_sfx_track = timeline_has_auto_sfx(tl);

    let planned_sfx = if already_has_sfx_track {
        Vec::new()
    } else {
        plan_sfx_cues(tl, preset, sfx_paths)
    };

    let beat_drop_hits = collect_impact_timestamps(tl, preset);

    let mut js = String::with_capacity(32 * 1024);

    // ==================== HEADER & UNDO GROUP ====================
    let _ = writeln!(
        js,
        "// CutCraft Auto-Generated Adobe After Effects ExtendScript (.jsx)"
    );
    let _ = writeln!(
        js,
        "// Composition: {} ({}x{} @ {:.3} fps, {:.3}s) | Preset: {}",
        comp_name, width, height, fps, duration, preset
    );
    let _ = writeln!(
        js,
        "// Compatible with AE CC 2018-2026 (strict ES3 ExtendScript, Dynamic Link ready)"
    );
    js.push_str("(function() {\n");
    js.push_str("  if (typeof app === \"undefined\") {\n");
    js.push_str("    return;\n");
    js.push_str("  }\n");
    js.push_str("  if (!app.project) {\n");
    js.push_str("    app.newProject();\n");
    js.push_str("  }\n\n");
    let _ = writeln!(js, "  var compName = \"{}\";", escape_js(comp_name));
    js.push_str("  app.beginUndoGroup(\"CutCraft - \" + compName);\n\n");
    js.push_str("  try {\n");
    js.push_str("    var proj = app.project;\n");
    js.push_str("    var rootBin = proj.items.addFolder(\"CutCraft - \" + compName);\n");
    js.push_str("    var footageBin = proj.items.addFolder(\"01_Footage\");\n");
    js.push_str("    footageBin.parentFolder = rootBin;\n");
    js.push_str("    var sfxBin = proj.items.addFolder(\"02_SFX\");\n");
    js.push_str("    sfxBin.parentFolder = rootBin;\n\n");

    // ==================== COMP CREATION ====================
    let _ = writeln!(
        js,
        "    var comp = proj.items.addComp(compName, {}, {}, 1.0, {:.4}, {:.4});",
        width, height, duration, fps
    );
    js.push_str("    comp.parentFolder = rootBin;\n");
    js.push_str("    comp.motionBlur = true;\n");
    js.push_str("    comp.shutterAngle = 180;\n");
    js.push_str("    comp.shutterPhase = -90;\n");
    js.push_str("    comp.frameBlending = true;\n\n");

    // ==================== HELPER FUNCTIONS (ES3 SAFE) ====================
    js.push_str(AE_JS_HELPERS);
    js.push('\n');

    // ==================== DEDUPLICATED ASSET & SFX IMPORTS ====================
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 1. Deduplicated Media & SFX Imports\n");
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    var importedByPath = {};\n");
    js.push_str("    var assetsById = {};\n");
    js.push_str("    var sfxByKey = {};\n");

    let mut emitted_asset_ids: HashSet<String> = HashSet::new();
    for asset in &tl.assets {
        if asset.path.trim().is_empty() || !emitted_asset_ids.insert(asset.id.clone()) {
            continue;
        }
        let target_bin = if asset.id.starts_with("sfx-") {
            "sfxBin"
        } else {
            "footageBin"
        };
        let _ = writeln!(
            js,
            "    assetsById[\"{}\"] = importMediaDedup(\"{}\", {}, importedByPath);",
            escape_js(&asset.id),
            escape_js(&asset.path),
            target_bin
        );
    }

    for (key, path_opt) in [
        ("whoosh", sfx_paths.whoosh.as_deref()),
        ("bass_drop", sfx_paths.bass_drop.as_deref()),
        ("riser", sfx_paths.riser.as_deref()),
        ("horror_sting", sfx_paths.horror_sting.as_deref()),
    ] {
        if let Some(p) = path_opt {
            if !p.trim().is_empty() {
                let _ = writeln!(
                    js,
                    "    sfxByKey[\"{}\"] = importMediaDedup(\"{}\", sfxBin, importedByPath);",
                    key,
                    escape_js(p)
                );
            }
        }
    }
    js.push('\n');

    // ==================== TIMELINE MARKERS ====================
    if !tl.markers.is_empty() {
        js.push_str("    // --------------------------------------------------------\n");
        js.push_str("    // 2. Sequence Markers\n");
        js.push_str("    // --------------------------------------------------------\n");
        for m in &tl.markers {
            if m.time_sec >= 0.0 && m.time_sec <= duration + 0.05 {
                let label = if m.comment.trim().is_empty() {
                    m.name.clone()
                } else {
                    format!("{} - {}", m.name, m.comment)
                };
                let _ = writeln!(
                    js,
                    "    try {{ comp.markerProperty.setValueAtTime({:.4}, new MarkerValue(\"{}\")); }} catch (e) {{}}",
                    m.time_sec.clamp(0.0, duration),
                    escape_js(&label)
                );
            }
        }
        js.push('\n');
    }

    // ==================== AUDIO TRACKS (A1 + AUTO SFX A2) ====================
    // Placed first so audio layers sit cleanly at the bottom of the AE layer stack.
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 3. Audio Tracks (A1 Music/VO + A2 Auto SFX)\n");
    js.push_str("    // --------------------------------------------------------\n");
    for track in &tl.audio_tracks {
        for clip in &track.clips {
            let vol = clip.volume_db.unwrap_or(0.0);
            let _ = writeln!(
                js,
                "    placeAudioLayer(comp, assetsById[\"{}\"], \"{}\", {:.4}, {:.4}, {:.4}, {:.2});",
                escape_js(&clip.asset_id),
                escape_js(&format!("[{}] {}", track.name, clip.name)),
                clip.start_sec.max(0.0),
                clip.end_sec.min(duration).max(clip.start_sec + 0.02),
                clip.source_in_sec.max(0.0),
                vol
            );
        }
    }

    for (idx, cue) in planned_sfx.iter().enumerate() {
        let key = sfx_kind_to_js_key(cue.kind);
        let layer_name = format!("[A2 - Auto SFX] {:02}_{}", idx + 1, cue.kind.filename());
        let _ = writeln!(
            js,
            "    placeAudioLayer(comp, sfxByKey[\"{}\"], \"{}\", {:.4}, {:.4}, {:.4}, {:.2});",
            key,
            escape_js(&layer_name),
            cue.start_sec,
            cue.end_sec,
            cue.source_in_sec,
            cue.volume_db
        );
    }
    js.push('\n');

    // ==================== VIDEO TRACKS (V1, V2, ...) ====================
    // Ascending track order so V2 layers sit above V1 layers in the AE comp.
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 4. Video Tracks (V1/V2 + Bezier Velocity Speed Ramps + Motion)\n");
    js.push_str("    // --------------------------------------------------------\n");

    let mut clip_var_idx: usize = 0;
    for (track_ord, track) in tl.video_tracks.iter().enumerate() {
        let is_primary_v1 = track_ord == 0;
        let _ = writeln!(js, "    // Track: {}", track.name);

        for clip in &track.clips {
            clip_var_idx += 1;
            let var_name = format!("vLayer_{}", clip_var_idx);
            let asset_opt = asset_map.get(clip.asset_id.as_str()).copied();
            let is_video_asset = asset_opt
                .map(|a| matches!(a.media_type, MediaType::Video | MediaType::Placeholder))
                .unwrap_or(true);

            let clip_start = clip.start_sec.max(0.0);
            let clip_end = clip.end_sec.min(duration).max(clip_start + 1.0 / fps);
            let src_in = clip.source_in_sec.max(0.0);
            let src_out = clip.source_out_sec.max(src_in + (clip_end - clip_start));
            let speed = if clip.speed.is_finite() && clip.speed > 0.05 {
                clip.speed
            } else {
                1.0
            };

            let apply_ramp =
                is_video_asset && should_apply_velocity_ramp(clip, preset, is_primary_v1);
            let mute_layer_audio = if has_dedicated_audio { "true" } else { "false" };

            let _ = writeln!(
                js,
                "    var {v} = placeVideoLayer(comp, assetsById[\"{aid}\"], \"{lname}\", {st:.4}, {en:.4}, {si:.4}, {so:.4}, {spd:.4}, {mute});",
                v = var_name,
                aid = escape_js(&clip.asset_id),
                lname = escape_js(&clip.name),
                st = clip_start,
                en = clip_end,
                si = src_in,
                so = src_out,
                spd = speed,
                mute = mute_layer_audio
            );

            // Real Bezier Velocity Speed Ramp (4 Time Remap keyframes + PIXEL_MOTION)
            if apply_ramp {
                let _ = writeln!(
                    js,
                    "    applyVelocitySpeedRamp(comp, {v}, {st:.4}, {en:.4}, {si:.4}, {so:.4}, {spd:.4});",
                    v = var_name,
                    st = clip_start,
                    en = clip_end,
                    si = src_in,
                    so = src_out,
                    spd = speed
                );
            }

            // Basic Motion Keyframes (scale, position, rotation) with Easy-Ease (0, 65)
            if let Some(motion) = &clip.motion {
                emit_motion_keyframes(&mut js, &var_name, clip_start, motion);
            }

            // Opacity
            if let Some(op) = clip.opacity {
                if (op - 100.0).abs() > 0.05 {
                    let _ = writeln!(
                        js,
                        "    try {{ if ({v}) {{ {v}.property(\"ADBE Transform Group\").property(\"ADBE Opacity\").setValue({op:.2}); }} }} catch (e) {{}}",
                        v = var_name,
                        op = op.clamp(0.0, 100.0)
                    );
                }
            }

            // Subtle cross-dissolve / dip-to-black opacity ramp if a track transition aligns with clip start
            for tr in &track.transitions {
                let mid = (tr.start_sec + tr.end_sec) * 0.5;
                if (mid - clip_start).abs() <= 0.20
                    && matches!(tr.kind, TransitionKind::CrossDissolve | TransitionKind::DipToBlack)
                {
                    let fade_dur = (tr.end_sec - tr.start_sec).clamp(0.08, 0.5);
                    let _ = writeln!(
                        js,
                        "    applyOpacityFadeIn({v}, {st:.4}, {fd:.4}, {target:.2});",
                        v = var_name,
                        st = clip_start,
                        fd = fade_dur,
                        target = clip.opacity.unwrap_or(100.0).clamp(0.0, 100.0)
                    );
                    break;
                }
            }
        }
    }
    js.push('\n');

    // ==================== ADJUSTMENT LAYERS (LOOK GRADE + IMPACT SHAKE/FLASH) ====================
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 5. Adjustment Layers (Style Look Grade + Beat-Drop Impact Shake & Flash)\n");
    js.push_str("    // --------------------------------------------------------\n");
    emit_look_grade_adjustment_layer(&mut js, preset);
    emit_impact_shake_flash_layer(&mut js, preset, &beat_drop_hits);
    js.push('\n');

    // ==================== KINETIC CAPTIONS ====================
    if !tl.captions.is_empty() {
        js.push_str("    // --------------------------------------------------------\n");
        js.push_str("    // 6. Kinetic Captions (4-Frame 88% -> 100% Pop-In Ease, Lower-Third Safe)\n");
        js.push_str("    // --------------------------------------------------------\n");
        let (fill_r, fill_g, fill_b) = caption_fill_rgb(preset);
        for cue in &tl.captions {
            emit_kinetic_caption(&mut js, cue, duration, fill_r, fill_g, fill_b);
        }
        js.push('\n');
    }

    // ==================== FINISH & OPEN COMP ====================
    js.push_str("    try { comp.openInViewer(); } catch (e) {}\n");
    js.push_str("  } catch (err) {\n");
    js.push_str("    try { alert(\"CutCraft AE Export Error: \" + err.toString()); } catch (e2) {}\n");
    js.push_str("  } finally {\n");
    js.push_str("    app.endUndoGroup();\n");
    js.push_str("  }\n");
    js.push_str("})();\n");

    js
}

fn should_apply_velocity_ramp(clip: &ClipItem, preset: &str, is_primary_v1: bool) -> bool {
    let dur = clip.end_sec - clip.start_sec;
    if dur < 0.40 {
        return false;
    }
    if is_high_energy_clip(clip) {
        return true;
    }
    if let Some(m) = &clip.motion {
        if m.scale_keyframes.len() >= 2 {
            let delta = (m.scale_keyframes.last().unwrap().value - m.scale_keyframes[0].value).abs();
            if delta >= 8.0 {
                return true;
            }
        }
    }
    is_primary_v1 && matches!(preset, "movie_edit" | "velocity" | "horror_edit")
}

fn timeline_has_auto_sfx(tl: &TimelineIR) -> bool {
    tl.audio_tracks.iter().any(|t| {
        t.name.to_ascii_lowercase().contains("auto sfx")
            || t.clips.iter().any(|c| c.asset_id.starts_with("sfx-"))
    })
}

fn sfx_kind_to_js_key(kind: SfxKind) -> &'static str {
    match kind {
        SfxKind::Whoosh => "whoosh",
        SfxKind::BassDrop => "bass_drop",
        SfxKind::Riser => "riser",
        SfxKind::HorrorSting => "horror_sting",
    }
}

fn collect_impact_timestamps(tl: &TimelineIR, preset: &str) -> Vec<f64> {
    let duration = tl.duration_sec.max(0.0);
    let mut hits: Vec<f64> = Vec::new();

    let beat_markers: Vec<f64> = tl
        .markers
        .iter()
        .filter(|m| is_beat_or_drop_marker(&m.name, &m.comment, &m.color))
        .map(|m| m.time_sec)
        .filter(|&t| t > 0.05 && t < duration - 0.05)
        .collect();

    if let Some(v1) = tl.video_tracks.first() {
        for (idx, clip) in v1.clips.iter().enumerate() {
            if idx == 0 {
                continue;
            }
            let cut_t = clip.start_sec;
            if cut_t <= 0.05 || cut_t >= duration - 0.05 {
                continue;
            }
            let near_beat = beat_markers.iter().any(|&b| (b - cut_t).abs() <= 0.14);
            let high_energy = is_high_energy_clip(clip);
            if near_beat
                || high_energy
                || matches!(preset, "movie_edit" | "velocity" | "horror_edit")
            {
                hits.push(cut_t);
            }
        }
    }

    // Add WhipFlash transition centers
    for track in &tl.video_tracks {
        for tr in &track.transitions {
            if tr.kind == TransitionKind::WhipFlash {
                let mid = (tr.start_sec + tr.end_sec) * 0.5;
                if mid > 0.05 && mid < duration - 0.05 {
                    hits.push(mid);
                }
            }
        }
    }

    // Fallback to strong beat markers if no cut-based impacts were found
    if hits.is_empty() {
        hits.extend(beat_markers.into_iter().take(12));
    }

    hits.sort_by(|a, b| a.total_cmp(b));
    let min_spacing = match preset {
        "velocity" => 0.45,
        "movie_edit" | "horror_edit" => 0.65,
        _ => 0.90,
    };
    let mut filtered: Vec<f64> = Vec::new();
    for t in hits {
        if filtered
            .last()
            .map(|&prev| t - prev >= min_spacing)
            .unwrap_or(true)
        {
            filtered.push((t * 1000.0).round() / 1000.0);
        }
        if filtered.len() >= 24 {
            break;
        }
    }
    filtered
}

fn emit_motion_keyframes(
    js: &mut String,
    layer_var: &str,
    clip_start: f64,
    motion: &MotionTransform,
) {
    // Scale keyframes (multiplied by the layer's auto-fit cover scale!)
    if !motion.scale_keyframes.is_empty() {
        let mut times = Vec::with_capacity(motion.scale_keyframes.len());
        let mut vals = Vec::with_capacity(motion.scale_keyframes.len());
        for kf in &motion.scale_keyframes {
            times.push(format!("{:.4}", (clip_start + kf.time_sec).max(0.0)));
            vals.push(format!("{:.3}", kf.value));
        }
        let _ = writeln!(
            js,
            "    applyScaleKeyframes({v}, [{t}], [{vals}], 65);",
            v = layer_var,
            t = times.join(", "),
            vals = vals.join(", ")
        );
    } else if (motion.scale - 100.0).abs() > 0.05 {
        let _ = writeln!(
            js,
            "    applyStaticScaleFactor({v}, {s:.3});",
            v = layer_var,
            s = motion.scale
        );
    }

    // Position keyframes (FCP7 relative offsets -> AE pixel coordinates)
    if !motion.position_keyframes.is_empty() {
        let mut pts = Vec::with_capacity(motion.position_keyframes.len());
        for kf in &motion.position_keyframes {
            pts.push(format!(
                "[{:.4}, {:.5}, {:.5}]",
                (clip_start + kf.time_sec).max(0.0),
                kf.x,
                kf.y
            ));
        }
        let _ = writeln!(
            js,
            "    applyPositionKeyframes(comp, {v}, [{pts}], 65);",
            v = layer_var,
            pts = pts.join(", ")
        );
    } else if motion.center_x.abs() > 1e-4 || motion.center_y.abs() > 1e-4 {
        let _ = writeln!(
            js,
            "    try {{ if ({v}) {{ {v}.property(\"ADBE Transform Group\").property(\"ADBE Position\").setValue([comp.width * (0.5 + {cx:.5}), comp.height * (0.5 + {cy:.5})]); }} }} catch (e) {{}}",
            v = layer_var,
            cx = motion.center_x,
            cy = motion.center_y
        );
    }

    // Rotation
    if motion.rotation.abs() > 0.01 {
        let _ = writeln!(
            js,
            "    try {{ if ({v}) {{ {v}.property(\"ADBE Transform Group\").property(\"ADBE Rotate Z\").setValue({rot:.3}); }} }} catch (e) {{}}",
            v = layer_var,
            rot = motion.rotation
        );
    }
}

fn emit_look_grade_adjustment_layer(js: &mut String, preset: &str) {
    let label = match preset {
        "movie_edit" => "CutCraft - Grade (Movie/Lanterns Teal-Emerald)",
        "velocity" => "CutCraft - Grade (Velocity Punch & Glow)",
        "horror_edit" => "CutCraft - Grade (Horror Cold Desat + Grain)",
        "dark_psychology" => "CutCraft - Grade (Dark Psychology Warm Shadows)",
        "ai_pov" => "CutCraft - Grade (AI POV Cinematic Contrast)",
        _ => "CutCraft - Grade (Reel Recreate Crisp Look)",
    };

    let _ = writeln!(
        js,
        "    var gradeAdj = comp.layers.addSolid([1, 1, 1], \"{}\", comp.width, comp.height, 1.0, comp.duration);",
        escape_js(label)
    );
    js.push_str("    gradeAdj.adjustmentLayer = true;\n");
    js.push_str("    gradeAdj.label = 5;\n");

    match preset {
        "movie_edit" | "velocity" => {
            // Moody teal-emerald contrast + subtle cinematic Glow
            js.push_str("    try {\n");
            js.push_str("      var bc = gradeAdj.Effects.addProperty(\"ADBE Brightness & Contrast 2\");\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0001\").setValue(-6);\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0002\").setValue(28);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var cb = gradeAdj.Effects.addProperty(\"ADBE Color Balance 2\");\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0001\").setValue(-12);\n"); // Shadow Red
            js.push_str("      cb.property(\"ADBE Color Balance 2-0002\").setValue(7);\n");   // Shadow Green (emerald)
            js.push_str("      cb.property(\"ADBE Color Balance 2-0003\").setValue(11);\n");  // Shadow Blue (teal)
            js.push_str("      cb.property(\"ADBE Color Balance 2-0007\").setValue(5);\n");   // Highlight Red
            js.push_str("      cb.property(\"ADBE Color Balance 2-0009\").setValue(-4);\n");  // Highlight Blue
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var glow = gradeAdj.Effects.addProperty(\"ADBE Glo2\");\n");
            js.push_str("      glow.property(\"ADBE Glo2-0002\").setValue(72);\n");   // Threshold %
            js.push_str("      glow.property(\"ADBE Glo2-0003\").setValue(28);\n");   // Glow Radius
            js.push_str("      glow.property(\"ADBE Glo2-0004\").setValue(0.45);\n"); // Glow Intensity
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var vig = gradeAdj.Effects.addProperty(\"CC Vignette\");\n");
            js.push_str("      vig.property(1).setValue(42);\n");
            js.push_str("    } catch (e) {}\n");
        }
        "horror_edit" => {
            // Cold desaturated contrast + Vignette + live Film Grain expression
            js.push_str("    try {\n");
            js.push_str("      var hs = gradeAdj.Effects.addProperty(\"ADBE HUE SATURATION\");\n");
            js.push_str("      hs.property(\"ADBE HUE SATURATION-0005\").setValue(-38);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var bc = gradeAdj.Effects.addProperty(\"ADBE Brightness & Contrast 2\");\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0001\").setValue(-14);\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0002\").setValue(42);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var cb = gradeAdj.Effects.addProperty(\"ADBE Color Balance 2\");\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0001\").setValue(-14);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0002\").setValue(-2);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0003\").setValue(14);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var vig = gradeAdj.Effects.addProperty(\"CC Vignette\");\n");
            js.push_str("      vig.property(1).setValue(72);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var grain = gradeAdj.Effects.addProperty(\"ADBE Noise2\");\n");
            js.push_str("      grain.property(\"ADBE Noise2-0001\").setValue(9.5);\n");
            js.push_str("      grain.property(\"ADBE Noise2-0001\").expression = \"9.5 + Math.sin(time * 41.0) * 2.5\";\n");
            js.push_str("      grain.property(\"ADBE Noise2-0002\").setValue(0);\n"); // Monochrome film grain
            js.push_str("    } catch (e) {}\n");
        }
        "dark_psychology" => {
            // High-contrast warm shadows + deep vignette
            js.push_str("    try {\n");
            js.push_str("      var bc = gradeAdj.Effects.addProperty(\"ADBE Brightness & Contrast 2\");\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0001\").setValue(-10);\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0002\").setValue(38);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var hs = gradeAdj.Effects.addProperty(\"ADBE HUE SATURATION\");\n");
            js.push_str("      hs.property(\"ADBE HUE SATURATION-0005\").setValue(-22);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var cb = gradeAdj.Effects.addProperty(\"ADBE Color Balance 2\");\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0001\").setValue(10);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0002\").setValue(3);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0003\").setValue(-10);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0004\").setValue(6);\n");
            js.push_str("      cb.property(\"ADBE Color Balance 2-0006\").setValue(-6);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var vig = gradeAdj.Effects.addProperty(\"CC Vignette\");\n");
            js.push_str("      vig.property(1).setValue(76);\n");
            js.push_str("    } catch (e) {}\n");
        }
        "ai_pov" => {
            // Hyper-real clean contrast + soft highlight bloom
            js.push_str("    try {\n");
            js.push_str("      var bc = gradeAdj.Effects.addProperty(\"ADBE Brightness & Contrast 2\");\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0001\").setValue(-3);\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0002\").setValue(22);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var glow = gradeAdj.Effects.addProperty(\"ADBE Glo2\");\n");
            js.push_str("      glow.property(\"ADBE Glo2-0002\").setValue(78);\n");
            js.push_str("      glow.property(\"ADBE Glo2-0003\").setValue(22);\n");
            js.push_str("      glow.property(\"ADBE Glo2-0004\").setValue(0.32);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var vig = gradeAdj.Effects.addProperty(\"CC Vignette\");\n");
            js.push_str("      vig.property(1).setValue(34);\n");
            js.push_str("    } catch (e) {}\n");
        }
        _ => {
            // Reel recreate: crisp contrast + subtle vibrance + light vignette
            js.push_str("    try {\n");
            js.push_str("      var bc = gradeAdj.Effects.addProperty(\"ADBE Brightness & Contrast 2\");\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0001\").setValue(2);\n");
            js.push_str("      bc.property(\"ADBE Brightness & Contrast 2-0002\").setValue(18);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var hs = gradeAdj.Effects.addProperty(\"ADBE HUE SATURATION\");\n");
            js.push_str("      hs.property(\"ADBE HUE SATURATION-0005\").setValue(10);\n");
            js.push_str("    } catch (e) {}\n");
            js.push_str("    try {\n");
            js.push_str("      var vig = gradeAdj.Effects.addProperty(\"CC Vignette\");\n");
            js.push_str("      vig.property(1).setValue(28);\n");
            js.push_str("    } catch (e) {}\n");
        }
    }
}

fn emit_impact_shake_flash_layer(js: &mut String, preset: &str, hits: &[f64]) {
    let shake_amp: f64 = match preset {
        "velocity" | "movie_edit" => 36.0,
        "horror_edit" => 44.0,
        "dark_psychology" => 22.0,
        _ => 28.0,
    };
    let flash_peak: f64 = match preset {
        "horror_edit" | "velocity" | "movie_edit" => 1.8,
        "dark_psychology" => 1.35,
        _ => 1.6,
    };
    let hits_literal = hits
        .iter()
        .map(|t| format!("{:.4}", t))
        .collect::<Vec<_>>()
        .join(", ");

    js.push_str("    var impactAdj = comp.layers.addSolid([1, 1, 1], \"CutCraft - Impact Shake & Exposure Flash\", comp.width, comp.height, 1.0, comp.duration);\n");
    js.push_str("    impactAdj.adjustmentLayer = true;\n");
    js.push_str("    impactAdj.label = 1;\n");
    let _ = writeln!(js, "    var impactHits = [{}];", hits_literal);

    // Motion Tile (ADBE Tile) with Mirror Edges + wiggle expression burst on beat-drop cuts
    let _ = writeln!(
        js,
        "    try {{\n\
         \x20     var tile = impactAdj.Effects.addProperty(\"ADBE Tile\");\n\
         \x20     tile.property(\"ADBE Tile-0002\").setValue(140);\n\
         \x20     tile.property(\"ADBE Tile-0003\").setValue(140);\n\
         \x20     tile.property(\"ADBE Tile-0006\").setValue(1);\n\
         \x20     var shakeExpr = \"var hits = [{hits}];\\n\" +\n\
         \x20       \"var amp = 0;\\n\" +\n\
         \x20       \"for (var i = 0; i < hits.length; i++) {{\\n\" +\n\
         \x20       \"  var dt = time - hits[i];\\n\" +\n\
         \x20       \"  if (dt >= 0 && dt < 0.24) {{\\n\" +\n\
         \x20       \"    amp = Math.max(amp, {amp:.1} * Math.exp(-dt * 15.0));\\n\" +\n\
         \x20       \"  }}\\n\" +\n\
         \x20       \"}}\\n\" +\n\
         \x20       \"amp > 0.2 ? wiggle(26, amp) : value;\";\n\
         \x20     tile.property(\"ADBE Tile-0001\").expression = shakeExpr;\n\
         \x20   }} catch (e) {{}}",
        hits = hits_literal,
        amp = shake_amp
    );

    // Exposure Flash (ADBE Exposure2) decaying from +1.8 -> 0.0 over 6 frames
    let _ = writeln!(
        js,
        "    try {{\n\
         \x20     var expFx = impactAdj.Effects.addProperty(\"ADBE Exposure2\");\n\
         \x20     var expProp = expFx.property(\"ADBE Exposure2-0003\");\n\
         \x20     var frameDur = 1.0 / comp.frameRate;\n\
         \x20     expProp.setValue(0.0);\n\
         \x20     for (var hi = 0; hi < impactHits.length; hi++) {{\n\
         \x20       var ht = impactHits[hi];\n\
         \x20       var preT = Math.max(0.0, ht - frameDur);\n\
         \x20       var decayT = Math.min(comp.duration, ht + 6.0 * frameDur);\n\
         \x20       expProp.setValueAtTime(preT, 0.0);\n\
         \x20       expProp.setValueAtTime(ht, {peak:.2});\n\
         \x20       expProp.setValueAtTime(decayT, 0.0);\n\
         \x20     }}\n\
         \x20     applyEasyEaseAll(expProp, 70);\n\
         \x20   }} catch (e) {{}}",
        peak = flash_peak
    );
}

fn caption_fill_rgb(preset: &str) -> (f64, f64, f64) {
    match preset {
        "horror_edit" => (0.92, 0.95, 1.0),
        "dark_psychology" => (0.98, 0.92, 0.78),
        _ => (1.0, 1.0, 1.0),
    }
}

fn emit_kinetic_caption(
    js: &mut String,
    cue: &CaptionCue,
    comp_duration: f64,
    fill_r: f64,
    fill_g: f64,
    fill_b: f64,
) {
    let text = cue.text.trim();
    if text.is_empty() {
        return;
    }
    let start = cue.start_sec.clamp(0.0, comp_duration);
    let end = cue.end_sec.clamp(start + 0.08, comp_duration.max(start + 0.08));
    let _ = writeln!(
        js,
        "    addKineticCaption(comp, \"{}\", {:.4}, {:.4}, [{:.3}, {:.3}, {:.3}]);",
        escape_js(text),
        start,
        end,
        fill_r,
        fill_g,
        fill_b
    );
}

fn escape_js(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// ES3-compatible After Effects ExtendScript helper library embedded in the generated `.jsx`.
const AE_JS_HELPERS: &str = r#"    // --------------------------------------------------------
    // Helper Functions (strict ES3 ExtendScript)
    // --------------------------------------------------------
    function normalizePathKey(p) {
      return String(p).replace(/\\/g, "/").toLowerCase();
    }

    function importMediaDedup(filePath, targetBin, cache) {
      if (!filePath) { return null; }
      var key = normalizePathKey(filePath);
      if (cache[key]) { return cache[key]; }
      try {
        var f = new File(filePath);
        if (!f.exists) { return null; }
        var opts = new ImportOptions(f);
        var item = app.project.importFile(opts);
        if (item && targetBin) {
          item.parentFolder = targetBin;
        }
        cache[key] = item;
        return item;
      } catch (e) {
        return null;
      }
    }

    function applyEasyEaseAll(prop, influence) {
      try {
        if (!prop || !prop.numKeys || prop.numKeys < 1) { return; }
        var ease = new KeyframeEase(0, influence);
        var arr;
        var pvt = prop.propertyValueType;
        if (pvt === PropertyValueType.TwoD) {
          arr = [ease, ease];
        } else if (pvt === PropertyValueType.ThreeD) {
          arr = [ease, ease, ease];
        } else {
          arr = [ease];
        }
        for (var k = 1; k <= prop.numKeys; k++) {
          prop.setTemporalEaseAtKey(k, arr, arr);
        }
      } catch (e) {}
    }

    function computeCoverScale(comp, layer) {
      try {
        if (layer && layer.source && layer.source.width > 0 && layer.source.height > 0) {
          var sx = (comp.width / layer.source.width) * 100.0;
          var sy = (comp.height / layer.source.height) * 100.0;
          return Math.max(sx, sy);
        }
      } catch (e) {}
      return 100.0;
    }

    function placeAudioLayer(comp, footage, layerName, startSec, endSec, srcInSec, volumeDb) {
      if (!footage) { return null; }
      try {
        var lyr = comp.layers.add(footage);
        lyr.name = layerName;
        lyr.startTime = startSec - srcInSec;
        lyr.inPoint = startSec;
        lyr.outPoint = Math.min(comp.duration, endSec);
        try {
          var lvl = lyr.property("ADBE Audio Group").property("ADBE Audio Levels");
          if (lvl) { lvl.setValue([volumeDb, volumeDb]); }
        } catch (e1) {}
        return lyr;
      } catch (e) {
        return null;
      }
    }

    function placeVideoLayer(comp, footage, layerName, startSec, endSec, srcInSec, srcOutSec, speed, muteAudio) {
      var lyr = null;
      try {
        if (footage) {
          lyr = comp.layers.add(footage);
        } else {
          lyr = comp.layers.addSolid([0.08, 0.09, 0.12], layerName + " [Offline]", comp.width, comp.height, 1.0, Math.max(0.1, endSec - startSec));
        }
        lyr.name = layerName;
        var safeSpeed = (speed && speed > 0.05) ? speed : 1.0;
        if (footage && Math.abs(safeSpeed - 1.0) > 0.01) {
          try { lyr.stretch = 100.0 / safeSpeed; } catch (e0) {}
        }
        lyr.startTime = footage ? (startSec - (srcInSec / safeSpeed)) : startSec;
        lyr.inPoint = startSec;
        lyr.outPoint = Math.min(comp.duration, endSec);
        lyr.motionBlur = true;
        if (muteAudio && lyr.hasAudio) {
          try { lyr.audioEnabled = false; } catch (e1) {}
        }
        var baseScale = computeCoverScale(comp, lyr);
        lyr.comment = "cutcraft_base_scale=" + baseScale.toFixed(4);
        try {
          lyr.property("ADBE Transform Group").property("ADBE Scale").setValue([baseScale, baseScale]);
        } catch (e2) {}
      } catch (e) {}
      return lyr;
    }

    function getLayerBaseScale(lyr) {
      try {
        if (lyr && lyr.comment && lyr.comment.indexOf("cutcraft_base_scale=") === 0) {
          var parsed = parseFloat(lyr.comment.substring("cutcraft_base_scale=".length));
          if (!isNaN(parsed) && parsed > 1.0) { return parsed; }
        }
      } catch (e) {}
      return 100.0;
    }

    // Real 4-keyframe Bezier Velocity Speed Ramp:
    // Fast ramp-in (0% -> 35%) -> buttery slow-mo hero peak (35% -> 70%) -> fast whip-out (70% -> 100%)
    function applyVelocitySpeedRamp(comp, lyr, startSec, endSec, srcInSec, srcOutSec, speed) {
      if (!lyr) { return; }
      try {
        if (!lyr.canSetTimeRemapEnabled) { return; }
        var dur = endSec - startSec;
        if (dur < 0.35) { return; }

        // Reset stretch to 100% because Time Remap takes full control of timing
        try { lyr.stretch = 100.0; } catch (e0) {}
        lyr.startTime = startSec - srcInSec;
        lyr.timeRemapEnabled = true;
        try { lyr.frameBlendingType = FrameBlendingType.PIXEL_MOTION; } catch (e1) {}
        lyr.inPoint = startSec;
        lyr.outPoint = Math.min(comp.duration, endSec);

        var tr = lyr.property("ADBE Time Remapping");
        if (!tr) { return; }

        var frameDur = 1.0 / comp.frameRate;
        var maxSrc = (lyr.source && lyr.source.duration > frameDur * 2) ? (lyr.source.duration - frameDur) : Math.max(srcOutSec, srcInSec + dur);
        var desiredSpan = Math.max(frameDur * 4, (srcOutSec - srcInSec) * ((speed && speed > 0.05) ? speed : 1.0));
        var v0 = Math.min(Math.max(0.0, srcInSec), Math.max(0.0, maxSrc - frameDur * 4));
        var availSpan = Math.min(desiredSpan, Math.max(frameDur * 4, maxSrc - v0));

        var t0 = startSec;
        var t1 = startSec + dur * 0.35;
        var t2 = startSec + dur * 0.70;
        var t3 = Math.min(comp.duration, endSec);

        var v1 = Math.min(maxSrc, v0 + availSpan * 0.42);
        var v2 = Math.min(maxSrc, Math.max(v1 + frameDur, v0 + availSpan * 0.58));
        var v3 = Math.min(maxSrc, Math.max(v2 + frameDur, v0 + availSpan));

        tr.setValueAtTime(t0, v0);
        tr.setValueAtTime(t1, v1);
        tr.setValueAtTime(t2, v2);
        tr.setValueAtTime(t3, v3);

        // Remove AE's auto-generated boundary keys that are outside our 4 velocity points
        for (var k = tr.numKeys; k >= 1; k--) {
          var kt = tr.keyTime(k);
          var keep = (Math.abs(kt - t0) < 0.002) || (Math.abs(kt - t1) < 0.002) || (Math.abs(kt - t2) < 0.002) || (Math.abs(kt - t3) < 0.002);
          if (!keep && tr.numKeys > 4) {
            tr.removeKey(k);
          }
        }

        // Apply smooth Bezier temporal ease curves (fast entry -> slow-mo valley -> fast whip-out)
        var fastSpeed = Math.max(0.8, (availSpan / Math.max(0.1, dur)) * 1.85);
        var slowSpeed = Math.max(0.15, (availSpan / Math.max(0.1, dur)) * 0.40);

        for (var j = 1; j <= tr.numKeys; j++) {
          var jt = tr.keyTime(j);
          try {
            tr.setInterpolationTypeAtKey(j, KeyframeInterpolationType.BEZIER, KeyframeInterpolationType.BEZIER);
            if (Math.abs(jt - t0) < 0.002) {
              tr.setTemporalEaseAtKey(j, [new KeyframeEase(fastSpeed, 60)], [new KeyframeEase(fastSpeed, 72)]);
            } else if (Math.abs(jt - t1) < 0.002) {
              tr.setTemporalEaseAtKey(j, [new KeyframeEase(slowSpeed, 78)], [new KeyframeEase(slowSpeed, 68)]);
            } else if (Math.abs(jt - t2) < 0.002) {
              tr.setTemporalEaseAtKey(j, [new KeyframeEase(slowSpeed, 68)], [new KeyframeEase(slowSpeed, 78)]);
            } else if (Math.abs(jt - t3) < 0.002) {
              tr.setTemporalEaseAtKey(j, [new KeyframeEase(fastSpeed, 72)], [new KeyframeEase(fastSpeed, 60)]);
            }
          } catch (e2) {}
        }
      } catch (e) {}
    }

    function applyStaticScaleFactor(lyr, scalePct) {
      try {
        if (!lyr) { return; }
        var base = getLayerBaseScale(lyr);
        var finalScale = base * (scalePct / 100.0);
        lyr.property("ADBE Transform Group").property("ADBE Scale").setValue([finalScale, finalScale]);
      } catch (e) {}
    }

    function applyScaleKeyframes(lyr, times, scalePcts, influence) {
      try {
        if (!lyr || !times || times.length === 0) { return; }
        var base = getLayerBaseScale(lyr);
        var prop = lyr.property("ADBE Transform Group").property("ADBE Scale");
        for (var i = 0; i < times.length; i++) {
          var s = base * (scalePcts[i] / 100.0);
          prop.setValueAtTime(times[i], [s, s]);
        }
        applyEasyEaseAll(prop, influence);
      } catch (e) {}
    }

    function applyPositionKeyframes(comp, lyr, pts, influence) {
      try {
        if (!lyr || !pts || pts.length === 0) { return; }
        var prop = lyr.property("ADBE Transform Group").property("ADBE Position");
        for (var i = 0; i < pts.length; i++) {
          var t = pts[i][0];
          var px = comp.width * (0.5 + pts[i][1]);
          var py = comp.height * (0.5 + pts[i][2]);
          prop.setValueAtTime(t, [px, py]);
        }
        applyEasyEaseAll(prop, influence);
      } catch (e) {}
    }

    function applyOpacityFadeIn(lyr, startSec, fadeDur, targetOpacity) {
      try {
        if (!lyr) { return; }
        var op = lyr.property("ADBE Transform Group").property("ADBE Opacity");
        op.setValueAtTime(startSec, 0.0);
        op.setValueAtTime(startSec + fadeDur, targetOpacity);
        applyEasyEaseAll(op, 65);
      } catch (e) {}
    }

    function addKineticCaption(comp, textStr, startSec, endSec, fillRgb) {
      try {
        var txtLayer = comp.layers.addText(textStr);
        txtLayer.name = "Caption - " + textStr.substring(0, 28);
        txtLayer.inPoint = startSec;
        txtLayer.outPoint = Math.min(comp.duration, endSec);
        txtLayer.motionBlur = true;

        var srcText = txtLayer.property("ADBE Text Properties").property("ADBE Text Document");
        var doc = srcText.value;
        doc.fontSize = Math.max(24, Math.round(comp.width * 0.062));
        doc.fillColor = fillRgb;
        doc.applyFill = true;
        doc.applyStroke = true;
        doc.strokeColor = [0, 0, 0];
        doc.strokeWidth = Math.max(4, Math.round(comp.width * 0.007));
        doc.strokeOverFill = false;
        doc.justification = ParagraphJustification.CENTER_JUSTIFY;
        try { doc.font = "Montserrat-Black"; } catch (ef1) {
          try { doc.font = "Arial-BoldMT"; } catch (ef2) {}
        }
        srcText.setValue(doc);

        // Center anchor point on rendered text bounds & place in lower-third safe zone
        try {
          var rect = txtLayer.sourceRectAtTime(startSec + 0.05, false);
          txtLayer.property("ADBE Transform Group").property("ADBE Anchor Point").setValue([
            rect.left + rect.width * 0.5,
            rect.top + rect.height * 0.5
          ]);
        } catch (er) {}
        txtLayer.property("ADBE Transform Group").property("ADBE Position").setValue([
          comp.width * 0.5,
          comp.height * 0.78
        ]);

        // Pop-in scale ease: 88% -> 100% over 4 frames
        var popDur = 4.0 / comp.frameRate;
        var scaleProp = txtLayer.property("ADBE Transform Group").property("ADBE Scale");
        scaleProp.setValueAtTime(startSec, [88, 88]);
        scaleProp.setValueAtTime(Math.min(endSec, startSec + popDur), [100, 100]);
        applyEasyEaseAll(scaleProp, 75);

        // Subtle crisp drop shadow for legibility
        try {
          var ds = txtLayer.Effects.addProperty("ADBE Drop Shadow");
          ds.property("ADBE Drop Shadow-0002").setValue(185);
          ds.property("ADBE Drop Shadow-0004").setValue(8);
          ds.property("ADBE Drop Shadow-0005").setValue(18);
        } catch (eds) {}
      } catch (e) {}
    }
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PositionKeyframe, ScalarKeyframe, TimelineMarker, Track};

    fn make_test_timeline() -> TimelineIR {
        TimelineIR {
            id: "ae-test-1".to_string(),
            name: "Lanterns \"Hero\" Edit".to_string(),
            width: 1080,
            height: 1920,
            fps: 60.0,
            ntsc: false,
            sample_rate: 48_000,
            duration_sec: 6.0,
            assets: vec![
                MediaAsset {
                    id: "asset-1".to_string(),
                    name: "clip_a.mp4".to_string(),
                    path: "C:\\footage\\clip_a.mp4".to_string(),
                    media_type: MediaType::Video,
                    duration_sec: 12.0,
                    fps: 60.0,
                    width: 1920,
                    height: 1080,
                    has_audio: true,
                    sample_rate: 48_000,
                    audio_channels: 2,
                },
                MediaAsset {
                    id: "asset-audio".to_string(),
                    name: "track.wav".to_string(),
                    path: "C:\\footage\\track.wav".to_string(),
                    media_type: MediaType::Audio,
                    duration_sec: 12.0,
                    fps: 60.0,
                    width: 0,
                    height: 0,
                    has_audio: true,
                    sample_rate: 48_000,
                    audio_channels: 2,
                },
            ],
            video_tracks: vec![
                Track {
                    index: 1,
                    name: "V1 - Main".to_string(),
                    clips: vec![
                        ClipItem {
                            id: "v1-1".to_string(),
                            name: "Shot_01_Hero".to_string(),
                            asset_id: "asset-1".to_string(),
                            start_sec: 0.0,
                            end_sec: 2.0,
                            source_in_sec: 1.0,
                            source_out_sec: 3.0,
                            speed: 1.0,
                            motion: Some(MotionTransform {
                                scale: 105.0,
                                center_x: 0.0,
                                center_y: 0.0,
                                rotation: 1.5,
                                scale_keyframes: vec![
                                    ScalarKeyframe {
                                        time_sec: 0.0,
                                        value: 100.0,
                                    },
                                    ScalarKeyframe {
                                        time_sec: 2.0,
                                        value: 112.0,
                                    },
                                ],
                                position_keyframes: vec![
                                    PositionKeyframe {
                                        time_sec: 0.0,
                                        x: -0.02,
                                        y: 0.0,
                                    },
                                    PositionKeyframe {
                                        time_sec: 2.0,
                                        x: 0.02,
                                        y: 0.0,
                                    },
                                ],
                            }),
                            opacity: Some(100.0),
                            volume_db: None,
                            label: Some("Mango".to_string()),
                            notes: Some("motion=high_energy velocity".to_string()),
                            linked_clip_id: None,
                        },
                        ClipItem {
                            id: "v1-2".to_string(),
                            name: "Shot_02_Drop".to_string(),
                            asset_id: "asset-1".to_string(),
                            start_sec: 2.0,
                            end_sec: 6.0,
                            source_in_sec: 4.0,
                            source_out_sec: 8.0,
                            speed: 1.2,
                            motion: None,
                            opacity: Some(100.0),
                            volume_db: None,
                            label: Some("Violet".to_string()),
                            notes: Some("beat drop speed ramp".to_string()),
                            linked_clip_id: None,
                        },
                    ],
                    transitions: Vec::new(),
                },
                Track {
                    index: 2,
                    name: "V2 - Accents".to_string(),
                    clips: vec![ClipItem {
                        id: "v2-1".to_string(),
                        name: "Accent_Overlay".to_string(),
                        asset_id: "asset-1".to_string(),
                        start_sec: 2.0,
                        end_sec: 3.5,
                        source_in_sec: 0.0,
                        source_out_sec: 1.5,
                        speed: 1.0,
                        motion: Some(MotionTransform {
                            scale: 55.0,
                            center_x: 0.0,
                            center_y: -0.12,
                            rotation: 0.0,
                            scale_keyframes: Vec::new(),
                            position_keyframes: Vec::new(),
                        }),
                        opacity: Some(90.0),
                        volume_db: None,
                        label: Some("Violet".to_string()),
                        notes: Some("PiP overlay".to_string()),
                        linked_clip_id: None,
                    }],
                    transitions: Vec::new(),
                },
            ],
            audio_tracks: vec![Track {
                index: 1,
                name: "A1 - Music".to_string(),
                clips: vec![ClipItem {
                    id: "a1-1".to_string(),
                    name: "Main_Music".to_string(),
                    asset_id: "asset-audio".to_string(),
                    start_sec: 0.0,
                    end_sec: 6.0,
                    source_in_sec: 0.0,
                    source_out_sec: 6.0,
                    speed: 1.0,
                    motion: None,
                    opacity: None,
                    volume_db: Some(-1.0),
                    label: None,
                    notes: None,
                    linked_clip_id: None,
                }],
                transitions: Vec::new(),
            }],
            captions: vec![CaptionCue {
                index: 1,
                start_sec: 0.2,
                end_sec: 1.8,
                text: "IN BRIGHTEST DAY".to_string(),
                style: None,
            }],
            markers: vec![TimelineMarker {
                name: "Beat 1".to_string(),
                comment: "Onset @ 2.00s".to_string(),
                time_sec: 2.0,
                color: "magenta".to_string(),
            }],
            metadata: HashMap::new(),
        }
    }

    fn mock_sfx_bank() -> SfxBankPaths {
        SfxBankPaths {
            whoosh: Some("C:\\sfx\\whoosh.wav".to_string()),
            bass_drop: Some("C:\\sfx\\bass_drop.wav".to_string()),
            riser: Some("C:\\sfx\\riser.wav".to_string()),
            horror_sting: Some("C:\\sfx\\horror_sting.wav".to_string()),
        }
    }

    #[test]
    fn exports_complete_movie_edit_ae_extendscript_with_speed_ramps_and_effects() {
        let tl = make_test_timeline();
        let jsx = export_after_effects_jsx(&tl, "movie_edit", &mock_sfx_bank());

        // Undo group & comp settings
        assert!(jsx.contains("app.beginUndoGroup(\"CutCraft - \" + compName);"));
        assert!(jsx.contains("app.endUndoGroup();"));
        assert!(jsx.contains("addComp(compName, 1080, 1920, 1.0, 6.0000, 60.0000)"));
        assert!(jsx.contains("comp.motionBlur = true;"));
        assert!(jsx.contains("comp.shutterAngle = 180;"));

        // Velocity speed ramp + Bezier ease + Pixel Motion frame blending
        assert!(jsx.contains("applyVelocitySpeedRamp(comp, vLayer_1,"));
        assert!(jsx.contains("applyVelocitySpeedRamp(comp, vLayer_2,"));
        assert!(jsx.contains("lyr.timeRemapEnabled = true;"));
        assert!(jsx.contains("FrameBlendingType.PIXEL_MOTION"));
        assert!(jsx.contains("setTemporalEaseAtKey"));
        assert!(jsx.contains("new KeyframeEase("));

        // Motion keyframes & Easy-Ease 65
        assert!(jsx.contains("applyScaleKeyframes(vLayer_1,"));
        assert!(jsx.contains("applyPositionKeyframes(comp, vLayer_1,"));
        assert!(jsx.contains("ADBE Rotate Z"));

        // Adjustment layers: Impact Shake + Exposure Flash + Movie Teal-Emerald Glow
        assert!(jsx.contains("ADBE Tile"));
        assert!(jsx.contains("wiggle(26, amp)"));
        assert!(jsx.contains("ADBE Exposure2"));
        assert!(jsx.contains("1.80"));
        assert!(jsx.contains("ADBE Glo2"));
        assert!(jsx.contains("ADBE Color Balance 2"));

        // Kinetic captions + Audio A1 & Auto SFX A2
        assert!(jsx.contains("addKineticCaption(comp, \"IN BRIGHTEST DAY\""));
        assert!(jsx.contains("[88, 88]"));
        assert!(jsx.contains("[A1 - Music] Main_Music"));
        assert!(jsx.contains("[A2 - Auto SFX]"));
        assert!(jsx.contains("sfxByKey[\"bass_drop\"]"));

        // Strict ES3 sanity: no `const ` or `let ` declarations in generated JSX
        assert!(!jsx.contains("\n    const "));
        assert!(!jsx.contains("\n    let "));
    }

    #[test]
    fn exports_horror_and_dark_psychology_style_presets_distinctly() {
        let tl = make_test_timeline();
        let sfx = mock_sfx_bank();

        let horror_jsx = export_after_effects_jsx(&tl, "horror_edit", &sfx);
        assert!(horror_jsx.contains("Horror Cold Desat + Grain"));
        assert!(horror_jsx.contains("ADBE Noise2"));
        assert!(horror_jsx.contains("ADBE HUE SATURATION"));
        assert!(horror_jsx.contains("sfxByKey[\"horror_sting\"]"));

        let dark_jsx = export_after_effects_jsx(&tl, "dark_psychology", &sfx);
        assert!(dark_jsx.contains("Dark Psychology Warm Shadows"));
        assert!(dark_jsx.contains("CC Vignette"));
    }

    #[test]
    fn avoids_duplicate_sfx_when_timeline_already_contains_auto_sfx_track() {
        let mut tl = make_test_timeline();
        let sfx = mock_sfx_bank();
        let (sfx_assets, sfx_track) =
            crate::pipeline::sfx::build_sfx_audio_track(&tl, "movie_edit", &sfx);
        tl.assets.extend(sfx_assets);
        tl.audio_tracks.push(sfx_track.unwrap());

        let jsx = export_after_effects_jsx(&tl, "movie_edit", &sfx);
        // Should reference assetsById from the existing A2 track and NOT emit duplicate sfxByKey layers
        assert!(jsx.contains("assetsById[\"sfx-bass-drop\"]"));
        assert!(!jsx.contains("placeAudioLayer(comp, sfxByKey["));
    }
}
