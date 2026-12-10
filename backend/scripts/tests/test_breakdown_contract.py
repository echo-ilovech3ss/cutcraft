"""Unit and integration tests for the Layer-by-Layer / Shot-by-Shot breakdown contract and 18-FX mapping."""
from __future__ import annotations

import json
import os
import sys

import numpy as np
import pytest

SCRIPTS_DIR = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
REPO_ROOT = os.path.abspath(os.path.join(SCRIPTS_DIR, "..", ".."))
if SCRIPTS_DIR not in sys.path:
    sys.path.insert(0, SCRIPTS_DIR)

import beat_fx
import motion_fx
from deconstruct import breakdown, dna


def _synthetic_dna() -> dict:
    return {
        "dna_version": "1",
        "generator": {"name": "cutcraft-deconstruct", "version": "1.0.0"},
        "source": {
            "fps": 30.0,
            "width": 1080,
            "height": 1920,
            "analysis_width": 360,
            "aspect": "9:16",
            "duration_sec": 6.0,
            "frame_count": 180,
            "vfr": False,
            "has_audio": True,
        },
        "shots": [
            {"index": i, "start_frame": i * 60, "end_frame": (i + 1) * 60, "start_sec": i * 2.0, "end_sec": (i + 1) * 2.0, "duration_sec": 2.0, "transition_in": "start" if i == 0 else "cut", "dissolve_frames": None}
            for i in range(3)
        ],
        "events": [],
        "text_layers": [],
        "overlays": [],
        "branding": [],
        "grade": {"graded": True, "params": {"contrast": 0.1, "crush": 0.02, "lift": 0.01, "saturation": 1.0}},
        "letterbox": {"static": None},
        "audio": {"present": True},
        "unmatched": [],
    }


