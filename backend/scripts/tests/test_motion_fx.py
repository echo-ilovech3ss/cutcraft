"""Unit and smoke tests for all 18 motion-tracked viral edit effects."""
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
import grade_ops
import motion_fx
import overlay_layers

SAMPLE_EVENTS = [
    {"t": 0.0, "type": "shape_layer_burst", "dur": 0.4, "count": 12, "color": "#ff2a6d", "alpha": 0.85},
    {"t": 0.0, "type": "text_behind_subject", "text": "DROP", "dur": 1.2, "color": "#ffffff", "size_frac": 0.16, "y_frac": 0.42},
    {"t": 0.0, "type": "subtitle_captions", "text": "run it back", "dur": 1.5, "color": "#ffffff", "bg_alpha": 0.55, "y_frac": 0.86},
    {"t": 0.0, "type": "shatter_particle_burst", "dur": 0.6, "count": 24, "color": "#00f0ff", "alpha": 0.9},
    {"t": 0.0, "type": "flash_zoom_blur", "dur": 0.35, "strength": 0.6, "flash_alpha": 0.75},
    {"t": 0.0, "type": "duotone_grade", "dur": 2.0, "shadow_color": "#09040a", "highlight_color": "#ff1e6e", "mix": 0.85},
    {"t": 0.0, "type": "text_3d_extruded", "text": "LEVEL UP", "dur": 1.4, "color": "#ffffff", "extrude_color": "#ff1e6e", "depth": 0.025, "behind_subject": True},
    {"t": 0.0, "type": "graffiti_sticker_overlay", "text": "RAW", "dur": 1.0, "color": "#ffe600", "x_frac": 0.22, "y_frac": 0.25, "rot_deg": -12.0},
    {"t": 0.0, "type": "directional_blur_whip", "dur": 0.25, "angle_deg": 0.0, "strength": 0.06},
    {"t": 0.0, "type": "camera_3d_flythrough", "text": "ENTER", "dur": 1.2, "tilt_deg": 18.0, "zoom_end": 2.0, "color": "#ffffff"},
    {"t": 0.0, "type": "light_streak_flare", "dur": 0.5, "color": "#00e5ff", "angle_deg": -15.0, "alpha": 0.85},
    {"t": 0.0, "type": "zoom_blur_push", "dur": 0.3, "strength": 0.7, "flash_alpha": 0.65},
    {"t": 0.0, "type": "neon_write_on_stroke", "dur": 0.9, "color": "#39ff14", "thickness": 0.012, "pattern": "wave"},
    {"t": 0.0, "type": "masked_text_glow_stroke", "text": "VIBE", "dur": 1.2, "color": "#00f0ff", "size_frac": 0.18, "y_frac": 0.45},
    {"t": 0.0, "type": "motion_tracked_doodle", "dur": 1.5, "color": "#ffea00", "style": "eye_glow", "alpha": 0.9},
    {"t": 0.0, "type": "luma_matte_flash", "dur": 0.3, "bg_color": "#ffffff", "fg_color": "#0b0b0f", "alpha": 0.9},
    {"t": 0.0, "type": "rotoscope_cutout", "dur": 1.6, "bg_color": "#1b0029", "outline_color": "#ff2a6d", "outline_px": 0.006},
    {"t": 0.0, "type": "text_3d_plane_burst", "text": "BOOM", "dur": 1.1, "color": "#ffffff", "burst_color": "#ff2a6d", "tilt_deg": -16.0},
]


def _portrait_frame(w: int = 180, h: int = 320) -> np.ndarray:
    """Deterministic portrait 9:16 synthetic frame with a bright central subject."""
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    bg_b = (40 + 40 * (yy / h)).astype(np.uint8)
    bg_g = (35 + 30 * (xx / w)).astype(np.uint8)
    bg_r = (50 + 30 * (yy / h)).astype(np.uint8)
    frame = np.stack([bg_b, bg_g, bg_r], axis=-1)
    # Central subject silhouette
    subj = (((xx - w * 0.5) / (w * 0.22)) ** 2 + ((yy - h * 0.52) / (h * 0.28)) ** 2) <= 1.0
    frame[subj] = np.array([180, 200, 220], dtype=np.uint8)
    return frame


def test_all_18_effects_in_schema_and_registry() -> None:
    schema_path = os.path.join(REPO_ROOT, "docs", "edit-dna.schema.json")
    with open(schema_path, "r", encoding="utf-8") as f:
        schema = json.load(f)
    enum_types = set(schema["$defs"]["event"]["properties"]["type"]["enum"])
    assert len(motion_fx.MOTION_FX_TYPES) == 18
    assert set(motion_fx.MOTION_FX_TYPES) == {e["type"] for e in SAMPLE_EVENTS}
    for t in motion_fx.MOTION_FX_TYPES:
        assert t in enum_types, f"{t} missing from edit-dna.schema.json"


@pytest.mark.parametrize("event", SAMPLE_EVENTS, ids=[e["type"] for e in SAMPLE_EVENTS])
def test_render_smoke_each_effect(event: dict) -> None:
    frame = _portrait_frame()
    H, W = frame.shape[:2]
    tl = beat_fx.FxTimeline({"events": [event], "sections": []}, W, H, fps=30.0)
    t_mid = float(event["dur"]) * 0.5
    out = tl.post(frame.copy(), t_mid)
    assert out.shape == frame.shape
    assert out.dtype == np.uint8
    assert not np.array_equal(out, frame), f"{event['type']} did not modify the frame at midpoint"
    # Deterministic on repeated call
    out2 = tl.post(frame.copy(), t_mid)
    assert np.array_equal(out, out2), f"{event['type']} is not deterministic"


def test_duotone_and_subtitle_helpers() -> None:
    frame = _portrait_frame()
    duo = grade_ops.apply_duotone(frame, "#09040a", "#ff1e6e", 0.9)
    assert duo.shape == frame.shape and duo.dtype == np.uint8
    assert not np.array_equal(duo, frame)

    sub = overlay_layers.render_subtitle_caption(frame, "hello world", "#ffffff", 0.6, 0.86, 1.0)
    assert sub.shape == frame.shape and sub.dtype == np.uint8
    assert not np.array_equal(sub, frame)
