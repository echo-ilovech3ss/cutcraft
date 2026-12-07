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

    // ==================== 2026 MULTI-LAYER VFX COMPS ====================
    let first_drop_sec = find_first_beat_drop_sec(tl, duration);
    emit_title_luma_matte_reveal(&mut js, tl, comp_name, first_drop_sec, duration, has_dedicated_audio);
    emit_triptych_split_screen(&mut js, tl, preset, first_drop_sec, duration, has_dedicated_audio);

    // ==================== ADJUSTMENT LAYERS (LOOK GRADE + IMPACT SHAKE/FLASH/RGB/WHIP) ====================
    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 5. Adjustment Layers (Style Look Grade + Beat-Drop Impact Shake, Flash, RGB Split & Whip Blur)\n");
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

fn find_first_beat_drop_sec(tl: &TimelineIR, comp_duration: f64) -> f64 {
    let min_drop = (comp_duration * 0.15).max(0.55).min(comp_duration * 0.5);
    let max_drop = (comp_duration - 0.25).max(min_drop);

    // Prefer an explicit beat_drop / drop marker first
    for m in &tl.markers {
        let name_l = m.name.to_ascii_lowercase();
        let comment_l = m.comment.to_ascii_lowercase();
        let is_explicit_drop = name_l.contains("beat_drop")
            || comment_l.contains("beat_drop")
            || name_l.contains("drop")
            || comment_l.contains("drop");
        if is_explicit_drop && m.time_sec >= min_drop && m.time_sec <= max_drop {
            return m.time_sec;
        }
    }

    // Fallback to the 25% mark of the edit
    (comp_duration * 0.25).clamp(min_drop, max_drop)
}

fn derive_title_matte_text(tl: &TimelineIR, comp_name: &str) -> String {
    if let Some(cue) = tl.captions.iter().find(|c| {
        let t = c.text.trim();
        let wc = t.split_whitespace().count();
        !t.is_empty() && wc <= 4 && t.chars().count() <= 20
    }) {
        return cue.text.trim().to_ascii_uppercase();
    }

    let cleaned: String = comp_name
        .replace("_9x16", "")
        .replace("_16x9", "")
        .replace("CutCraft", "")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().take(3).collect();
    let candidate = words.join(" ").to_ascii_uppercase();
    if candidate.is_empty() {
        "RISE".to_string()
    } else {
        candidate.chars().take(18).collect()
    }
}

fn emit_title_luma_matte_reveal(
    js: &mut String,
    tl: &TimelineIR,
    comp_name: &str,
    first_drop_sec: f64,
    comp_duration: f64,
    has_dedicated_audio: bool,
) {
    let Some(v1) = tl.video_tracks.first() else {
        return;
    };
    if v1.clips.is_empty() || comp_duration < 1.2 {
        return;
    }

    let hero_clip = v1
        .clips
        .iter()
        .find(|c| c.start_sec <= first_drop_sec && c.end_sec > first_drop_sec)
        .or_else(|| v1.clips.first())
        .unwrap();

    let reveal_dur = (first_drop_sec * 0.65).clamp(0.75, 1.80).min(first_drop_sec);
    let reveal_start = (first_drop_sec - reveal_dur).max(0.0);
    let reveal_end = first_drop_sec.clamp(reveal_start + 0.35, comp_duration);
    let title_text = derive_title_matte_text(tl, comp_name);
    let mute_audio = if has_dedicated_audio { "true" } else { "false" };

    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 4B. Footage-Inside-Text Luma Track Matte Reveal (100% -> 240% Zoom Through)\n");
    js.push_str("    // --------------------------------------------------------\n");
    let _ = writeln!(
        js,
        "    addTitleLumaMatteReveal(comp, assetsById[\"{aid}\"], \"{title}\", {st:.4}, {en:.4}, {si:.4}, {so:.4}, {mute});\n",
        aid = escape_js(&hero_clip.asset_id),
        title = escape_js(&title_text),
        st = reveal_start,
        en = reveal_end,
        si = hero_clip.source_in_sec.max(0.0),
        so = hero_clip
            .source_out_sec
            .max(hero_clip.source_in_sec + (reveal_end - reveal_start)),
        mute = mute_audio
    );
}