def _full_18_fx_breakdown() -> dict:
    return {
        "shots": [
            {
                "shot_index": 0,
                "start_frame": 0,
                "end_frame": 60,
                "start_ms": 0,
                "end_ms": 2000,
                "layers": [
                    {"order": 1, "category": "background_compositing", "technique": "17) Rotoscope cut-out", "target": "fx", "fx_type": "rotoscope_cutout", "frame": 0, "timestamp_ms": 0, "params": {"dur": 1.6, "bg_color": "#1b0029", "outline_color": "#ff2a6d", "outline_px": 0.006}, "notes": "Subject isolated over #1b0029"},
                    {"order": 2, "category": "background_compositing", "technique": "16) Luma matte flash", "target": "fx", "fx_type": "luma_matte_flash", "frame": 2, "timestamp_ms": 67, "params": {"dur": 0.3, "bg_color": "#ffffff", "fg_color": "#0b0b0f", "alpha": 0.9}, "notes": "Silhouette luma flash"},
                    {"order": 3, "category": "color_grade", "technique": "6) Duotone grade", "target": "fx", "fx_type": "duotone_grade", "frame": 0, "timestamp_ms": 0, "params": {"dur": 2.0, "shadow_color": "#09040a", "highlight_color": "#ff1e6e", "mix": 0.85}, "notes": "Shadow #09040a highlight #ff1e6e"},
                    {"order": 4, "category": "camera_motion", "technique": "10) 3D camera fly-through", "target": "fx", "fx_type": "camera_3d_flythrough", "frame": 0, "timestamp_ms": 0, "params": {"text": "ENTER", "dur": 1.2, "tilt_deg": 18.0, "zoom_end": 2.0, "color": "#ffffff"}, "notes": "3D homography fly-in"},
                    {"order": 5, "category": "typography_strokes", "technique": "2) Text behind subject", "target": "fx", "fx_type": "text_behind_subject", "frame": 4, "timestamp_ms": 133, "params": {"text": "DROP", "dur": 1.2, "color": "#ffffff", "size_frac": 0.16, "y_frac": 0.42}, "notes": "White display text masked behind torso"},
                    {"order": 6, "category": "typography_strokes", "technique": "3) Subtitle captions", "target": "fx", "fx_type": "subtitle_captions", "frame": 10, "timestamp_ms": 333, "params": {"text": "run it back", "dur": 1.5, "color": "#ffffff", "bg_alpha": 0.55, "y_frac": 0.86}, "notes": "Bottom pill lyric caption"},
                    {"order": 7, "category": "overlays_bursts_tracking", "technique": "1) Shape layer burst", "target": "fx", "fx_type": "shape_layer_burst", "frame": 0, "timestamp_ms": 0, "params": {"dur": 0.4, "count": 12, "color": "#ff2a6d", "alpha": 0.85}, "notes": "12-ray burst on downbeat"},
                    {"order": 8, "category": "transitions_beat_sfx", "technique": "5) Flash zoom blur transition", "target": "fx", "fx_type": "flash_zoom_blur", "frame": 50, "timestamp_ms": 1667, "beat_sfx_anchor": {"frame": 50, "timestamp_ms": 1667, "trigger_sound": "whoosh_riser", "beat_role": "cut"}, "params": {"dur": 0.35, "strength": 0.6, "flash_alpha": 0.75}, "notes": "Flash zoom blur out on whoosh"},
                ],
            },
            {
                "shot_index": 1,
                "start_frame": 60,
                "end_frame": 120,
                "start_ms": 2000,
                "end_ms": 4000,
                "layers": [
                    {"order": 1, "category": "background_compositing", "technique": "Depth behind-subject mask", "target": "layers", "layer_kind": "depth_order", "frame": 60, "timestamp_ms": 2000, "notes": "Foreground mask above 3D extruded type"},
                    {"order": 2, "category": "color_grade", "technique": "Crushed shadows S-curve LUT", "target": "layers", "layer_kind": "grade", "frame": 60, "timestamp_ms": 2000, "notes": "Crush 0.03 contrast 0.14"},
                    {"order": 3, "category": "camera_motion", "technique": "12) Zoom blur push", "target": "fx", "fx_type": "zoom_blur_push", "frame": 60, "timestamp_ms": 2000, "params": {"dur": 0.3, "strength": 0.7, "flash_alpha": 0.65}, "notes": "Radial zoom push into drop"},
                    {"order": 4, "category": "typography_strokes", "technique": "7) 3D extruded text", "target": "fx", "fx_type": "text_3d_extruded", "frame": 62, "timestamp_ms": 2067, "params": {"text": "LEVEL UP", "dur": 1.4, "color": "#ffffff", "extrude_color": "#ff1e6e", "depth": 0.025, "behind_subject": True}, "notes": "Extruded #ff1e6e depth behind subject"},
                    {"order": 5, "category": "typography_strokes", "technique": "13) Neon write-on stroke", "target": "fx", "fx_type": "neon_write_on_stroke", "frame": 65, "timestamp_ms": 2167, "params": {"dur": 0.9, "color": "#39ff14", "thickness": 0.012, "pattern": "wave"}, "notes": "Animated #39ff14 neon wave"},
                    {"order": 6, "category": "overlays_bursts_tracking", "technique": "4) Shatter particle burst", "target": "fx", "fx_type": "shatter_particle_burst", "frame": 60, "timestamp_ms": 2000, "params": {"dur": 0.6, "count": 24, "color": "#00f0ff", "alpha": 0.9}, "notes": "24 cyan shards on bass hit"},
                    {"order": 7, "category": "overlays_bursts_tracking", "technique": "8) Graffiti sticker overlay", "target": "fx", "fx_type": "graffiti_sticker_overlay", "frame": 70, "timestamp_ms": 2333, "params": {"text": "RAW", "dur": 1.0, "color": "#ffe600", "x_frac": 0.22, "y_frac": 0.25, "rot_deg": -12.0}, "notes": "Yellow tag decal top-left"},
                    {"order": 8, "category": "overlays_bursts_tracking", "technique": "11) Light streak flare", "target": "fx", "fx_type": "light_streak_flare", "frame": 75, "timestamp_ms": 2500, "params": {"dur": 0.5, "color": "#00e5ff", "angle_deg": -15.0, "alpha": 0.85}, "notes": "Anamorphic cyan streak"},
                    {"order": 9, "category": "transitions_beat_sfx", "technique": "9) Directional blur whip", "target": "fx", "fx_type": "directional_blur_whip", "frame": 112, "timestamp_ms": 3733, "beat_sfx_anchor": {"frame": 112, "timestamp_ms": 3733, "trigger_sound": "snare_whip", "beat_role": "snare"}, "params": {"dur": 0.25, "angle_deg": 0.0, "strength": 0.06}, "notes": "Horizontal whip blur out"},
                ],
            },
            {
                "shot_index": 2,
                "start_frame": 120,
                "end_frame": 180,
                "start_ms": 4000,
                "end_ms": 6000,
                "layers": [
                    {"order": 1, "category": "background_compositing", "technique": "Clean foreground plate", "target": "layers", "layer_kind": "base_plate", "frame": 120, "timestamp_ms": 4000, "notes": "9:16 subject plate"},
                    {"order": 2, "category": "color_grade", "technique": "Cool teal grade LUT", "target": "layers", "layer_kind": "lut", "frame": 120, "timestamp_ms": 4000, "notes": "Consistent teal shadow LUT"},
                    {"order": 3, "category": "camera_motion", "technique": "Optical flow speed ramp curve", "target": "layers", "layer_kind": "speed_curve", "frame": 120, "timestamp_ms": 4000, "notes": "Slow 0.4x on hit then 1.8x settle"},
                    {"order": 4, "category": "typography_strokes", "technique": "14) Masked text glow stroke", "target": "fx", "fx_type": "masked_text_glow_stroke", "frame": 122, "timestamp_ms": 4067, "params": {"text": "VIBE", "dur": 1.2, "color": "#00f0ff", "size_frac": 0.18, "y_frac": 0.45}, "notes": "Hollow #00f0ff glow outline"},
                    {"order": 5, "category": "typography_strokes", "technique": "18) 3D text plane light burst", "target": "fx", "fx_type": "text_3d_plane_burst", "frame": 135, "timestamp_ms": 4500, "params": {"text": "BOOM", "dur": 1.1, "color": "#ffffff", "burst_color": "#ff2a6d", "tilt_deg": -16.0}, "notes": "Angled 3D plane + radial burst"},
                    {"order": 6, "category": "overlays_bursts_tracking", "technique": "15) Motion tracked doodle", "target": "fx", "fx_type": "motion_tracked_doodle", "frame": 125, "timestamp_ms": 4167, "params": {"dur": 1.5, "color": "#ffea00", "style": "eye_glow", "alpha": 0.9}, "notes": "Face-tracked yellow eye glow"},
                    {"order": 7, "category": "overlays_bursts_tracking", "technique": "VHS scanline phosphor warp", "target": "unmatched", "frame": 140, "timestamp_ms": 4667, "unmatched_reason": "Analog phosphor scanline distortion along upper edge", "notes": "Unmapped analog tape warp"},
                    {"order": 8, "category": "transitions_beat_sfx", "technique": "Hard cut on bass hit", "target": "layers", "layer_kind": "sfx_anchor", "frame": 179, "timestamp_ms": 5967, "beat_sfx_anchor": {"frame": 179, "timestamp_ms": 5967, "trigger_sound": "sub_bass_boom", "beat_role": "downbeat"}, "notes": "Outro cut on sub bass hit"},
                ],
            },
        ],
    }


def test_all_18_prompt_techniques_map_to_canonical_fx_and_schema() -> None:
    expected = [
        ("1) Shape layer burst", "shape_layer_burst"),
        ("2) Text behind subject", "text_behind_subject"),
        ("3) Subtitle captions", "subtitle_captions"),
        ("4) Shatter particle burst", "shatter_particle_burst"),
        ("5) Flash zoom blur transition", "flash_zoom_blur"),
        ("6) Duotone grade", "duotone_grade"),
        ("7) 3D extruded text", "text_3d_extruded"),
        ("8) Graffiti sticker overlay", "graffiti_sticker_overlay"),
        ("9) Directional blur whip", "directional_blur_whip"),
        ("10) 3D camera fly-through", "camera_3d_flythrough"),
        ("11) Light streak flare", "light_streak_flare"),
        ("12) Zoom blur push", "zoom_blur_push"),
        ("13) Neon write-on stroke", "neon_write_on_stroke"),
        ("14) Masked text glow stroke", "masked_text_glow_stroke"),
        ("15) Motion tracked doodle", "motion_tracked_doodle"),
        ("16) Luma matte flash", "luma_matte_flash"),
        ("17) Rotoscope cut-out", "rotoscope_cutout"),
        ("18) 3D text plane light burst", "text_3d_plane_burst"),
    ]
    assert set(motion_fx.MOTION_FX_TYPES) == {fx for _, fx in expected}
    for raw, fx in expected:
        assert breakdown.canonical_fx_for_technique(raw) == fx
        assert fx in breakdown.ALL_FX_TYPES