fn emit_triptych_split_screen(
    js: &mut String,
    tl: &TimelineIR,
    preset: &str,
    first_drop_sec: f64,
    comp_duration: f64,
    has_dedicated_audio: bool,
) {
    if !matches!(preset, "movie_edit" | "reel_recreate") {
        return;
    }
    let Some(v1) = tl.video_tracks.first() else {
        return;
    };
    if v1.clips.len() < 6 {
        return;
    }

    // Pick the first 3 post-drop clips (falling back to the last 3 clips if drop is near the end)
    let start_idx = v1
        .clips
        .iter()
        .position(|c| c.start_sec >= first_drop_sec - 0.05)
        .unwrap_or(1)
        .min(v1.clips.len().saturating_sub(3));
    let trio = &v1.clips[start_idx..start_idx + 3];

    let t_start = trio[0].start_sec.max(0.0);
    let t_end = trio[2]
        .end_sec
        .min(comp_duration)
        .max(t_start + 0.60)
        .min(comp_duration);
    if t_end <= t_start + 0.25 {
        return;
    }

    // Collect consecutive beat markers inside [t_start, t_end) for staggered panel landings
    let mut beat_times: Vec<f64> = tl
        .markers
        .iter()
        .filter(|m| is_beat_or_drop_marker(&m.name, &m.comment, &m.color))
        .map(|m| m.time_sec)
        .filter(|&t| t >= t_start - 0.02 && t < t_end - 0.15)
        .collect();
    beat_times.sort_by(|a, b| a.total_cmp(b));

    let entry_0 = t_start;
    let entry_1 = beat_times
        .iter()
        .copied()
        .find(|&t| t >= entry_0 + 0.18)
        .unwrap_or_else(|| trio[1].start_sec.clamp(entry_0 + 0.18, t_end - 0.25));
    let entry_2 = beat_times
        .iter()
        .copied()
        .find(|&t| t >= entry_1 + 0.18)
        .unwrap_or_else(|| trio[2].start_sec.clamp(entry_1 + 0.18, t_end - 0.15));

    let entries = [entry_0, entry_1, entry_2];
    let panel_names = ["V_Triptych_L", "V_Triptych_C", "V_Triptych_R"];
    let mute_audio = if has_dedicated_audio { "true" } else { "false" };

    js.push_str("    // --------------------------------------------------------\n");
    js.push_str("    // 4C. 3-Panel Staggered Split-Screen Triptych (V_Triptych_L/C/R + Mask + Beat Slide-In)\n");
    js.push_str("    // --------------------------------------------------------\n");
    for idx in 0..3 {
        let clip = &trio[idx];
        let panel_in = entries[idx].clamp(0.0, (t_end - 0.10).max(0.0));
        let slide_dur = ((t_end - panel_in) * 0.28).clamp(0.10, 0.24);
        let _ = writeln!(
            js,
            "    addTriptychPanelLayer(comp, assetsById[\"{aid}\"], \"{pname}\", {pidx}, {st:.4}, {en:.4}, {si:.4}, {so:.4}, {sd:.4}, {mute});",
            aid = escape_js(&clip.asset_id),
            pname = panel_names[idx],
            pidx = idx,
            st = panel_in,
            en = t_end,
            si = clip.source_in_sec.max(0.0),
            so = clip
                .source_out_sec
                .max(clip.source_in_sec + (t_end - panel_in)),
            sd = slide_dur,
            mute = mute_audio
        );
    }
    js.push('\n');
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
    let whip_blur_peak: f64 = match preset {
        "velocity" | "movie_edit" => 44.0,
        "horror_edit" => 38.0,
        "dark_psychology" => 24.0,
        _ => 32.0,
    };
    let rgb_shift_px: f64 = match preset {
        "velocity" | "movie_edit" => 16.0,
        "horror_edit" => 20.0,
        "dark_psychology" => 10.0,
        _ => 12.0,
    };
    let hits_literal = hits
        .iter()
        .map(|t| format!("{:.4}", t))
        .collect::<Vec<_>>()
        .join(", ");

    js.push_str("    var impactAdj = comp.layers.addSolid([1, 1, 1], \"CutCraft - Impact Shake, Whip Blur & Exposure Flash\", comp.width, comp.height, 1.0, comp.duration);\n");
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

    // Directional Motion Blur Whip (ADBE Directional Blur) snapping on beat-drop hits
    let _ = writeln!(
        js,
        "    try {{\n\
         \x20     var dirBlur = impactAdj.Effects.addProperty(\"ADBE Directional Blur\");\n\
         \x20     dirBlur.property(\"ADBE Directional Blur-0001\").setValue(90);\n\
         \x20     var blurLenProp = dirBlur.property(\"ADBE Directional Blur-0002\");\n\
         \x20     var whipFrameDur = 1.0 / comp.frameRate;\n\
         \x20     blurLenProp.setValue(0.0);\n\
         \x20     for (var bi = 0; bi < impactHits.length; bi++) {{\n\
         \x20       var bt = impactHits[bi];\n\
         \x20       var bPre = Math.max(0.0, bt - whipFrameDur);\n\
         \x20       var bDecay = Math.min(comp.duration, bt + 5.0 * whipFrameDur);\n\
         \x20       blurLenProp.setValueAtTime(bPre, 0.0);\n\
         \x20       blurLenProp.setValueAtTime(bt, {whip:.1});\n\
         \x20       blurLenProp.setValueAtTime(bDecay, 0.0);\n\
         \x20     }}\n\
         \x20     applyEasyEaseAll(blurLenProp, 75);\n\
         \x20   }} catch (e) {{}}",
        whip = whip_blur_peak
    );

    // RGB Chromatic Aberration Split (ADBE Shift Channels + ADBE Offset) pulsing on beat hits
    let _ = writeln!(
        js,
        "    try {{\n\
         \x20     var impactRgbAdj = comp.layers.addSolid([1, 1, 1], \"CutCraft - Impact RGB Split (Chromatic Aberration)\", comp.width, comp.height, 1.0, comp.duration);\n\
         \x20     impactRgbAdj.adjustmentLayer = true;\n\
         \x20     impactRgbAdj.blendingMode = BlendingMode.SCREEN;\n\
         \x20     impactRgbAdj.label = 2;\n\
         \x20     var shiftCh = impactRgbAdj.Effects.addProperty(\"ADBE Shift Channels\");\n\
         \x20     shiftCh.property(\"ADBE Shift Channels-0002\").setValue(2);\n\
         \x20     shiftCh.property(\"ADBE Shift Channels-0003\").setValue(10);\n\
         \x20     shiftCh.property(\"ADBE Shift Channels-0004\").setValue(10);\n\
         \x20     var rgbOff = impactRgbAdj.Effects.addProperty(\"ADBE Offset\");\n\
         \x20     var offProp = rgbOff.property(\"ADBE Offset-0001\");\n\
         \x20     var rgbOp = impactRgbAdj.property(\"ADBE Transform Group\").property(\"ADBE Opacity\");\n\
         \x20     var rgbFrameDur = 1.0 / comp.frameRate;\n\
         \x20     var cx = comp.width * 0.5;\n\
         \x20     var cy = comp.height * 0.5;\n\
         \x20     offProp.setValue([cx, cy]);\n\
         \x20     rgbOp.setValue(0.0);\n\
         \x20     for (var ri = 0; ri < impactHits.length; ri++) {{\n\
         \x20       var rt = impactHits[ri];\n\
         \x20       var rPre = Math.max(0.0, rt - rgbFrameDur);\n\
         \x20       var rDecay = Math.min(comp.duration, rt + 6.0 * rgbFrameDur);\n\
         \x20       var dirSign = (ri % 2 === 0) ? 1.0 : -1.0;\n\
         \x20       offProp.setValueAtTime(rPre, [cx, cy]);\n\
         \x20       offProp.setValueAtTime(rt, [cx + dirSign * {rgb_px:.1}, cy]);\n\
         \x20       offProp.setValueAtTime(rDecay, [cx, cy]);\n\
         \x20       rgbOp.setValueAtTime(rPre, 0.0);\n\
         \x20       rgbOp.setValueAtTime(rt, 68.0);\n\
         \x20       rgbOp.setValueAtTime(rDecay, 0.0);\n\
         \x20     }}\n\
         \x20     applyEasyEaseAll(offProp, 75);\n\
         \x20     applyEasyEaseAll(rgbOp, 75);\n\
         \x20   }} catch (e) {{}}",
        rgb_px = rgb_shift_px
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

    // 2026 VFX: Footage-Inside-Text Luma Track Matte Reveal (AE 2023+ setTrackMatte + legacy fallback)
    function addTitleLumaMatteReveal(comp, footage, titleStr, startSec, endSec, srcInSec, srcOutSec, muteAudio) {
      try {
        var fillLayer = placeVideoLayer(comp, footage, "V_TitleMatte_Fill", startSec, endSec, srcInSec, srcOutSec, 1.0, muteAudio);
        if (!fillLayer) { return; }
        fillLayer.label = 10;

        // Scale footage fill 100% -> 240% Easy-Ease so footage zooms through into the beat drop
        var baseScale = getLayerBaseScale(fillLayer);
        var fillScaleProp = fillLayer.property("ADBE Transform Group").property("ADBE Scale");
        fillScaleProp.setValueAtTime(startSec, [baseScale, baseScale]);
        fillScaleProp.setValueAtTime(endSec, [baseScale * 2.4, baseScale * 2.4]);
        applyEasyEaseAll(fillScaleProp, 80);

        // Giant bold Title Matte text layer directly above fillLayer
        var matteLayer = comp.layers.addText(titleStr);
        matteLayer.name = "V_TitleMatte_Text";
        matteLayer.inPoint = startSec;
        matteLayer.outPoint = Math.min(comp.duration, endSec);
        matteLayer.motionBlur = true;
        matteLayer.label = 11;

        var srcText = matteLayer.property("ADBE Text Properties").property("ADBE Text Document");
        var doc = srcText.value;
        doc.fontSize = Math.max(72, Math.round(comp.width * 0.165));
        doc.fillColor = [1.0, 1.0, 1.0];
        doc.applyFill = true;
        doc.applyStroke = false;
        doc.justification = ParagraphJustification.CENTER_JUSTIFY;
        try { doc.font = "Montserrat-Black"; } catch (ef1) {
          try { doc.font = "Impact"; } catch (ef2) {
            try { doc.font = "Arial-BoldMT"; } catch (ef3) {}
          }
        }
        srcText.setValue(doc);

        try {
          var rect = matteLayer.sourceRectAtTime(startSec + 0.05, false);
          matteLayer.property("ADBE Transform Group").property("ADBE Anchor Point").setValue([
            rect.left + rect.width * 0.5,
            rect.top + rect.height * 0.5
          ]);
        } catch (er) {}
        matteLayer.property("ADBE Transform Group").property("ADBE Position").setValue([
          comp.width * 0.5,
          comp.height * 0.5
        ]);

        // Zoom title matte 100% -> 240% Easy-Ease into the beat drop
        var matteScaleProp = matteLayer.property("ADBE Transform Group").property("ADBE Scale");
        matteScaleProp.setValueAtTime(startSec, [100, 100]);
        matteScaleProp.setValueAtTime(endSec, [240, 240]);
        applyEasyEaseAll(matteScaleProp, 80);

        // Pair Luma Track Matte (AE 2023+ setTrackMatte API with CC 2018-2022 trackMatteType fallback)
        try {
          if (typeof fillLayer.setTrackMatte === "function") {
            fillLayer.setTrackMatte(matteLayer, TrackMatteType.LUMA);
          } else {
            fillLayer.trackMatteType = TrackMatteType.LUMA;
            matteLayer.enabled = false;
          }
        } catch (em) {}
      } catch (e) {}
    }

    // 2026 VFX: 3-Panel Staggered Split-Screen Triptych Layer with ADBE Mask Atom & Beat Slide-In
    function addTriptychPanelLayer(comp, footage, layerName, panelIndex, startSec, endSec, srcInSec, srcOutSec, slideDur, muteAudio) {
      try {
        var lyr = placeVideoLayer(comp, footage, layerName, startSec, endSec, srcInSec, srcOutSec, 1.0, muteAudio);
        if (!lyr) { return; }
        lyr.label = 13;

        var baseScale = getLayerBaseScale(lyr);
        var scaleFactor = Math.max(0.01, baseScale / 100.0);
        var lw = (lyr.source && lyr.source.width > 0) ? lyr.source.width : comp.width;
        var lh = (lyr.source && lyr.source.height > 0) ? lyr.source.height : comp.height;

        // Compute rectangular 1/3 vertical strip mask in layer source coordinates
        var stripW = comp.width / 3.0;
        var cx0 = panelIndex * stripW;
        var cx1 = (panelIndex + 1) * stripW;
        var lx0 = lw * 0.5 + (cx0 - comp.width * 0.5) / scaleFactor;
        var lx1 = lw * 0.5 + (cx1 - comp.width * 0.5) / scaleFactor;

        try {
          var masks = lyr.property("ADBE Mask Parade");
          var mask = masks.addProperty("ADBE Mask Atom");
          mask.name = "StripMask_" + panelIndex;
          var shape = new Shape();
          shape.vertices = [[lx0, 0], [lx1, 0], [lx1, lh], [lx0, lh]];
          shape.inTangents = [[0, 0], [0, 0], [0, 0], [0, 0]];
          shape.outTangents = [[0, 0], [0, 0], [0, 0], [0, 0]];
          shape.closed = true;
          mask.property("ADBE Mask Shape").setValue(shape);
          mask.maskMode = MaskMode.ADD;
        } catch (em) {}

        // Staggered vertical slide-in Y keyframes on consecutive beats (L: up, C: down, R: up)
        var startY = (panelIndex === 1) ? (-comp.height * 0.5) : (comp.height * 1.5);
        var restX = comp.width * 0.5;
        var restY = comp.height * 0.5;
        var landT = Math.min(endSec, startSec + Math.max(0.08, slideDur));
        var posProp = lyr.property("ADBE Transform Group").property("ADBE Position");
        posProp.setValueAtTime(startSec, [restX, startY]);
        posProp.setValueAtTime(landT, [restX, restY]);
        applyEasyEaseAll(posProp, 82);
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
            ..Default::default()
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

    #[test]
    fn exports_2026_multi_layer_vfx_track_matte_triptych_rgb_split_and_whip_blur() {
        let mut tl = make_test_timeline();
        tl.duration_sec = 10.0;
        tl.markers = vec![
            TimelineMarker {
                name: "beat_drop".to_string(),
                comment: "Main beat drop".to_string(),
                time_sec: 2.5,
                color: "magenta".to_string(),
            },
            TimelineMarker {
                name: "Beat 2".to_string(),
                comment: "Onset @ 3.5s".to_string(),
                time_sec: 3.5,
                color: "green".to_string(),
            },
            TimelineMarker {
                name: "Beat 3".to_string(),
                comment: "Onset @ 4.5s".to_string(),
                time_sec: 4.5,
                color: "green".to_string(),
            },
        ];

        // 7 clips on V1 so >= 6 triggers 3-Panel Staggered Split-Screen Triptych
        let clip_spans = [
            (0.0, 1.2),
            (1.2, 2.5),
            (2.5, 3.5),
            (3.5, 4.5),
            (4.5, 5.8),
            (5.8, 7.6),
            (7.6, 10.0),
        ];
        tl.video_tracks[0].clips = clip_spans
            .iter()
            .enumerate()
            .map(|(i, &(st, en))| ClipItem {
                id: format!("v1-{}", i + 1),
                name: format!("Hero_Shot_{:02}", i + 1),
                asset_id: "asset-1".to_string(),
                start_sec: st,
                end_sec: en,
                source_in_sec: (i as f64) * 1.1,
                source_out_sec: (i as f64) * 1.1 + (en - st),
                speed: 1.0,
                motion: None,
                opacity: Some(100.0),
                volume_db: None,
                label: Some("Mango".to_string()),
                notes: Some("high_energy".to_string()),
                linked_clip_id: None,
            })
            .collect();

        let jsx = export_after_effects_jsx(&tl, "movie_edit", &mock_sfx_bank());

        // 1. Footage-Inside-Text Luma Track Matte Reveal (AE 2023+ setTrackMatte + fallback + 100->240 zoom)
        assert!(jsx.contains("addTitleLumaMatteReveal(comp,"));
        assert!(jsx.contains("TrackMatteType.LUMA"));
        assert!(jsx.contains("setTrackMatte"));
        assert!(jsx.contains("V_TitleMatte_Fill"));
        assert!(jsx.contains("V_TitleMatte_Text"));
        assert!(jsx.contains("[240, 240]"));
        assert!(jsx.contains("baseScale * 2.4"));

        // 2. 3-Panel Staggered Split-Screen Triptych on first 3 post-drop clips
        assert!(jsx.contains("V_Triptych_L"));
        assert!(jsx.contains("V_Triptych_C"));
        assert!(jsx.contains("V_Triptych_R"));
        assert!(jsx.contains("ADBE Mask Atom"));
        assert!(jsx.contains("MaskMode.ADD"));

        // 3. RGB Chromatic Aberration Split + Directional Motion Blur Whip on Impact Layer
        assert!(jsx.contains("ADBE Shift Channels"));
        assert!(jsx.contains("ADBE Offset"));
        assert!(jsx.contains("BlendingMode.SCREEN"));
        assert!(jsx.contains("ADBE Directional Blur"));

        // Preset gating: horror_edit must NOT emit Triptych panel calls
        let horror_jsx = export_after_effects_jsx(&tl, "horror_edit", &mock_sfx_bank());
        assert!(!horror_jsx.contains("\"V_Triptych_L\""));

        // Strict ES3 compliance
        assert!(!jsx.contains("\n    const "));
        assert!(!jsx.contains("\n    let "));
    }
}