def test_rejects_vague_summaries_and_incomplete_layer_stacks() -> None:
    for vague in ["", "fast-paced edit with zoom", "cool transitions", "cinematic look", "zoom", "transition"]:
        assert breakdown.detect_vague_summary(vague) is not None

    bad = _full_18_fx_breakdown()
    bad["summary"] = "fast-paced edit with zoom"
    errs = breakdown.validate_reference_breakdown(bad, fps=30.0)
    assert any("summary rejected" in e for e in errs), errs

    bad2 = _full_18_fx_breakdown()
    bad2["shots"][0]["layers"][1]["order"] = 99
    bad2["shots"][0]["layers"][7] = {
        "order": 8, "category": "transitions_beat_sfx", "technique": "Hard cut",
        "target": "layers", "layer_kind": "sfx_anchor", "frame": 50, "timestamp_ms": 1667,
    }
    bad2["shots"][1]["layers"][3] = {
        "order": 4, "category": "typography_strokes", "technique": "3D extruded text",
        "target": "unmatched", "frame": 62, "timestamp_ms": 2067, "unmatched_reason": "saw 3d text",
    }
    del bad2["shots"][2]["layers"][1]
    errs2 = breakdown.validate_reference_breakdown(bad2, fps=30.0)
    assert any("strictly sequential" in e for e in errs2), errs2
    assert any("beat_sfx_anchor" in e for e in errs2), errs2
    assert any("not 'unmatched'" in e for e in errs2), errs2
    assert any("missing category 'color_grade'" in e for e in errs2), errs2


def test_apply_breakdown_validates_schema_and_renders_all_18_fx() -> None:
    doc = _synthetic_dna()
    rb = breakdown.parse_and_validate_breakdown(json.dumps(_full_18_fx_breakdown()), expected_shots=doc["shots"], fps=30.0)
    out_doc = breakdown.apply_breakdown_to_dna(doc, rb)
    assert dna.validate(out_doc) == []
    assert all("layer_breakdown" in s for s in out_doc["shots"])
    assert len(out_doc["unmatched"]) == 1

    # Flatten events as FxSpec expects (`{"t", "type", ...params}`) and render every single one of the 18 FX
    flat_events = [{"t": ev["t"], "type": ev["type"], **ev["params"]} for ev in out_doc["events"]]
    assert {e["type"] for e in flat_events} >= set(motion_fx.MOTION_FX_TYPES)

    H, W = 320, 180
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    base = np.stack([
        (40 + 40 * (yy / H)).astype(np.uint8),
        (35 + 30 * (xx / W)).astype(np.uint8),
        (50 + 30 * (yy / H)).astype(np.uint8),
    ], axis=-1)
    subj = (((xx - W * 0.5) / (W * 0.22)) ** 2 + ((yy - H * 0.52) / (H * 0.28)) ** 2) <= 1.0
    base[subj] = np.array([180, 200, 220], dtype=np.uint8)

    tl = beat_fx.FxTimeline({"events": flat_events, "sections": []}, W, H, fps=30.0)
    for ev in flat_events:
        t_mid = float(ev["t"]) + float(ev.get("dur", 0.4)) * 0.5
        rendered = tl.post(base.copy(), t_mid)
        assert rendered.shape == base.shape and rendered.dtype == np.uint8
        assert not np.array_equal(rendered, base), f"{ev['type']} produced unchanged frame at t={t_mid}"
