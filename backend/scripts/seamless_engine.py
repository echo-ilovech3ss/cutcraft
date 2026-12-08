#!/usr/bin/env python3
"""
CutCraft Seamless Engine
========================

A general-purpose, style-driven 9:16 edit renderer. Where `vfx_compositor.py` is a
bespoke "movie edit" look (floating frame, text matte, triptych), this engine renders
ANY TimelineIR as a seamless, beat-reactive short:

  * Streaming per-clip decode (bounded memory) at native fps, with face-aware 9:16
    auto-reframing of landscape footage (or blur-fit framing).
  * Optical-flow frame interpolation for buttery 60fps output and clean slow-motion.
  * A transition library where every move is velocity-matched: the outgoing shot
    accelerates into the cut and the incoming shot decelerates out of it, so the seam
    lands at peak speed, hidden under true (supersampled) motion blur.
  * Per-clip exposure/saturation matching so footage from different sources reads as
    one piece, then a single style grade on top.
  * Beat-reactive camera: spring zoom bumps, impact shake, chroma hits, drop flashes.
  * Kinetic pop captions.

Usage:
    python seamless_engine.py <spec.json> <output.mp4>

Spec (all fields optional except timeline):
{
  "timeline": TimelineIR,
  "fx": {
    "style": "velocity",
    "drop_sec": 4.2,
    "beats_sec": [..],
    "cuts": [{"time_sec": t, "transition": "zoom_in", "duration_sec": 0.32}],
    "clips": {"<clip id>": {"ramp": true, "drift": "push_in"}}
  },
  "width": 720, "height": 1280, "fps": 60, "quality": "preview" | "final"
}

Progress is reported on stdout as `PROGRESS <0-100>` lines.
"""

from __future__ import annotations

import json
import math
import os
import queue
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

cv2.setNumThreads(4)

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    import beat_fx  # type: ignore  # per-beat effect timeline for channel edits
except Exception:  # pragma: no cover
    beat_fx = None  # type: ignore
try:
    import exposure as _exposure  # type: ignore  # adaptive per-shot exposure for channel edits
except Exception:  # pragma: no cover
    _exposure = None  # type: ignore

# =============================================================================
# Easing
# =============================================================================


def clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else (hi if x > hi else x)


def ease_in_cubic(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return t * t * t


def ease_out_cubic(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    u = 1.0 - t
    return 1.0 - u * u * u


def ease_in_quart(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return t * t * t * t


def ease_out_quart(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    u = 1.0 - t
    return 1.0 - u * u * u * u


def ease_in_out_sine(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return 0.5 - 0.5 * math.cos(math.pi * t)


def smoothstep(e0: float, e1: float, x: float) -> float:
    if e1 <= e0:
        return 1.0 if x >= e1 else 0.0
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def ease_out_back(t: float, s: float = 1.70158) -> float:
    t = clamp(t, 0.0, 1.0)
    u = t - 1.0
    return 1.0 + (s + 1.0) * (u * u * u) + s * (u * u)


def velocity_pair(p: float, power: float = 3.0) -> Tuple[float, float]:
    """
    Split a transition progress p in [0,1] into an outgoing phase (accelerating,
    0..1 over p in [0,0.5)) and an incoming phase (decelerating, 1..0 over p in
    [0.5,1]). Both hit maximum velocity at the cut (p = 0.5).
    """
    if p < 0.5:
        a = (p / 0.5) ** power
        return a, 1.0
    b = 1.0 - (1.0 - (p - 0.5) / 0.5) ** power
    return 1.0, 1.0 - b


# =============================================================================
# Style profiles (look + motion language)
# =============================================================================


@dataclass
class Look:
    name: str
    contrast: float = 1.1
    saturation: float = 1.0
    exposure: float = 0.0
    shadows_bgr: Tuple[float, float, float] = (0.0, 0.0, 0.0)
    highlights_bgr: Tuple[float, float, float] = (0.0, 0.0, 0.0)
    matte_lift: float = 0.0
    target_luma: float = 0.42
    normalize: float = 0.6
    vignette: float = 0.35
    grain: float = 5.0
    glow: float = 0.0
    glow_thresh: int = 200
    bump: float = 0.035
    bump_all_beats: bool = False
    shake: float = 0.6
    handheld: float = 0.0
    chroma: int = 3
    letterbox: float = 0.0
    framing: str = "fill"  # fill | cinema_bars | dark_box | blur_fit
    caption: str = "bold"  # bold | impact | serif | clean | white_red
    caption_pos: str = "bottom"  # bottom | top_bar | dark_box
    accent_rgb: Tuple[int, int, int] = (255, 214, 10)
    shutter: float = 1.0
    flow: bool = True
    drift: float = 0.06
    flash_on_drop: bool = True
    strobe: bool = False
    impact_frames: bool = False
    caption_anim: str = "word_pop"  # word_pop | center_pop | static
    cut_snap: float = 0.08
    cut_tilt: float = 1.6
    roll_sway: float = 0.7
    ghost_trail: bool = False
    max_gain: float = 1.65


LOOKS: Dict[str, Look] = {
    "velocity": Look(
        "velocity", contrast=1.22, saturation=0.96, exposure=-0.01,
        shadows_bgr=(0.035, 0.012, -0.02), highlights_bgr=(-0.02, 0.0, 0.03),
        target_luma=0.39, vignette=0.38, grain=4.5, glow=0.22, bump=0.058,
        shake=1.08, chroma=5, caption="bold", caption_pos="center",
        accent_rgb=(255, 59, 48), shutter=1.5, drift=0.085,
        caption_anim="center_pop", cut_snap=0.13, cut_tilt=2.6, roll_sway=1.1, ghost_trail=True,
    ),
    "smooth": Look(
        "smooth", contrast=1.08, saturation=1.12, exposure=0.02,
        shadows_bgr=(0.02, 0.0, -0.01), highlights_bgr=(-0.03, 0.0, 0.03),
        target_luma=0.47, vignette=0.20, grain=2.5, glow=0.16, bump=0.028,
        shake=0.32, chroma=1, caption="clean", caption_pos="bottom",
        accent_rgb=(255, 204, 102), shutter=1.7, drift=0.09, flash_on_drop=False,
        caption_anim="word_pop", cut_snap=0.08, cut_tilt=1.3, roll_sway=0.85, ghost_trail=True,
    ),
    "cinematic": Look(
        "cinematic", contrast=1.20, saturation=0.94, exposure=-0.01,
        shadows_bgr=(0.05, 0.02, -0.025), highlights_bgr=(-0.035, 0.0, 0.04),
        matte_lift=0.018, target_luma=0.41, vignette=0.34, grain=5.5, glow=0.20,
        bump=0.034, shake=0.68, chroma=3, framing="fill",
        caption="bold", caption_pos="bottom", accent_rgb=(255, 196, 120), shutter=1.4, drift=0.075,
        caption_anim="word_pop", cut_snap=0.09, cut_tilt=1.4, roll_sway=0.55, ghost_trail=True,
    ),
    "dark_psych": Look(
        "dark_psych", contrast=1.26, saturation=0.76, exposure=-0.03,
        shadows_bgr=(0.025, 0.015, 0.0), highlights_bgr=(0.0, 0.0, 0.01),
        matte_lift=0.015, target_luma=0.36, vignette=0.48, grain=7.0, glow=0.14,
        bump=0.035, shake=0.55, chroma=3, framing="fill",
        caption="white_red", caption_pos="bottom", accent_rgb=(230, 42, 42), shutter=1.25, drift=0.07,
        caption_anim="word_pop", cut_snap=0.07, cut_tilt=1.1, roll_sway=0.35, ghost_trail=False,
    ),
    "hype": Look(
        "hype", contrast=1.26, saturation=1.18, exposure=0.0,
        shadows_bgr=(0.02, 0.0, -0.01), highlights_bgr=(0.0, 0.0, 0.02),
        target_luma=0.45, vignette=0.30, grain=3.5, glow=0.16, bump=0.068,
        bump_all_beats=True, shake=1.32, chroma=7, caption="impact", caption_pos="center",
        accent_rgb=(255, 230, 0), shutter=1.4, drift=0.075, strobe=True,
        caption_anim="center_pop", cut_snap=0.14, cut_tilt=2.8, roll_sway=1.2, ghost_trail=True,
    ),
    "aesthetic": Look(
        "aesthetic", contrast=0.98, saturation=0.92, exposure=0.04,
        shadows_bgr=(0.02, 0.01, 0.02), highlights_bgr=(-0.01, 0.01, 0.03),
        matte_lift=0.055, target_luma=0.52, vignette=0.18, grain=6.5, glow=0.34,
        glow_thresh=170, bump=0.02, shake=0.0, handheld=0.3, chroma=0,
        framing="fill", caption="serif", caption_pos="bottom",
        accent_rgb=(255, 182, 193), shutter=1.8, drift=0.065, flash_on_drop=False,
        caption_anim="word_pop", cut_snap=0.05, cut_tilt=0.8, roll_sway=0.55, ghost_trail=False,
    ),
    "anime": Look(
        "anime", contrast=1.22, saturation=1.26, exposure=0.02,
        target_luma=0.48, vignette=0.22, grain=2.0, glow=0.26, glow_thresh=185,
        bump=0.058, bump_all_beats=True, shake=1.22, chroma=6, caption="bold", caption_pos="center",
        accent_rgb=(120, 220, 255), shutter=1.35, drift=0.075, strobe=True, impact_frames=True,
        caption_anim="center_pop", cut_snap=0.14, cut_tilt=2.8, roll_sway=1.1, ghost_trail=True,
    ),
    "horror": Look(
        "horror", contrast=1.32, saturation=0.56, exposure=-0.06,
        shadows_bgr=(0.04, 0.03, -0.02), highlights_bgr=(0.02, 0.02, -0.02),
        target_luma=0.30, vignette=0.56, grain=9.0, glow=0.10, bump=0.04,
        shake=1.08, handheld=0.4, chroma=4, framing="fill",
        caption="serif", caption_pos="bottom", accent_rgb=(220, 30, 30), shutter=1.15,
        drift=0.08, strobe=True,
        caption_anim="word_pop", cut_snap=0.08, cut_tilt=1.8, roll_sway=0.65, ghost_trail=False,
    ),
    "meme": Look(
        "meme", contrast=1.18, saturation=1.3, exposure=0.02,
        target_luma=0.5, vignette=0.14, grain=0.0, glow=0.0, bump=0.085,
        bump_all_beats=True, shake=1.45, chroma=4, caption="impact", caption_pos="center",
        accent_rgb=(255, 255, 0), shutter=1.1, drift=0.065, flow=False,
        caption_anim="center_pop", cut_snap=0.16, cut_tilt=3.2, roll_sway=1.3, ghost_trail=True,
    ),
    "story": Look(
        "story", contrast=1.12, saturation=1.04, exposure=0.0,
        shadows_bgr=(0.02, 0.0, -0.01), highlights_bgr=(-0.01, 0.0, 0.02),
        target_luma=0.45, vignette=0.24, grain=3.5, glow=0.14, bump=0.034,
        shake=0.55, handheld=0.18, chroma=2, caption="clean", caption_pos="center",
        accent_rgb=(176, 120, 255), shutter=1.35, drift=0.08, flash_on_drop=False,
        caption_anim="center_pop", cut_snap=0.10, cut_tilt=1.8, roll_sway=0.8, ghost_trail=True,
    ),
}

# Legacy niche presets map onto the closest look so every skill can use this engine.
LOOK_ALIASES = {
    "movie_edit": "cinematic",
    "horror_edit": "horror",
    "dark_psychology": "dark_psych",
    "sigma": "dark_psych",
    "ai_pov": "story",
    "reel": "smooth",
    "travel": "smooth",
    "sports": "hype",
    "amv": "anime",
    "phonk": "velocity",
    "brainrot": "meme",
    "lyric": "aesthetic",
}

# Default transition palettes per style when the spec doesn't provide cuts.
DEFAULT_PALETTES: Dict[str, Dict[str, List[str]]] = {
    "velocity": {"pre": ["cut", "zoom_in", "dissolve"], "drop": ["flash"], "post": ["punch", "zoom_blur", "flash", "zoom_in", "whip_left", "bloom_flash"]},
    "smooth": {"pre": ["cut", "zoom_in", "dissolve"], "drop": ["bloom_flash"], "post": ["whip_right", "zoom_blur", "bloom_flash", "zoom_out", "punch"]},
    "cinematic": {"pre": ["cut", "dissolve", "bloom_flash"], "drop": ["flash"], "post": ["flash", "zoom_blur", "punch", "bloom_flash", "zoom_in", "whip_right"]},
    "dark_psych": {"pre": ["cut", "dip", "dissolve"], "drop": ["flash"], "post": ["zoom_blur", "flash", "punch", "bloom_flash", "zoom_in"]},
    "hype": {"pre": ["cut", "whip_left", "zoom_blur"], "drop": ["flash"], "post": ["punch", "flash", "zoom_blur", "whip_left", "bloom_flash", "zoom_in"]},
    "aesthetic": {"pre": ["bloom_flash", "dissolve", "blur"], "drop": ["bloom_flash"], "post": ["bloom_flash", "dissolve", "zoom_out", "luma_glow"]},
    "anime": {"pre": ["whip_left", "zoom_blur"], "drop": ["flash"], "post": ["punch", "flash", "zoom_blur", "glitch", "whip_left"]},
    "horror": {"pre": ["dip", "dissolve"], "drop": ["glitch"], "post": ["glitch", "zoom_blur", "flash", "whip_mirror_v"]},
    "meme": {"pre": ["punch", "rebound_swing"], "drop": ["punch"], "post": ["punch", "split_slide", "zoom_blur", "whip_mirror_h"]},
    "story": {"pre": ["cut", "dissolve", "zoom_in"], "drop": ["bloom_flash"], "post": ["flash", "zoom_blur", "punch", "bloom_flash", "whip_right"]},
}

DEFAULT_DURATIONS = {
    "cut": 0.0, "punch": 0.0, "zoom_in": 0.32, "zoom_out": 0.34, "zoom_blur": 0.28,
    "pip_zoom": 0.34, "rebound_swing": 0.32, "wave_ripple": 0.36, "bloom_flash": 0.30, "split_slide": 0.26,
    "whip_left": 0.24, "whip_right": 0.24, "whip_up": 0.24, "whip_down": 0.24,
    "whip_mirror_v": 0.28, "whip_mirror_h": 0.28, "spin_cw": 0.38, "spin_ccw": 0.38,
    "flash": 0.28, "dissolve": 0.45, "luma_glow": 0.52, "dip": 0.45, "glitch": 0.22, "blur": 0.42,
}


def resolve_look(name: str) -> Look:
    key = (name or "velocity").strip().lower().replace("-", "_")
    key = LOOK_ALIASES.get(key, key)
    return LOOKS.get(key, LOOKS["velocity"])


def build_grade_lut(look: Look, gain: float = 1.0) -> np.ndarray:
    """(256,1,3) uint8 BGR LUT: per-clip exposure gain -> exposure -> S-curve -> split tone -> matte lift."""
    x = np.linspace(0.0, 1.0, 256, dtype=np.float32)
    y = np.clip(x * gain, 0.0, 1.0)
    if look.exposure:
        y = np.clip(y * (2.0 ** (look.exposure * 2.0)), 0.0, 1.0)
    if abs(look.contrast - 1.0) > 1e-3:
        k = look.contrast
        s = 1.0 / (1.0 + np.exp(-(k * 5.5) * (y - 0.46)))
        s = (s - s[0]) / max(float(s[-1] - s[0]), 1e-5)
        mix = clamp((k - 1.0) * 2.4, -0.6, 0.85)
        if mix >= 0:
            y = (1.0 - mix) * y + mix * s
        else:
            y = y + (-mix) * (0.5 - y) * 0.35  # soften contrast
    # gentle highlight roll-off for filmic feel
    y = y - 0.12 * np.power(np.maximum(y - 0.78, 0.0), 2.0) / 0.0484 * 0.1
    w_sh = np.power(1.0 - y, 2.4)
    w_hi = np.power(y, 2.4)
    chans = []
    for c in range(3):
        ch = y + look.shadows_bgr[c] * w_sh + look.highlights_bgr[c] * w_hi
        if look.matte_lift > 0:
            ch = look.matte_lift + ch * (1.0 - look.matte_lift)
        chans.append(np.clip(ch * 255.0 + 0.5, 0, 255).astype(np.uint8))
    return np.stack(chans, axis=1).reshape(256, 1, 3)


# =============================================================================
# Static finishing layers
# =============================================================================


def build_vignette(w: int, h: int, strength: float) -> Optional[np.ndarray]:
    if strength <= 0.01:
        return None
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    nx = (xx - w * 0.5) / (w * 0.5)
    ny = (yy - h * 0.5) / (h * 0.5)
    d = np.sqrt(nx * nx * 1.0 + ny * ny * 0.72)
    m = 1.0 - strength * np.clip((d - 0.55) / 0.85, 0.0, 1.0) ** 1.6
    m3 = np.repeat((m * 255.0).astype(np.uint8)[:, :, None], 3, axis=2)
    return m3


def build_grain(w: int, h: int, strength: float, count: int = 6) -> List[Tuple[np.ndarray, np.ndarray]]:
    if strength <= 0.1:
        return []
    rng = np.random.default_rng(7)
    out = []
    for _ in range(count):
        n = rng.normal(0.0, strength, (h // 2, w // 2)).astype(np.float32)
        n = cv2.resize(n, (w, h), interpolation=cv2.INTER_LINEAR)
        n3 = np.repeat(n[:, :, None], 3, axis=2)
        pos = np.clip(n3, 0, 255).astype(np.uint8)
        neg = np.clip(-n3, 0, 255).astype(np.uint8)
        out.append((pos, neg))
    return out


def apply_glow(frame: np.ndarray, strength: float, thresh: int) -> np.ndarray:
    if strength <= 0.01:
        return frame
    h, w = frame.shape[:2]
    small = cv2.resize(frame, (max(8, w // 6), max(8, h // 6)), interpolation=cv2.INTER_AREA)
    hi = cv2.subtract(small, (thresh, thresh, thresh, 0))
    hi = cv2.GaussianBlur(hi, (0, 0), sigmaX=max(2.0, w / 150.0))
    hi = cv2.resize(hi, (w, h), interpolation=cv2.INTER_LINEAR)
    return cv2.addWeighted(frame, 1.0, hi, strength * 2.2, 0)


def apply_chroma(frame: np.ndarray, px: int) -> np.ndarray:
    if px <= 0:
        return frame
    out = frame.copy()
    out[:, px:, 2] = frame[:, :-px, 2]
    out[:, :-px, 0] = frame[:, px:, 0]
    return out


def radial_zoom_blur(frame: np.ndarray, strength: float, samples: int = 5) -> np.ndarray:
    """Fast multi-ring radial zoom motion blur centered on the frame."""
    if strength <= 0.02:
        return frame
    h, w = frame.shape[:2]
    s_max = clamp(strength, 0.0, 1.0) * 0.22
    acc = frame.astype(np.float32)
    cx, cy = w * 0.5, h * 0.5
    for k in range(1, samples):
        sc = 1.0 + s_max * (k / (samples - 1))
        M = np.array([[sc, 0.0, cx * (1.0 - sc)], [0.0, sc, cy * (1.0 - sc)]], dtype=np.float32)
        warped = cv2.warpAffine(frame, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT101)
        acc += warped.astype(np.float32)
    return np.clip(acc / float(samples), 0, 255).astype(np.uint8)


def screen_white(frame: np.ndarray, amount: float) -> np.ndarray:
    """Over-exposure flash: highlights blow out first, then the whole frame burns to white."""
    if amount <= 0.003:
        return frame
    a = clamp(amount, 0.0, 1.0)
    return cv2.convertScaleAbs(frame, alpha=1.0 + 3.2 * a, beta=40.0 * a + 215.0 * a ** 3)


def fade_black(frame: np.ndarray, amount: float) -> np.ndarray:
    if amount <= 0.003:
        return frame
    return cv2.convertScaleAbs(frame, alpha=clamp(1.0 - amount, 0.0, 1.0))


# =============================================================================
# Typography
# =============================================================================

_REPO_FONTS = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "assets", "fonts"))
FONT_DIRS = [
    _REPO_FONTS,
    os.path.join(os.environ.get("WINDIR", "C:\\Windows"), "Fonts"),
    "/usr/share/fonts/truetype/dejavu",
    "/System/Library/Fonts",
    "/Library/Fonts",
]

FONT_CHOICES = {
    "impact": ["Montserrat-BlackItalic.ttf", "impact.ttf", "Impact.ttf", "seguibl.ttf", "DejaVuSans-Bold.ttf"],
    "bold": ["Montserrat-ExtraBoldItalic.ttf", "Montserrat-ExtraBold.ttf", "seguibl.ttf", "arialbd.ttf", "DejaVuSans-Bold.ttf"],
    "viral_ae": ["Montserrat-ExtraBold.ttf", "Montserrat-Bold.ttf", "Montserrat-ExtraBoldItalic.ttf", "arialbd.ttf"],
    "viral_serif": ["georgiab.ttf", "Georgia Bold.ttf", "Montserrat-ExtraBoldItalic.ttf"],
    "serif": ["georgiab.ttf", "Georgia Bold.ttf", "DejaVuSerif-Bold.ttf"],
    "white_red": ["Montserrat-ExtraBoldItalic.ttf", "georgiab.ttf", "Georgia Bold.ttf", "DejaVuSerif-Bold.ttf"],
    "clean": ["Montserrat-ExtraBold.ttf", "Montserrat-Bold.ttf", "segoeuib.ttf", "arialbd.ttf", "DejaVuSans-Bold.ttf"],
}

_NEON_RED_WORDS = {
    "AFRAID", "FEAR", "DEAD", "DIE", "KILL", "GUNS", "GUN", "FUCK", "FUCKING", "FCKING",
    "BLOOD", "MANHUNTER", "HELL", "HURT", "DANGER", "DEVIL", "PAIN", "STOP", "NO", "NEVER",
    "WORST", "BURN", "WAR", "SHOT", "MONSTER", "SHIT", "DAMN", "LIAR", "LIE", "END",
}
_NEON_GREEN_WORDS = {
    "RING", "FLY", "GREEN", "POWER", "CHOSEN", "READY", "TRUST", "ARROGANCE", "IMPRESSED",
    "YES", "HERO", "ALIVE", "MATTERED", "MATTER", "MINE", "STRONG", "REAL", "WIN", "SAVED",
    "SAVE", "PROTECT", "PLANET", "TRAINING", "SIR",
}
_NEON_CYAN_WORDS = {
    "WHO", "WHAT", "WHY", "QUESTION", "QUESTIONS", "UNKNOWN", "CLICK", "SECRET", "MIND",
    "TRUTH", "ONE", "FIVE", "ALONE", "NOTHING", "ANYMORE", "FIRST", "NAME", "DELAWARE",
    "OATH", "ANSWERS", "ANSWER",
}
_NEON_GOLD_WORDS = {
    "LOVE", "HOPE", "PARENT", "PARENTS", "KID", "KIDS", "FATHER", "SON", "FOREVER", "HEART",
    "SORRY", "GOD", "GOODBYE", "RISK", "WISDOM", "JUNIOR", "GROUND", "LIGHT",
}


def _viral_word_glow_rgb(raw_word: str, fallback: Tuple[int, int, int]) -> Optional[Tuple[int, int, int]]:
    tok = "".join(ch for ch in raw_word.upper() if ch.isalpha())
    if not tok:
        return None
    if tok in _NEON_RED_WORDS:
        return (255, 52, 74)
    if tok in _NEON_GREEN_WORDS:
        return (46, 255, 138)
    if tok in _NEON_CYAN_WORDS:
        return (62, 226, 255)
    if tok in _NEON_GOLD_WORDS:
        return (255, 206, 72)
    return None


def _style_accent_rgb(look: Look) -> Tuple[int, int, int]:
    """Single coherent protagonist/style neon palette per edit (never random per-word rainbow)."""
    name = (look.name or "").lower()
    if name in ("cinematic", "story", "smooth"):
        return (92, 255, 122)   # crisp emerald glow (#5CFF7A)
    if name in ("velocity", "hype", "horror"):
        return (255, 59, 48)    # crisp crimson red (#FF3B30)
    if name in ("dark_psych", "anime"):
        return (127, 231, 255)  # cold Severance/cyber cyan (#7FE7FF)
    return look.accent_rgb


def _pick_line_keyword_idx(words: List[str]) -> int:
    """Picks at most ONE impactful keyword per caption line (never rotating rainbow colors)."""
    stop = {"THE", "AND", "THAT", "THIS", "WITH", "FROM", "YOUR", "HAVE", "BEEN", "WERE", "WHAT", "JUST", "INTO", "THEY", "THEM", "WILL", "ABOUT"}
    best_i, best_sc = -1, -1.0
    for i, wd in enumerate(words):
        tok = "".join(ch for ch in wd.upper() if ch.isalpha())
        if len(tok) < 2:
            continue
        sc = float(len(tok)) * 0.4
        if tok in _NEON_RED_WORDS or tok in _NEON_GREEN_WORDS or tok in _NEON_CYAN_WORDS or tok in _NEON_GOLD_WORDS:
            sc += 5.0
        if tok in stop:
            sc -= 4.0
        if i == len(words) - 1:
            sc += 1.2
        if sc > best_sc:
            best_sc, best_i = sc, i
    return best_i


def _render_neon_word_bgra(wd: str, font: ImageFont.ImageFont, size: int, glow_rgb: Optional[Tuple[int, int, int]]) -> np.ndarray:
    """After-Effects Deep-Glow style transparent word sprite: soft 40% dark drop + dual-pass glow (sigma=12, sigma=3) + crisp core."""
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    pad = max(20, int(size * 0.48))
    ww = int(math.ceil(tmp.textlength(wd, font=font))) + pad * 2
    wh = int(size * 1.48) + pad * 2
    sh = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))
    gl_wide = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))
    gl_tight = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))
    core = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))

    tx, ty = pad, pad
    ImageDraw.Draw(sh).text((tx, ty + 2), wd, font=font, fill=(0, 0, 0, 145))
    sh = sh.filter(ImageFilter.GaussianBlur(radius=max(3, size // 14)))

    if glow_rgb is not None:
        r, g, b = glow_rgb
        ImageDraw.Draw(gl_wide).text((tx, ty), wd, font=font, fill=(r, g, b, 170))
        gl_wide = gl_wide.filter(ImageFilter.GaussianBlur(radius=max(10, int(size * 0.24))))
        ImageDraw.Draw(gl_tight).text((tx, ty), wd, font=font, fill=(min(255, r + 35), min(255, g + 35), min(255, b + 35), 245))
        gl_tight = gl_tight.filter(ImageFilter.GaussianBlur(radius=3))
        core_fill = (min(255, int(r * 0.55 + 125)), min(255, int(g * 0.55 + 125)), min(255, int(b * 0.55 + 125)), 255)
    else:
        ImageDraw.Draw(gl_wide).text((tx, ty), wd, font=font, fill=(225, 236, 255, 95))
        gl_wide = gl_wide.filter(ImageFilter.GaussianBlur(radius=max(6, size // 8)))
        core_fill = (255, 255, 255, 255)

    stroke_w = max(1, int(size * CAPTION_STROKE)) if CAPTION_STROKE > 0 else max(1, size // 48)
    stroke_a = 235 if CAPTION_STROKE > 0 else 140
    ImageDraw.Draw(core).text((tx, ty), wd, font=font, fill=core_fill, stroke_width=stroke_w, stroke_fill=(0, 0, 0, stroke_a))

    comp = Image.alpha_composite(sh, gl_wide)
    comp = Image.alpha_composite(comp, gl_tight)
    comp = Image.alpha_composite(comp, core)
    return cv2.cvtColor(np.array(comp, dtype=np.uint8), cv2.COLOR_RGBA2BGRA)


def load_font(kind: str, size: int) -> ImageFont.ImageFont:
    for fname in FONT_CHOICES.get(kind, FONT_CHOICES["bold"]):
        for d in FONT_DIRS:
            p = os.path.join(d, fname)
            if os.path.isfile(p):
                try:
                    return ImageFont.truetype(p, size)
                except Exception:
                    continue
    return ImageFont.load_default()


def render_caption(text: str, w: int, look: Look, is_hook: bool = False, glow_pill: bool = False, spoken_mode: bool = False) -> Optional[np.ndarray]:
    text = " ".join((text or "").split())
    if not text:
        return None
    kind = look.caption
    upper = True if spoken_mode else (kind in ("impact", "bold") or (kind == "white_red" and is_hook) or glow_pill)
    disp = text.upper() if upper else text
    if spoken_mode:
        base_scale = 0.052
    else:
        base_scale = (
            0.082 if kind == "impact"
            else (0.058 if kind == "white_red" and is_hook
                  else (0.064 if glow_pill
                        else (0.052 if kind == "bold" and look.caption_pos == "top_bar" else 0.054)))
        )
    size = int(w * 0.056 * CAPTION_SCALE) if spoken_mode else int(w * base_scale)
    font = load_font("viral_ae" if spoken_mode else kind, size)
    max_w = int(w * 0.84)
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    words = disp.split()
    if spoken_mode and len(words) == 1:
        kw_rgb = _style_accent_rgb(look)
        big_font = load_font("viral_ae", int(w * 0.064 * CAPTION_SCALE))
        return _render_neon_word_bgra(words[0], big_font, int(w * 0.064 * CAPTION_SCALE), kw_rgb)
    lines: List[str] = []
    cur = ""
    for wd in words:
        cand = (cur + " " + wd).strip()
        if tmp.textlength(cand, font=font) <= max_w or not cur:
            cur = cand
        else:
            lines.append(cur)
            cur = wd
    if cur:
        lines.append(cur)
    lines = lines[:3]
    longest = max(words, key=len) if words else ""
    line_h = int(size * 1.18)
    pad = int(size * 0.55)
    H = line_h * len(lines) + pad * 2
    img = Image.new("RGBA", (w, H), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (w, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    sd = ImageDraw.Draw(shadow)
    stroke = max(3, size // 15) if spoken_mode else (max(2, size // 11) if (kind in ("impact", "bold") or glow_pill) else max(1, size // 22))
    # Keep accents bright & high-contrast over dark shadows in spoken dialogue mode
    r_a, g_a, b_a = look.accent_rgb
    hi_accent = (255, 224, 102, 255) if (spoken_mode and (0.299 * r_a + 0.587 * g_a + 0.114 * b_a) < 155) else (r_a, g_a, b_a, 255)
    accent = hi_accent
    for i, line in enumerate(lines):
        lw = d.textlength(line, font=font)
        x = (w - lw) / 2.0
        y = pad + i * line_h
        # Clean CapCut outline + soft shadow (zero background box/pill borders)
        sd.text((x, y + size * 0.06), line, font=font, fill=(0, 0, 0, 240))
        cx = x
        split_words = line.split(" ")
        for j, wd in enumerate(split_words):
            piece = wd + (" " if j < len(split_words) - 1 else "")
            highlight = (
                (not spoken_mode and wd == longest and len(longest) > 3)
                or (spoken_mode and i == len(lines) - 1 and j == len(split_words) - 1 and len(wd) >= 4)
                or (kind == "white_red" and i == len(lines) - 1 and j == len(split_words) - 1)
                or (glow_pill and not spoken_mode and len(split_words) <= 2 and j == len(split_words) - 1)
            )
            fill = accent if highlight else (255, 255, 255, 255)
            d.text((cx, y), piece, font=font, fill=fill, stroke_width=stroke, stroke_fill=(0, 0, 0, 255))
            cx += d.textlength(piece, font=font)
    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=max(4, size // 8)))
    out = Image.alpha_composite(shadow, img)
    return cv2.cvtColor(np.array(out, dtype=np.uint8), cv2.COLOR_RGBA2BGRA)


@dataclass
class WordSprite:
    bgra: np.ndarray
    cx: int
    cy: int
    trigger_frac: float


@dataclass
class WordPopCue:
    start: float
    end: float
    pill_bgra: np.ndarray
    words: List[WordSprite]
    cy: int


# Channel edits set these from fx.captions (measured: edit channels' caption line height is ~5-6.5 %
# of frame height, about 1.5x what we shipped in round 1).
CAPTION_SCALE = 1.0
CAPTION_STROKE = 0.0  # extra outline width as a fraction of font size (0 = style default)


def caption_scrim(frame: np.ndarray, cy: int, band_h: int, max_bg: float = 112.0) -> None:
    """Guarantees white-caption contrast: if the picture behind the caption band is brighter than
    `max_bg` (luma, ~4.5:1 against white), darken a feathered band just enough. In place."""
    H, W = frame.shape[:2]
    y0, y1 = max(0, cy - band_h // 2), min(H, cy + band_h // 2)
    if y1 - y0 < 4:
        return
    band = frame[y0:y1, int(W * 0.08):int(W * 0.92)]
    g = cv2.cvtColor(cv2.resize(band, (64, 16), interpolation=cv2.INTER_AREA), cv2.COLOR_BGR2GRAY)
    bright = float(np.percentile(g, 85))
    if bright <= max_bg:
        return
    k = max_bg / bright
    yy = np.arange(y1 - y0, dtype=np.float32)
    feather = np.clip(np.minimum(yy, (y1 - y0 - 1) - yy) / max(1.0, (y1 - y0) * 0.3), 0.0, 1.0)
    m = (1.0 - (1.0 - k) * feather)[:, None, None]
    frame[y0:y1] = np.clip(frame[y0:y1].astype(np.float32) * m, 0, 255).astype(np.uint8)


def build_word_pop_cue(text: str, c_st: float, c_en: float, w: int, cy: int, look: Look, is_hook: bool = False, spoken_mode: bool = False) -> Optional[WordPopCue]:
    """Pre-renders transparent word BGRA sprites for word-by-word elastic pop."""
    text = " ".join((text or "").split())
    if not text:
        return None
    kind = look.caption
    upper = True if spoken_mode else (kind in ("impact", "bold") or (kind == "white_red" and is_hook))
    disp = text.upper() if upper else text
    base_scale = 0.056 if spoken_mode else (0.050 if kind in ("bold", "clean") else (0.052 if kind == "white_red" else 0.050))
    size = int(w * base_scale * CAPTION_SCALE)
    font = load_font("viral_ae" if spoken_mode else kind, size)
    max_w = int(w * 0.82)
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    words = disp.split()
    lines: List[List[str]] = []
    cur: List[str] = []
    for wd in words:
        cand = " ".join(cur + [wd])
        if tmp.textlength(cand, font=font) <= max_w or not cur:
            cur.append(wd)
        else:
            lines.append(cur)
            cur = [wd]
    if cur:
        lines.append(cur)
    lines = lines[:3]
    flat_words = [wd for ln in lines for wd in ln]
    if not flat_words:
        return None
    longest = max(flat_words, key=len)
    line_h = int(size * 1.24)
    pad_y = int(size * 0.36)
    pad_x = int(size * 0.48)
    max_lw = max(tmp.textlength(" ".join(ln), font=font) for ln in lines)
    pill_w = min(w - 16, int(max_lw + pad_x * 2))
    pill_h = line_h * len(lines) + pad_y * 2
    # Pure transparent backing so CapCut word-pop captions float cleanly without box borders
    pill_bgra = np.zeros((pill_h + 12, w, 4), dtype=np.uint8)

    stroke = max(3, size // 15) if spoken_mode else max(2, size // 13)
    r_a, g_a, b_a = look.accent_rgb
    accent = (255, 224, 102, 255) if (spoken_mode and (0.299 * r_a + 0.587 * g_a + 0.114 * b_a) < 155) else (r_a, g_a, b_a, 255)
    sprites: List[WordSprite] = []
    n_total = len(flat_words)
    wi = 0
    style_glow = _style_accent_rgb(look)
    for li, ln in enumerate(lines):
        line_str = " ".join(ln)
        lw = tmp.textlength(line_str, font=font)
        x_cursor = (w - lw) / 2.0
        y_top = 6 + pad_y + li * line_h
        kw_idx = _pick_line_keyword_idx(ln) if spoken_mode else -1
        for j, wd in enumerate(ln):
            if spoken_mode:
                kw_rgb = style_glow if j == kw_idx else None
                bgra = _render_neon_word_bgra(wd, font, size, kw_rgb)
            else:
                ww = int(math.ceil(tmp.textlength(wd, font=font))) + stroke * 4 + 8
                wh = int(size * 1.38) + stroke * 2
                w_img = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))
                w_sh = Image.new("RGBA", (ww, wh), (0, 0, 0, 0))
                wd_draw = ImageDraw.Draw(w_img)
                ws_draw = ImageDraw.Draw(w_sh)
                highlight = (wd == longest and len(longest) > 3) or (kind == "white_red" and li == len(lines) - 1 and j == len(ln) - 1)
                fill = accent if highlight else (255, 255, 255, 255)
                ws_draw.text((stroke * 2 + 4, stroke + 3), wd, font=font, fill=(0, 0, 0, 210))
                wd_draw.text((stroke * 2 + 4, stroke), wd, font=font, fill=fill, stroke_width=stroke, stroke_fill=(0, 0, 0, 255))
                w_sh = w_sh.filter(ImageFilter.GaussianBlur(radius=2))
                comp = Image.alpha_composite(w_sh, w_img)
                bgra = cv2.cvtColor(np.array(comp, dtype=np.uint8), cv2.COLOR_RGBA2BGRA)
            word_w = tmp.textlength(wd, font=font)
            word_cx = int(round(x_cursor + word_w * 0.5))
            word_cy = int(round(y_top + size * 0.52))
            trig = (wi / max(1, n_total)) * 0.62
            sprites.append(WordSprite(bgra=bgra, cx=word_cx, cy=word_cy, trigger_frac=trig))
            x_cursor += word_w + tmp.textlength(" ", font=font)
            wi += 1
    return WordPopCue(start=c_st, end=c_en, pill_bgra=pill_bgra, words=sprites, cy=cy)


def render_top_title(text: str, w: int, look: Look) -> Optional[np.ndarray]:
    """Persistent animated two-tone top header (like Dgn28eFyqFe / dark_psych)."""
    text = " ".join((text or "").split())
    if not text:
        return None
    font = load_font("bold" if look.caption != "white_red" else "white_red", int(w * 0.048))
    size = int(w * 0.048)
    max_w = int(w * 0.86)
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    words = text.split()[:8]
    lines: List[str] = []
    cur = ""
    for wd in words:
        cand = (cur + " " + wd).strip()
        if tmp.textlength(cand, font=font) <= max_w or not cur:
            cur = cand
        else:
            lines.append(cur)
            cur = wd
    if cur:
        lines.append(cur)
    lines = lines[:2]
    line_h = int(size * 1.18)
    pad = int(size * 0.45)
    H = line_h * len(lines) + pad * 2
    img = Image.new("RGBA", (w, H), (0, 0, 0, 0))
    sh = Image.new("RGBA", (w, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    sd = ImageDraw.Draw(sh)
    accent = tuple(look.accent_rgb) + (255,)
    stroke = max(2, size // 12)
    for i, line in enumerate(lines):
        lw = d.textlength(line, font=font)
        cx = (w - lw) / 2.0
        y = pad + i * line_h
        sd.text((cx, y + size * 0.08), line, font=font, fill=(0, 0, 0, 235))
        parts = line.split(" ")
        for j, wd in enumerate(parts):
            piece = wd + (" " if j < len(parts) - 1 else "")
            fill = accent if (i == 0 and j == 0) or (i == len(lines) - 1 and j == len(parts) - 1 and len(parts) > 2) else (255, 255, 255, 255)
            d.text((cx, y), piece, font=font, fill=fill, stroke_width=stroke, stroke_fill=(0, 0, 0, 255))
            cx += d.textlength(piece, font=font)
    sh = sh.filter(ImageFilter.GaussianBlur(radius=max(3, size // 8)))
    return cv2.cvtColor(np.array(Image.alpha_composite(sh, img), dtype=np.uint8), cv2.COLOR_RGBA2BGRA)


def render_bottom_tag(text: str, w: int, look: Look) -> Optional[np.ndarray]:
    """Persistent atmospheric premise hook tag near bottom safe area (like *LITTLE DOES HE KNOW..*)."""
    text = " ".join((text or "").split())
    if not text:
        return None
    size = int(w * 0.036)
    font = load_font("serif", size)
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    disp = f"*{text.upper()}*"
    lw = tmp.textlength(disp, font=font)
    bw = min(w - 24, int(lw + size * 1.4))
    bh = int(size * 1.9)
    img = Image.new("RGBA", (w, bh), (0, 0, 0, 0))
    glow = Image.new("RGBA", (w, bh), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    d = ImageDraw.Draw(img)
    ar, ag, ab = look.accent_rgb
    tx = (w - lw) / 2.0
    ty = (bh - size) / 2.0 - 2
    gd.text((tx, ty + 2), disp, font=font, fill=(ar // 2, ag // 2, ab // 2, 170))
    glow = glow.filter(ImageFilter.GaussianBlur(radius=5))
    d.text((tx, ty), disp, font=font, fill=(min(255, ar + 40), max(35, ag), max(35, ab), 245), stroke_width=max(1, size // 16), stroke_fill=(0, 0, 0, 235))
    return cv2.cvtColor(np.array(Image.alpha_composite(glow, img), dtype=np.uint8), cv2.COLOR_RGBA2BGRA)


def composite_pip_card(
    canvas: np.ndarray,
    card_bgr: np.ndarray,
    cx: int,
    cy: int,
    scale: float,
    rot_deg: float,
    opacity: float,
    accent_rgb: Tuple[int, int, int],
    radius: int = 20,
    border_px: int = 0,
) -> None:
    """Renders a rounded-corner borderless floating overlay when explicitly provided."""
    if opacity <= 0.02 or scale <= 0.04:
        return
    ch, cw = card_bgr.shape[:2]
    tw = max(8, int(cw * scale) & ~1)
    th = max(8, int(ch * scale) & ~1)
    resized = cv2.resize(card_bgr, (tw, th), interpolation=cv2.INTER_LINEAR)
    pad = max(14, int(min(tw, th) * 0.14))
    bw, bh = tw + pad * 2, th + pad * 2

    # Build rounded card BGRA with crisp accent border
    card_bgra = np.zeros((th, tw, 4), dtype=np.uint8)
    card_bgra[:, :, :3] = resized
    mask = Image.new("L", (tw, th), 0)
    md = ImageDraw.Draw(mask)
    rad = max(4, min(radius, tw // 5, th // 5))
    md.rounded_rectangle([0, 0, tw - 1, th - 1], radius=rad, fill=255)
    card_bgra[:, :, 3] = np.array(mask, dtype=np.uint8)

    if border_px > 0:
        b_img = Image.new("RGBA", (tw, th), (0, 0, 0, 0))
        bd = ImageDraw.Draw(b_img)
        bd.rounded_rectangle([1, 1, tw - 2, th - 2], radius=rad, outline=tuple(accent_rgb) + (235,), width=max(1, int(border_px)))
        b_bgra = cv2.cvtColor(np.array(b_img, dtype=np.uint8), cv2.COLOR_RGBA2BGRA)
        ba = b_bgra[:, :, 3:4].astype(np.float32) / 255.0
        card_bgra[:, :, :3] = (card_bgra[:, :, :3].astype(np.float32) * (1.0 - ba) + b_bgra[:, :, :3].astype(np.float32) * ba).astype(np.uint8)

    # Place into padded sprite with soft shadow
    sprite = np.zeros((bh, bw, 4), dtype=np.uint8)
    sh = Image.new("RGBA", (bw, bh), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sh)
    sd.rounded_rectangle([pad, pad + 6, pad + tw, pad + th + 6], radius=rad, fill=(0, 0, 0, 200))
    sh = sh.filter(ImageFilter.GaussianBlur(radius=max(4, pad // 2)))
    sh_bgra = cv2.cvtColor(np.array(sh, dtype=np.uint8), cv2.COLOR_RGBA2BGRA)
    sprite[:] = sh_bgra
    fg_a = card_bgra[:, :, 3:4].astype(np.float32) / 255.0
    roi = sprite[pad:pad + th, pad:pad + tw]
    roi[:, :, :3] = (roi[:, :, :3].astype(np.float32) * (1.0 - fg_a) + card_bgra[:, :, :3].astype(np.float32) * fg_a).astype(np.uint8)
    roi[:, :, 3] = np.maximum(roi[:, :, 3], card_bgra[:, :, 3])

    if abs(rot_deg) > 0.1:
        M = cv2.getRotationMatrix2D((bw * 0.5, bh * 0.5), rot_deg, 1.0)
        sprite = cv2.warpAffine(sprite, M, (bw, bh), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_CONSTANT, borderValue=(0, 0, 0, 0))

    overlay_bgra(canvas, sprite, cx, cy, opacity)


def overlay_bgra(canvas: np.ndarray, layer: np.ndarray, cx: int, cy: int, opacity: float = 1.0) -> None:
    lh, lw = layer.shape[:2]
    H, W = canvas.shape[:2]
    x0 = cx - lw // 2
    y0 = cy - lh // 2
    x1, y1 = x0 + lw, y0 + lh
    sx0, sy0 = max(0, -x0), max(0, -y0)
    x0c, y0c = max(0, x0), max(0, y0)
    x1c, y1c = min(W, x1), min(H, y1)
    if x1c <= x0c or y1c <= y0c:
        return
    sub = layer[sy0:sy0 + (y1c - y0c), sx0:sx0 + (x1c - x0c)]
    alpha = (sub[:, :, 3:4].astype(np.float32) / 255.0) * opacity
    roi = canvas[y0c:y1c, x0c:x1c].astype(np.float32)
    roi = roi * (1.0 - alpha) + sub[:, :, :3].astype(np.float32) * alpha
    canvas[y0c:y1c, x0c:x1c] = roi.astype(np.uint8)


# =============================================================================
# Shot-aware dynamic reframing + streaming decode (YuNet + YOLOX virtual camera)
# =============================================================================

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    from shot_tracker import sample_reframe as _sample_reframe, track_clip_window as _track_clip_window  # type: ignore
except Exception:
    _track_clip_window = None
    _sample_reframe = None


_ACTIVE_CACHE: Dict[str, Tuple[int, int, int, int]] = {}
_ACTIVE_LOCK = threading.Lock()


def _grab_frames(path: str, times: List[float], aw: int, ah: int) -> List[np.ndarray]:
    out = []
    for t in times:
        cmd = ["ffmpeg", "-v", "error", "-ss", f"{max(0.0, t):.3f}", "-i", path, "-frames:v", "1",
               "-vf", f"scale={aw}:{ah}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"]
        try:
            raw = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=20).stdout
        except Exception:
            continue
        if len(raw) >= aw * ah * 3:
            out.append(np.frombuffer(raw[:aw * ah * 3], np.uint8).reshape(ah, aw, 3))
    return out


def asset_active_area(path: str, dur: float, sw: int, sh: int) -> Tuple[int, int, int, int]:
    """
    Detect burned-in letterbox / pillarbox bars once per asset. Returns the active picture
    rect (x, y, w, h) in source pixels. Bars are rows/cols that stay near-black in every sample.
    """
    with _ACTIVE_LOCK:
        if path in _ACTIVE_CACHE:
            return _ACTIVE_CACHE[path]
    rect = (0, 0, sw, sh)
    try:
        aw = 320
        ah = max(2, int(round(aw * sh / max(1, sw))) & ~1)
        d = dur if dur > 1 else 30.0
        times = [d * f for f in (0.12, 0.23, 0.34, 0.45, 0.56, 0.67, 0.78, 0.88)]
        frames = _grab_frames(path, times, aw, ah)
        if frames:
            g = np.stack([cv2.cvtColor(f, cv2.COLOR_BGR2GRAY) for f in frames]).astype(np.float32)
            row_hi = np.percentile(g, 97, axis=(0, 2))
            col_hi = np.percentile(g, 97, axis=(0, 1))
            rows = np.where(row_hi > 24)[0]
            cols = np.where(col_hi > 24)[0]
            if len(rows) > ah * 0.3 and len(cols) > aw * 0.3:
                y0, y1 = int(rows[0]), int(rows[-1]) + 1
                x0, x1 = int(cols[0]), int(cols[-1]) + 1
                # only trust symmetric-ish bars thicker than 2.5%
                if y0 < ah * 0.025 or (ah - y1) < ah * 0.025:
                    y0, y1 = 0, ah
                if x0 < aw * 0.025 or (aw - x1) < aw * 0.025:
                    x0, x1 = 0, aw
                sx, sy = sw / aw, sh / ah
                pad = 2
                X0 = int(min(sw - 16, (x0 + (pad if x0 else 0)) * sx)) & ~1
                Y0 = int(min(sh - 16, (y0 + (pad if y0 else 0)) * sy)) & ~1
                X1 = int(max(X0 + 16, (x1 - (pad if x1 < aw else 0)) * sx))
                Y1 = int(max(Y0 + 16, (y1 - (pad if y1 < ah else 0)) * sy))
                rect = (X0, Y0, (X1 - X0) & ~1, (Y1 - Y0) & ~1)
    except Exception:
        pass
    with _ACTIVE_LOCK:
        _ACTIVE_CACHE[path] = rect
    return rect


class ClipStream:
    """
    Streams a clip's FULL active picture at native aspect ratio through ffmpeg into a
    bounded frame buffer, runs shot-cut-aware ML subject tracking (`shot_tracker.py`),
    and lets `layer()` perform per-frame affine virtual camera reframing in a single pass.
    """

    def __init__(self, key: str, path: str, media_type: str, src_start: float, src_end: float,
                 src_fps: float, src_w: int, src_h: int, out_w: int, out_h: int, look: Look,
                 max_ahead: int = 36, asset_dur: float = 0.0, cache_dir: Optional[str] = None,
                 exposure_cfg: Optional[Dict[str, Any]] = None) -> None:
        self.key = key
        # adaptive exposure (channel edits): lifts dark shots to the measured reference range
        self.exposure = (
            _exposure.AdaptiveExposure(_exposure.ExposureCfg.from_dict(exposure_cfg))
            if (_exposure is not None and exposure_cfg) else None
        )
        self.path = path
        self.media_type = media_type
        self.src_start = max(0.0, src_start)
        self.src_end = max(self.src_start + 0.1, src_end)
        self.fps = clamp(src_fps if src_fps > 1 else 30.0, 12.0, 60.0)
        self.src_w = src_w
        self.src_h = src_h
        self.w = out_w
        self.h = out_h
        self.look = look
        self.asset_dur = asset_dur
        self.cache_dir = cache_dir
        self.active: Optional[Tuple[int, int, int, int]] = None
        self.dec_w: int = out_w
        self.dec_h: int = out_h
        self.track: Dict[str, Any] = {}
        self.max_ahead = max_ahead
        self.frames: Dict[int, np.ndarray] = {}
        self.cond = threading.Condition()
        self.next_idx = 0
        self.want_idx = 0
        self.done = False
        self.closed = False
        self.lut: Optional[np.ndarray] = None
        self.proc: Optional[subprocess.Popen] = None
        self.last_frame: Optional[np.ndarray] = None
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    # ---- decode thread -------------------------------------------------
    def _vf(self) -> str:
        W, H = self.w, self.h
        sw, sh = max(2, self.src_w), max(2, self.src_h)
        self.active = asset_active_area(self.path, self.asset_dur, sw, sh)
        ax, ay, aw, ah = self.active
        pre = f"crop={aw}:{ah}:{ax}:{ay}," if (aw, ah) != (sw, sh) else ""
        src_ar = aw / max(1, ah)
        dst_ar = W / max(1, H)

        # Compute shot-aware dynamic camera path (YuNet + YOLOX + internal TV cut reset)
        if _track_clip_window is not None and self.media_type != "image" and os.path.isfile(self.path):
            try:
                self.track = _track_clip_window(self.path, self.active, self.src_start, self.src_end, dst_ar, cache_dir=self.cache_dir)
            except Exception:
                self.track = {}

        # Decode full active picture at native aspect ratio so `layer()` pans/zooms per frame with zero static crop!
        if src_ar >= dst_ar:
            # Landscape/widescreen source: keep full width at canvas height (capped <= 2560w for speed)
            dec_h = H
            dec_w = int(round(dec_h * src_ar)) & ~1
            if dec_w > 2400:
                dec_w = 2400
                dec_h = max(2, int(round(dec_w / src_ar)) & ~1)
        else:
            dec_w = W
            dec_h = int(round(dec_w / max(0.1, src_ar))) & ~1
            if dec_h > 2400:
                dec_h = 2400
                dec_w = max(2, int(round(dec_h * src_ar)) & ~1)
        self.dec_w, self.dec_h = max(2, dec_w), max(2, dec_h)
        return f"{pre}scale={self.dec_w}:{self.dec_h}:flags=bicubic"

    def _decode_dims(self) -> Tuple[int, int]:
        return self.dec_w, self.dec_h

    def _postprocess(self, f: np.ndarray) -> np.ndarray:
        if self.exposure is not None:
            # denoise -> levels/gamma -> highlight shoulder -> local contrast, THEN the look LUT,
            # THEN a shadow-aware sharpen (never sharpen the noise the lift exposed)
            f = self.exposure.process(f)
            if self.lut is None:
                self.lut = build_grade_lut(self.look, 1.0)
            return _exposure.shadow_aware_sharpen(cv2.LUT(f, self.lut), 0.45, 1.2)
        if self.lut is None:
            self.lut = self._clip_lut(f)
        graded = cv2.LUT(f, self.lut)
        # Topaz-style micro-contrast clarity unsharp mask (sigma=1.2, amount=0.45)
        blur = cv2.GaussianBlur(graded, (0, 0), 1.2)
        return cv2.addWeighted(graded, 1.45, blur, -0.45, 0)

    def _clip_lut(self, f: np.ndarray) -> np.ndarray:
        # Per-shot face/subject median-Y exposure normalization (Opus Section 4: +/-0.75 EV cap)
        face_ys = [sh.get("face_y") for sh in (self.track.get("shots") or []) if sh.get("face_y")]
        if face_ys:
            mean = float(np.median(face_ys))
        else:
            g = cv2.cvtColor(f, cv2.COLOR_BGR2GRAY)
            mean = float(np.median(g)) / 255.0
        gain = 1.0
        if self.look.normalize > 0 and mean > 0.02:
            target_y = 0.34 if mean < 0.22 else self.look.target_luma
            gain = (target_y / mean) ** (0.55 * self.look.normalize)
            gain = clamp(gain, 0.62, self.look.max_gain)
        return build_grade_lut(self.look, gain)

    def _run(self) -> None:
        try:
            if self.media_type in ("image",):
                img = cv2.imread(self.path)
                if img is None:
                    raise RuntimeError("bad image")
                vf_frame = self._image_to_frame(img)
                with self.cond:
                    self.frames[0] = self._postprocess(vf_frame)
                    self.next_idx = 1
                    self.done = True
                    self.fps = 1e-6
                    self.cond.notify_all()
                return
            if not self.path or not os.path.isfile(self.path):
                raise RuntimeError("missing media")
            vf = self._vf()
            if self.fps > 0:
                vf += f",fps={self.fps:.4f}"
            cmd = [
                "ffmpeg", "-v", "error", "-ss", f"{self.src_start:.3f}", "-i", self.path,
                "-t", f"{self.src_end - self.src_start:.3f}", "-an", "-sn", "-vf", vf,
                "-f", "rawvideo", "-pix_fmt", "bgr24", "-",
            ]
            self.proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=10 ** 7)
            out_w_dec, out_h_dec = None, None
            fsz = None
            assert self.proc.stdout is not None
            while not self.closed:
                with self.cond:
                    while not self.closed and self.next_idx - self.want_idx > self.max_ahead:
                        self.cond.wait(0.2)
                if self.closed:
                    break
                if fsz is None:
                    out_w_dec, out_h_dec = self._decode_dims()
                    fsz = out_w_dec * out_h_dec * 3
                buf = self.proc.stdout.read(fsz)
                if not buf or len(buf) < fsz:
                    break
                f = np.frombuffer(buf, np.uint8).reshape(out_h_dec, out_w_dec, 3)
                f = self._postprocess(f)
                with self.cond:
                    self.frames[self.next_idx] = f
                    self.next_idx += 1
                    self.cond.notify_all()
        except Exception:
            pass
        finally:
            with self.cond:
                if self.next_idx == 0:
                    self.frames[0] = self._fallback()
                    self.next_idx = 1
                self.done = True
                self.cond.notify_all()
            if self.proc is not None:
                try:
                    self.proc.kill()
                except Exception:
                    pass

    def _image_to_frame(self, img: np.ndarray) -> np.ndarray:
        ih, iw = img.shape[:2]
        s = max(self.w / iw, self.h / ih)
        r = cv2.resize(img, (int(iw * s + 1), int(ih * s + 1)), interpolation=cv2.INTER_AREA)
        y0 = (r.shape[0] - self.h) // 2
        x0 = (r.shape[1] - self.w) // 2
        return r[y0:y0 + self.h, x0:x0 + self.w].copy()

    def _fallback(self) -> np.ndarray:
        f = np.zeros((self.h, self.w, 3), np.uint8)
        f[:] = (24, 18, 18)
        return f

    # ---- consumer API --------------------------------------------------
    def frame_count_hint(self) -> int:
        return max(1, int((self.src_end - self.src_start) * self.fps))

    def get(self, idx: int, timeout: float = 25.0) -> np.ndarray:
        idx = max(0, idx)
        deadline = time.time() + timeout
        with self.cond:
            if idx > self.want_idx:
                self.want_idx = idx
                self.cond.notify_all()
            while idx >= self.next_idx and not self.done and time.time() < deadline:
                self.cond.wait(0.1)
            if idx >= self.next_idx:
                idx = self.next_idx - 1
            f = self.frames.get(idx)
            if f is None:
                # already released (seek backwards) -> nearest kept frame
                keys = [k for k in self.frames.keys() if k <= idx] or list(self.frames.keys())
                f = self.frames[max(keys)] if keys else self._fallback()
            # release old frames
            for k in [k for k in self.frames.keys() if k < idx - 3]:
                del self.frames[k]
            self.last_frame = f
            return f

    def close(self) -> None:
        with self.cond:
            self.closed = True
            self.frames.clear()
            self.cond.notify_all()
        if self.proc is not None:
            try:
                self.proc.kill()
            except Exception:
                pass


# =============================================================================
# Optical-flow interpolation
# =============================================================================


class FlowInterpolator:
    def __init__(self, w: int, h: int, fine: bool) -> None:
        self.w, self.h = w, h
        self.fw = max(64, (w // 2) & ~1)
        self.fh = max(64, (h // 2) & ~1)
        preset = cv2.DISOPTICAL_FLOW_PRESET_FAST if fine else cv2.DISOPTICAL_FLOW_PRESET_ULTRAFAST
        self.dis = cv2.DISOpticalFlow_create(preset)
        self.cache: Dict[Tuple[str, int], Optional[np.ndarray]] = {}
        gx, gy = np.meshgrid(np.arange(w, dtype=np.float32), np.arange(h, dtype=np.float32))
        self.gx, self.gy = gx, gy

    def _flow(self, key: str, i0: int, a: np.ndarray, b: np.ndarray) -> Optional[np.ndarray]:
        ck = (key, i0)
        if ck in self.cache:
            return self.cache[ck]
        ga = cv2.cvtColor(cv2.resize(a, (self.fw, self.fh), interpolation=cv2.INTER_AREA), cv2.COLOR_BGR2GRAY)
        gb = cv2.cvtColor(cv2.resize(b, (self.fw, self.fh), interpolation=cv2.INTER_AREA), cv2.COLOR_BGR2GRAY)
        diff = cv2.absdiff(ga, gb).mean()
        if diff > 48:  # likely a source cut / flash: don't morph
            self.cache[ck] = None
            return None
        fl = self.dis.calc(ga, gb, None)
        mag = float(np.sqrt((fl ** 2).sum(-1)).mean())
        if mag > self.fw * 0.09:  # too fast for clean interpolation
            self.cache[ck] = None
            return None
        fl = cv2.resize(fl, (self.w, self.h), interpolation=cv2.INTER_LINEAR) * (self.w / self.fw)
        if len(self.cache) > 24:
            self.cache.pop(next(iter(self.cache)))
        self.cache[ck] = fl
        return fl

    def interp(self, key: str, i0: int, a: np.ndarray, b: np.ndarray, alpha: float) -> np.ndarray:
        if alpha < 0.12:
            return a
        if alpha > 0.88:
            return b
        fl = self._flow(key, i0, a, b)
        if fl is None:
            return a if alpha < 0.5 else b
        mxa = self.gx - alpha * fl[..., 0]
        mya = self.gy - alpha * fl[..., 1]
        mxb = self.gx + (1.0 - alpha) * fl[..., 0]
        myb = self.gy + (1.0 - alpha) * fl[..., 1]
        wa = cv2.remap(a, mxa, mya, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)
        wb = cv2.remap(b, mxb, myb, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)
        return cv2.addWeighted(wa, 1.0 - alpha, wb, alpha, 0)


# =============================================================================
# Time remapping (speed ramps)
# =============================================================================


class RampCurve:
    """Velocity profile: punch-in fast -> hero slow-mo on the hit -> whip-out fast."""

    def __init__(self, fast_in: float = 2.2, slow: float = 0.28, fast_out: float = 2.6, n: int = 512) -> None:
        u = np.linspace(0.0, 1.0, n)
        v = np.empty_like(u)
        for i, x in enumerate(u):
            if x < 0.16:
                v[i] = fast_in + (slow - fast_in) * ease_out_cubic(x / 0.16)
            elif x < 0.72:
                v[i] = slow
            else:
                v[i] = slow + (fast_out - slow) * ease_in_cubic((x - 0.72) / 0.28)
        s = np.concatenate([[0.0], np.cumsum((v[1:] + v[:-1]) * 0.5 * np.diff(u))])
        self.u = u
        self.s = s / s[-1]
        self.v = v / s[-1]

    def sample(self, x: float) -> Tuple[float, float]:
        x = clamp(x, 0.0, 1.0)
        return float(np.interp(x, self.u, self.s)), float(np.interp(x, self.u, self.v))


RAMP = RampCurve()


@dataclass
class ClipPlan:
    idx: int
    clip: Dict[str, Any]
    asset: Dict[str, Any]
    start: float
    end: float
    src_in: float
    src_out: float
    speed: float
    ramp: bool
    drift: str
    need_lo: float = 0.0
    need_hi: float = 0.0
    stream: Optional[ClipStream] = None
    knots: Optional[Tuple[np.ndarray, np.ndarray, np.ndarray]] = None
    crop_zoom: float = 1.0  # punch-in crop variant (no-repeat planner)

    @property
    def dur(self) -> float:
        return max(0.04, self.end - self.start)

    def src_time(self, t: float) -> Tuple[float, float]:
        """Map timeline time -> (source time, instantaneous speed). Extrapolates past edges (handles)."""
        span = max(0.04, self.src_out - self.src_in)
        if self.knots is not None:
            # absolute speed knots from the edit grammar (velocity ramps / twixtor holds)
            ku, ks, kv = self.knots
            u = (t - self.start) / self.dur
            if u < 0.0:
                return self.src_in + (t - self.start) * float(kv[0]), float(kv[0])
            if u > 1.0:
                return self.src_in + float(ks[-1]) * self.dur + (t - self.end) * float(kv[-1]), float(kv[-1])
            return self.src_in + float(np.interp(u, ku, ks)) * self.dur, float(np.interp(u, ku, kv))
        if self.ramp:
            u = (t - self.start) / self.dur
            if u < 0.0:
                _, v0 = RAMP.sample(0.0)
                spd = v0 * span / self.dur
                return self.src_in + (t - self.start) * spd, spd
            if u > 1.0:
                _, v1 = RAMP.sample(1.0)
                spd = v1 * span / self.dur
                return self.src_out + (t - self.end) * spd, spd
            s, v = RAMP.sample(u)
            return self.src_in + s * span, v * span / self.dur
        return self.src_in + (t - self.start) * self.speed, self.speed


# =============================================================================
# Transition + camera math
# =============================================================================


@dataclass
class Cut:
    time: float
    kind: str
    dur: float
    a: int  # outgoing clip index
    b: int  # incoming clip index

    @property
    def t0(self) -> float:
        return self.time - self.dur * 0.5

    @property
    def t1(self) -> float:
        return self.time + self.dur * 0.5


def affine(w: int, h: int, scale: float, rot_deg: float, tx: float, ty: float) -> np.ndarray:
    M = cv2.getRotationMatrix2D((w * 0.5, h * 0.5), rot_deg, scale)
    M[0, 2] += tx
    M[1, 2] += ty
    return M


def warp(frame: np.ndarray, M: np.ndarray, border: int = cv2.BORDER_REFLECT101) -> np.ndarray:
    h, w = frame.shape[:2]
    if abs(M[0, 0] - 1.0) < 1e-4 and abs(M[0, 1]) < 1e-4 and abs(M[0, 2]) < 0.25 and abs(M[1, 2]) < 0.25:
        return frame
    return cv2.warpAffine(frame, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=border)


class Noise1D:
    """Smooth band-limited noise via summed sines (deterministic)."""

    def __init__(self, seed: int) -> None:
        rng = np.random.default_rng(seed)
        self.f = rng.uniform(0.6, 1.0, 4) * np.array([1.0, 2.1, 4.3, 8.7])
        self.p = rng.uniform(0, 2 * math.pi, 4)
        self.a = np.array([1.0, 0.5, 0.25, 0.12])

    def __call__(self, t: float, hz: float) -> float:
        return float((self.a * np.sin(2 * math.pi * hz * self.f * t + self.p)).sum() / 1.87)


# =============================================================================
# Main render
# =============================================================================


def progress(pct: float) -> None:
    sys.stdout.write(f"PROGRESS {int(clamp(pct, 0, 100))}\n")
    sys.stdout.flush()


def default_cuts(plans: List[ClipPlan], look: Look, drop: float) -> List[Cut]:
    pal = DEFAULT_PALETTES.get(look.name, DEFAULT_PALETTES["velocity"])
    cuts: List[Cut] = []
    pi = qi = 0
    for i in range(1, len(plans)):
        t = plans[i].start
        if abs(t - drop) < 0.12:
            kind = pal["drop"][0]
        elif t < drop:
            kind = pal["pre"][pi % len(pal["pre"])]
            pi += 1
        else:
            kind = pal["post"][qi % len(pal["post"])]
            qi += 1
        cuts.append(Cut(t, kind, DEFAULT_DURATIONS.get(kind, 0.3), i - 1, i))
    return cuts


def render(spec_path: str, out_path: str) -> None:
    t_wall = time.perf_counter()
    with open(spec_path, "r", encoding="utf-8") as f:
        spec = json.load(f)

    tl = spec.get("timeline") or {}
    fx = spec.get("fx") or {}
    look = resolve_look(str(fx.get("style") or spec.get("style_preset") or "velocity"))
    look_overrides: Dict[str, Any] = {}
    if fx.get("framing"):
        look_overrides["framing"] = str(fx["framing"])
    if fx.get("caption_anim"):
        look_overrides["caption_anim"] = str(fx["caption_anim"])
    anim_level = str(fx.get("animation_level") or "hyper").lower()
    if anim_level == "classic":
        look_overrides["cut_snap"] = look.cut_snap * 0.25
        look_overrides["cut_tilt"] = 0.0
        look_overrides["roll_sway"] = 0.0
    elif anim_level == "dynamic":
        look_overrides["cut_snap"] = look.cut_snap * 0.65
        look_overrides["cut_tilt"] = look.cut_tilt * 0.65
        look_overrides["roll_sway"] = look.roll_sway * 0.65
    if look_overrides:
        look = Look(**{**look.__dict__, **look_overrides})
    channel = str(fx.get("mode") or "") == "channel" and beat_fx is not None
    if channel:
        # Channel edits: every hit comes from the explicit fx.events timeline (beat_fx.py);
        # disable the style-level automatic shake/bump/chroma/flash so nothing double-fires.
        look = Look(
            "channel", contrast=1.05, saturation=1.02, target_luma=0.42, normalize=0.55, vignette=0.30,
            grain=3.0, glow=0.0, bump=0.0, shake=0.0, handheld=0.0, chroma=0, caption="bold",
            caption_pos="center", accent_rgb=(255, 255, 255), shutter=1.0, flow=True, drift=0.035,
            flash_on_drop=False, strobe=False, impact_frames=False, caption_anim="word_pop",
            cut_snap=0.0, cut_tilt=0.0, roll_sway=0.0, ghost_trail=False, max_gain=2.2,
        )
    global CAPTION_SCALE, CAPTION_STROKE
    cap_cfg = fx.get("captions") if isinstance(fx.get("captions"), dict) else {}
    CAPTION_SCALE = clamp(float(cap_cfg.get("scale", 1.0)), 0.6, 2.0)
    CAPTION_STROKE = clamp(float(cap_cfg.get("stroke", 0.0)), 0.0, 0.12)
    cap_max_bg = float(cap_cfg.get("max_bg_luma", 0.0))
    bw_post_drop = bool(fx.get("bw_post_drop", False))
    bw_to_color = bool(fx.get("bw_to_color", False))
    quality = str(spec.get("quality") or ("preview" if spec.get("fast_preview") else "final"))
    W = int(spec.get("width") or (720 if quality == "preview" else tl.get("width") or 1080))
    H = int(spec.get("height") or (1280 if quality == "preview" else tl.get("height") or 1920))
    W -= W % 2
    H -= H % 2
    fps = clamp(float(spec.get("fps") or 60.0), 24.0, 60.0)
    dt = 1.0 / fps

    assets = {a["id"]: a for a in (tl.get("assets") or []) if "id" in a}
    vtracks = tl.get("video_tracks") or []
    v1 = sorted((vtracks[0].get("clips") or []) if vtracks else [], key=lambda c: float(c.get("start_sec", 0)))
    if not v1:
        raise SystemExit("timeline has no V1 clips")

    clip_fx = fx.get("clips") or {}
    drifts = ["push_in", "pan_left", "push_in", "pull_out", "pan_right", "push_in"]
    plans: List[ClipPlan] = []
    for i, c in enumerate(v1):
        cf = clip_fx.get(str(c.get("id")), {}) if isinstance(clip_fx, dict) else {}
        a = assets.get(c.get("asset_id", ""), {})
        st, en = float(c["start_sec"]), float(c["end_sec"])
        s_in = float(c.get("source_in_sec", 0.0))
        s_out = float(c.get("source_out_sec", s_in + (en - st)))
        spd = clamp(float(c.get("speed") or 1.0), 0.1, 4.0)
        if not cf.get("ramp") and abs(spd - 1.0) < 1e-3 and s_out > s_in:
            spd = clamp((s_out - s_in) / max(0.04, en - st), 0.25, 4.0)
        plans.append(ClipPlan(
            idx=i, clip=c, asset=a, start=st, end=en, src_in=s_in, src_out=max(s_in + 0.05, s_out),
            speed=spd, ramp=bool(cf.get("ramp")), drift=str(cf.get("drift") or drifts[i % len(drifts)]),
        ))
        plans[-1].crop_zoom = clamp(float(cf.get("crop_zoom") or 1.0), 1.0, 2.0)
        kn = cf.get("ramp_knots")
        if beat_fx is not None and isinstance(kn, list) and len(kn) >= 2 and cf.get("ramp"):
            plans[-1].knots = beat_fx.knots_curve(kn)

    total = float(tl.get("duration_sec") or 0.0)
    total = max(total, plans[-1].end) if total <= 0.1 else min(total, max(p.end for p in plans))
    beats = sorted(float(b) for b in (fx.get("beats_sec") or spec.get("beats_sec") or []) if 0 <= float(b) <= total)
    drop = fx.get("drop_sec", spec.get("beat_drop_sec"))
    drop = float(drop) if drop is not None else total * 0.3

    # ---- cuts / transitions ------------------------------------------------
    raw_cuts = fx.get("cuts")
    cuts: List[Cut] = []
    if raw_cuts:
        for rc in raw_cuts:
            t = float(rc.get("time_sec", 0.0))
            b_idx = min(range(len(plans)), key=lambda k: abs(plans[k].start - t))
            if b_idx == 0:
                continue
            kind = str(rc.get("transition") or "cut")
            d = float(rc.get("duration_sec", DEFAULT_DURATIONS.get(kind, 0.3)))
            cuts.append(Cut(plans[b_idx].start, kind, d, b_idx - 1, b_idx))
    else:
        cuts = default_cuts(plans, look, drop)
    # clamp transition lengths so they never eat more than 45% of either neighbour
    for c in cuts:
        lim = 0.9 * min(plans[c.a].dur, plans[c.b].dur)
        c.dur = clamp(c.dur, 0.0, lim)
    cut_by_b = {c.b: c for c in cuts}
    cut_by_a = {c.a: c for c in cuts}

    # ---- source windows each clip must decode (incl. transition handles) ----
    for p in plans:
        lo_t = p.start - (cut_by_b[p.idx].dur * 0.5 if p.idx in cut_by_b else 0.0) - 2 * dt
        hi_t = p.end + (cut_by_a[p.idx].dur * 0.5 if p.idx in cut_by_a else 0.0) + 2 * dt
        s_lo, _ = p.src_time(lo_t)
        s_hi, _ = p.src_time(hi_t)
        p.need_lo, p.need_hi = lo_t, hi_t
        a_dur = float(p.asset.get("duration_sec") or 0.0)
        lo = max(0.0, min(s_lo, s_hi) - 0.1)
        hi = max(s_lo, s_hi) + 0.15
        if a_dur > 0.2:
            hi = min(hi, a_dur)
            lo = min(lo, max(0.0, hi - 0.2))
        p.clip["_src_lo"] = lo
        p.clip["_src_hi"] = hi

    reframe_cache_dir = os.path.join(os.path.dirname(os.path.abspath(spec_path)), "reframe_cache")
    use_flow = look.flow and quality != "draft"
    flow = FlowInterpolator(W, H, fine=(quality == "final")) if use_flow else None

    exp_base = fx.get("exposure") if (channel and isinstance(fx.get("exposure"), dict)) else None

    def exposure_for(p: ClipPlan) -> Optional[Dict[str, Any]]:
        if not exp_base:
            return None
        cfg = {k: v for k, v in exp_base.items() if isinstance(v, (int, float))}
        sec = str((clip_fx.get(str(p.clip.get("id")), {}) or {}).get("section") or "")
        if sec == "hook" or p.start < 0.05:
            # the opening frames decide retention: brighter target + a stronger lift cap
            cfg["target_median"] = float(exp_base.get("hook_target_median", cfg.get("target_median", 0.2) * 1.25))
            cfg["max_gain"] = float(exp_base.get("hook_max_gain", cfg.get("max_gain", 2.6) * 1.2))
        return cfg

    def open_stream(p: ClipPlan) -> None:
        if p.stream is not None:
            return
        a = p.asset
        p.stream = ClipStream(
            key=f"c{p.idx}", path=str(a.get("path") or ""), media_type=str(a.get("media_type") or "video"),
            src_start=float(p.clip["_src_lo"]), src_end=float(p.clip["_src_hi"]),
            src_fps=float(a.get("fps") or 30.0), src_w=int(a.get("width") or W), src_h=int(a.get("height") or H),
            out_w=W, out_h=H, look=look, asset_dur=float(a.get("duration_sec") or 0.0),
            cache_dir=reframe_cache_dir, exposure_cfg=exposure_for(p),
        )

    def sample(p: ClipPlan, t: float) -> Tuple[np.ndarray, float]:
        open_stream(p)
        st = p.stream
        assert st is not None
        s, spd = p.src_time(t)
        if st.fps < 1.0:  # still image
            return st.get(0), spd
        pos = (s - st.src_start) * st.fps
        pos = max(0.0, pos)
        i0 = int(math.floor(pos))
        frac = pos - i0
        is_dlg = "dialogue" in str(p.clip.get("label") or "").lower()
        # Never run optical flow on dialogue shots (warps mouths); only on true speed-ramps when dims match
        if p.knots is not None and not is_dlg and spd > 1.6:
            # velocity segments: blend the source frames swept during this output frame (shutter blur)
            n = int(clamp(round(spd * st.fps / fps * 1.6), 2, 5))
            acc = st.get(i0).astype(np.float32)
            got = 1
            for j in range(1, n):
                fj = st.get(i0 + j)
                if fj.shape == acc.shape:
                    acc += fj
                    got += 1
            return (acc / got).astype(np.uint8), spd
        if flow is not None and not is_dlg and (p.ramp or abs(spd) < 0.90) and 0.12 < frac < 0.88:
            a = st.get(i0)
            b = st.get(i0 + 1)
            if b is a or a.shape[:2] != (H, W) or b.shape[:2] != (H, W):
                return a, spd
            return flow.interp(st.key, i0, a, b, frac), spd
        return st.get(int(round(pos))), spd

    # ---- static layers ------------------------------------------------------
    vignette = build_vignette(W, H, look.vignette)
    grain = build_grain(W, H, look.grain)
    dark_box_mask = None
    if look.framing == "dark_box":
        bw = int(W * 0.88) & ~1
        bh = int(bw * 0.80) & ~1
        x0 = (W - bw) // 2
        y0 = int(H * 0.48) - bh // 2
        m = Image.new("L", (W, H), 0)
        md = ImageDraw.Draw(m)
        md.rounded_rectangle([x0, y0, x0 + bw, y0 + bh], radius=max(12, int(W * 0.032)), fill=255)
        m = m.filter(ImageFilter.GaussianBlur(radius=1.5))
        dark_box_mask = np.repeat(np.array(m, dtype=np.uint8)[:, :, None], 3, axis=2)

    spoken_mode = any(
        any(ch.islower() for ch in str(cap.get("text") or ""))
        for cap in (tl.get("captions") or [])
    )
    word_cues: List[WordPopCue] = []
    center_cues: List[Tuple[float, float, np.ndarray, bool, float]] = []
    for idx_cap, cap in enumerate(tl.get("captions") or []):
        c_st, c_en = float(cap.get("start_sec", 0)), float(cap.get("end_sec", 0))
        if c_en - c_st < 0.08:
            continue
        txt = str(cap.get("text") or "")
        if spoken_mode:
            cy = int(H * (0.58 if H > W else 0.60))
        elif look.caption_pos == "dark_box":
            cy = int(H * 0.145) if idx_cap == 0 else int(H * 0.80)
        elif look.caption_pos == "top_bar":
            cy = int(H * 0.115)
        elif look.caption_pos == "center":
            cy = int(H * 0.67)
        else:
            cy = int(H * 0.76)
        use_word_pop = (look.caption_anim == "word_pop" or spoken_mode) and len(txt.split()) >= 2 and (c_en - c_st) >= 0.40
        if use_word_pop:
            wc = build_word_pop_cue(txt, c_st, c_en, W, cy, look, is_hook=(idx_cap == 0), spoken_mode=spoken_mode)
            if wc is not None:
                word_cues.append(wc)
                continue
        use_glow = (look.caption_anim == "center_pop") and not spoken_mode
        lay = render_caption(txt, W, look, is_hook=(idx_cap == 0), glow_pill=use_glow, spoken_mode=spoken_mode)
        if lay is not None:
            tilt = (-1.6 if idx_cap % 2 == 0 else 1.6) if use_glow else 0.0
            center_cues.append((c_st, c_en, lay, idx_cap == 0, tilt))

    top_title_lay = render_top_title(str(fx.get("top_title") or ""), W, look) if fx.get("top_title") else None
    bottom_tag_lay = render_bottom_tag(str(fx.get("bottom_tag") or ""), W, look) if fx.get("bottom_tag") else None

    # ---- overlay cards: ONLY when explicitly user-requested (no auto-bordered cards over clips!) ----
    card_w = int(W * 0.66) & ~1
    card_h = int(card_w * 0.68) & ~1
    card_look = Look(**{**look.__dict__, "framing": "fill"})
    overlay_plans: List[Dict[str, Any]] = []
    if anim_level != "classic":
        for oi, ov in enumerate(fx.get("overlays") or []):
            if not ov.get("explicit", False):
                continue
            o_st = float(ov.get("start_sec", 0.0))
            o_en = float(ov.get("end_sec", 0.0))
            if o_en - o_st < 0.25 or o_st >= total:
                continue
            aid = str(ov.get("asset_id") or "")
            a = assets.get(aid) or next(iter(assets.values()), None)
            if not a:
                continue
            s_in = max(0.0, float(ov.get("source_in_sec", 0.0)))
            s_out = max(s_in + 0.2, float(ov.get("source_out_sec", s_in + (o_en - o_st))))
            a_dur = float(a.get("duration_sec") or 0.0)
            if a_dur > 0.2:
                s_out = min(s_out, a_dur)
                s_in = min(s_in, max(0.0, s_out - 0.2))
            overlay_plans.append({
                "idx": oi,
                "start": o_st,
                "end": min(o_en, total),
                "src_in": s_in,
                "src_out": s_out,
                "tilt": float(ov.get("tilt_deg", -2.0 if oi % 2 == 0 else 2.0)),
                "dim": float(ov.get("dim", 0.32)),
                "asset": a,
                "stream": None,
            })

    def open_overlay_stream(ov: Dict[str, Any]) -> None:
        if ov["stream"] is not None:
            return
        a = ov["asset"]
        ov["stream"] = ClipStream(
            key=f"ov{ov['idx']}",
            path=str(a.get("path") or ""),
            media_type=str(a.get("media_type") or "video"),
            src_start=ov["src_in"],
            src_end=ov["src_out"] + 0.15,
            src_fps=float(a.get("fps") or 30.0),
            src_w=int(a.get("width") or card_w),
            src_h=int(a.get("height") or card_h),
            out_w=card_w,
            out_h=card_h,
            look=card_look,
            max_ahead=24,
            asset_dur=float(a.get("duration_sec") or 0.0),
        )

    def sample_overlay(ov: Dict[str, Any], t: float) -> np.ndarray:
        open_overlay_stream(ov)
        st = ov["stream"]
        assert st is not None
        if st.fps < 1.0:
            return st.get(0)
        pos = max(0.0, (t - ov["start"]) * st.fps)
        return st.get(int(round(pos)))

    # impacts: (time, strength) drive shake/chroma/bump
    impacts: List[Tuple[float, float]] = []
    if 0.2 < drop < total - 0.3:
        impacts.append((drop, 1.0))
    for c in cuts:
        if c.kind in ("punch", "flash", "glitch", "zoom_blur", "pip_zoom", "rebound_swing", "wave_ripple", "bloom_flash", "split_slide") and abs(c.time - drop) > 0.1:
            impacts.append((c.time, 0.72 if c.kind in ("punch", "flash", "glitch", "rebound_swing") else 0.54))
    bump_beats = [b for b in beats if look.bump_all_beats or b >= drop - 0.05]
    noise_x, noise_y, noise_r = Noise1D(11), Noise1D(23), Noise1D(37)
    fxtl = beat_fx.FxTimeline(fx, W, H, fps) if channel else None

    # ---- encoder -------------------------------------------------------------
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    try:
        from vfx_compositor import build_ffmpeg_audio_args  # type: ignore
        a_args, a_filter, has_audio = build_ffmpeg_audio_args(tl, assets, spec.get("sfx_cues") or [], total)
    except Exception as e:  # pragma: no cover
        sys.stderr.write(f"audio graph failed: {e}\n")
        a_args, a_filter, has_audio = [], None, False

    os.makedirs(os.path.dirname(os.path.abspath(out_path)) or ".", exist_ok=True)
    cmd = ["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgr24",
           "-s", f"{W}x{H}", "-r", f"{fps:.4f}", "-i", "pipe:0"] + a_args
    if has_audio and a_filter:
        cmd += ["-filter_complex", a_filter, "-map", "0:v", "-map", "[aout]"]
    else:
        cmd += ["-map", "0:v"]
    if quality == "final":
        cmd += ["-c:v", "libx264", "-preset", "medium", "-crf", "17", "-profile:v", "high"]
    else:
        cmd += ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"]
    cmd += ["-pix_fmt", "yuv420p", "-movflags", "+faststart"]
    if has_audio:
        cmd += ["-c:a", "aac", "-b:a", "256k", "-ar", "48000", "-ac", "2"]
    cmd.append(out_path)
    enc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    wq: "queue.Queue[Optional[bytes]]" = queue.Queue(maxsize=16)
    werr: List[BaseException] = []

    def writer() -> None:
        try:
            assert enc.stdin is not None
            while True:
                item = wq.get()
                if item is None:
                    break
                enc.stdin.write(item)
        except BaseException as e:  # noqa
            werr.append(e)

    wt = threading.Thread(target=writer, daemon=True)
    wt.start()

    # ---- per-clip camera ----------------------------------------------------
    def camera(p: ClipPlan, t: float) -> Tuple[float, float, float, float]:
        """Base Ken-Burns drift for a clip at timeline time t: (scale, rot, tx, ty)."""
        u = clamp((t - p.start) / p.dur, -0.5, 1.5)
        e = ease_in_out_sine(clamp(u, 0, 1)) + (min(0.0, u) + max(0.0, u - 1.0)) * 0.6
        d = look.drift
        s, tx, ty = 1.0, 0.0, 0.0
        if p.drift == "push_in":
            s = 1.0 + d * e
        elif p.drift == "pull_out":
            s = 1.0 + d * (1.0 - e)
        elif p.drift == "pan_left":
            s = 1.0 + d
            tx = W * d * 0.45 * (0.5 - e)
        elif p.drift == "pan_right":
            s = 1.0 + d
            tx = -W * d * 0.45 * (0.5 - e)
        sway = look.roll_sway * math.sin(t * 2.1 + p.idx * 1.3) if look.roll_sway > 0 else 0.0
        return s, sway, tx, ty

    def global_motion(t: float) -> Tuple[float, float, float, float, float, float]:
        """(scale_mul, rot, tx, ty, chroma_px, flash) from beats + impacts."""
        sm, rot, tx, ty, chroma, flash = 1.0, 0.0, 0.0, 0.0, 0.0, 0.0
        for b in bump_beats:
            x = t - b
            if -0.02 <= x < 0.45:
                env = math.exp(-max(0.0, x) * 11.0) if x >= 0 else (1 + x / 0.02) * 0.4
                sm += look.bump * env
        shake_env = 0.0
        for (it, s) in impacts:
            x = t - it
            if 0 <= x < 0.7:
                e = s * math.exp(-x * 7.5)
                shake_env = max(shake_env, e)
                chroma = max(chroma, look.chroma * e * 1.4)
                if it == drop and look.flash_on_drop:
                    flash = max(flash, 0.85 * math.exp(-x * 13.0))
        amp = look.shake * shake_env * W * 0.022 + look.handheld * W * 0.004
        if amp > 0.05:
            hz = 9.0 if shake_env > 0.05 else 0.6
            tx += amp * noise_x(t, hz)
            ty += amp * noise_y(t, hz)
            rot += (look.shake * shake_env * 1.6 + look.handheld * 0.25) * noise_r(t, hz)
            sm += 0.02 * shake_env  # cover reflect edges while shaking
        if fxtl is not None:
            c_sm, c_rot, c_tx, c_ty = fxtl.camera(t)
            sm *= c_sm
            rot += c_rot
            tx += c_tx
            ty += c_ty
        return sm, rot, tx, ty, chroma, flash

    def clip_at(t: float) -> int:
        for p in plans:
            if p.start <= t < p.end:
                return p.idx
        return len(plans) - 1 if t >= plans[-1].end else 0

    def layer(p: ClipPlan, t: float, src: np.ndarray, extra_s: float = 1.0, extra_r: float = 0.0,
              extra_tx: float = 0.0, extra_ty: float = 0.0, g: Optional[Tuple[float, ...]] = None,
              border: int = cv2.BORDER_REFLECT101) -> np.ndarray:
        """
        Unified single-pass virtual-camera reframe + Ken Burns + beat motion warp:
        maps full-width decoded `src` directly onto (W, H) centered on the tracked face/subject
        from `shot_tracker.py` (or clean full-width `fit` letterbox on empty establishing shots).
        """
        sh, sw = src.shape[:2]
        is_dlg = "dialogue" in str(p.clip.get("label") or "").lower()
        s_t, _ = p.src_time(t)
        cx_n, cy_n, z_t, mode = 0.5, 0.5, 1.0, "static"
        if _sample_reframe is not None and p.stream is not None and p.stream.track:
            cx_n, cy_n, z_t, mode, _ = _sample_reframe(p.stream.track, s_t)
        if p.crop_zoom > 1.01:
            z_t *= p.crop_zoom
            if mode == "fit":
                mode = "static"

        # Establishing / no-subject shot: show full active width on dark blurred backdrop (NEVER zoom into a wall!)
        if mode == "fit" and sw > sh * (W / max(1, H)) * 1.12:
            fit_h = max(2, int(round(W * sh / max(1, sw))) & ~1)
            fg = cv2.resize(src, (W, fit_h), interpolation=cv2.INTER_AREA)
            bg = cv2.resize(src, (max(8, W // 12), max(8, H // 12)), interpolation=cv2.INTER_AREA)
            bg = cv2.GaussianBlur(bg, (0, 0), 5)
            bg = cv2.resize(bg, (W, H), interpolation=cv2.INTER_LINEAR)
            bg = cv2.convertScaleAbs(bg, alpha=0.28)
            y0 = max(0, (H - fit_h) // 2)
            bg[y0:y0 + min(fit_h, H - y0), :] = fg[:min(fit_h, H - y0), :]
            s, r, tx, ty = (1.0, 0.0, 0.0, 0.0) if is_dlg else camera(p, t)
            gm = g if g is not None else global_motion(t)
            M = affine(W, H, s * extra_s * gm[0], r + extra_r + gm[1], tx + extra_tx + gm[2], ty + extra_ty + gm[3])
            return warp(bg, M, border)

        if is_dlg:
            # Subtle locked cinema feel during dialogue (no roll sway or zoom creep pushing faces off-edge)
            s, r, tx, ty = 1.0, 0.0, 0.0, 0.0
        else:
            s, r, tx, ty = camera(p, t)
        gm = g if g is not None else global_motion(t)
        base_cover = max(W / max(1.0, float(sw)), H / max(1.0, float(sh)))
        tot_s = base_cover * z_t * s * extra_s * gm[0]
        tot_r = r + extra_r + gm[1]
        tot_tx = tx + extra_tx + gm[2]
        tot_ty = ty + extra_ty + gm[3]

        # Clamp source focal point so the scaled frame covers the full output canvas with zero edge gaps
        half_vis_w = (W * 0.5) / max(1e-4, tot_s)
        half_vis_h = (H * 0.5) / max(1e-4, tot_s)
        src_cx = clamp(cx_n * sw, min(sw * 0.5, half_vis_w), max(sw * 0.5, sw - half_vis_w))
        src_cy = clamp(cy_n * sh, min(sh * 0.5, half_vis_h), max(sh * 0.5, sh - half_vis_h))

        rad = math.radians(-tot_r)
        ca = math.cos(rad) * tot_s
        sa = math.sin(rad) * tot_s
        ox = W * 0.5 + tot_tx
        oy = H * 0.5 + tot_ty
        M = np.array([
            [ca, -sa, ox - (ca * src_cx - sa * src_cy)],
            [sa,  ca, oy - (sa * src_cx + ca * src_cy)],
        ], dtype=np.float32)
        return cv2.warpAffine(src, M, (W, H), flags=cv2.INTER_LINEAR, borderMode=border)

    # Precomputed grids for CapCut wave_ripple distortion transition
    grid_x, grid_y = np.meshgrid(np.arange(W, dtype=np.float32), np.arange(H, dtype=np.float32))
    wave_ny = (grid_y / max(1.0, float(H))).astype(np.float32)

    def apply_wave_ripple(frame: np.ndarray, p: float, seed_idx: int) -> np.ndarray:
        """Full-bleed CapCut water/ripple wave distortion (7559665804745280829 style)."""
        inten = math.sin(math.pi * clamp(p, 0.0, 1.0)) ** 1.35
        if inten <= 0.02:
            return frame
        freq = 5.5 + (seed_idx % 3) * 1.4
        phase = p * 9.5 + seed_idx * 1.3
        amp_x = float(W) * 0.032 * inten
        amp_y = float(H) * 0.010 * inten
        shift_x = np.sin(wave_ny * (2.0 * math.pi * freq) + phase) * amp_x
        shift_y = np.cos(wave_ny * (2.0 * math.pi * (freq * 0.6)) - phase * 0.8) * amp_y
        mx = grid_x + shift_x
        my = grid_y + shift_y
        return cv2.remap(frame, mx, my, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT101)

    BOTH_KINDS = (
        "whip_left", "whip_right", "whip_up", "whip_down", "whip_mirror_v", "whip_mirror_h",
        "dissolve", "luma_glow", "blur", "dip", "glitch", "pip_zoom", "rebound_swing",
        "wave_ripple", "bloom_flash", "split_slide", "zoom_blur",
    )

    def transition_sources(c: Cut, t: float) -> Tuple[Optional[np.ndarray], Optional[np.ndarray]]:
        """Decode/interpolate each side once per output frame (shared by all blur subsamples)."""
        p = clamp((t - c.t0) / max(1e-4, c.dur), 0.0, 1.0)
        both = c.kind in BOTH_KINDS
        fa = sample(plans[c.a], t)[0] if (both or p < 0.62 or c.kind in ("cut", "punch") and t < c.time) else None
        fb = sample(plans[c.b], t)[0] if (both or p > 0.38 or c.kind in ("cut", "punch") and t >= c.time) else None
        return fa, fb

    def render_transition(c: Cut, t: float, fa: Optional[np.ndarray], fb: Optional[np.ndarray]) -> Tuple[np.ndarray, float]:
        """Composite of a transition at time t (no motion blur). Returns (frame, extra_flash)."""
        A, B = plans[c.a], plans[c.b]
        p = clamp((t - c.t0) / max(1e-4, c.dur), 0.0, 1.0)
        if fa is None and p < 0.5:
            fa = sample(A, t)[0]
        if fb is None and p >= 0.5:
            fb = sample(B, t)[0]
        g = global_motion(t)
        k = c.kind
        extra_flash = 0.0
        if k.startswith("zoom_in"):
            oa, ib = velocity_pair(p, 3.0)
            if p < 0.5:
                out = layer(A, t, fa, extra_s=1.0 + 1.25 * oa, g=g)
            else:
                out = layer(B, t, fb, extra_s=1.0 + 1.25 * ib, g=g)
            seam = smoothstep(0.44, 0.56, p)
            if 0.0 < seam < 1.0 and fa is not None and fb is not None:
                o2 = layer(B, t, fb, extra_s=1.0 + 1.25 * ib, g=g) if p < 0.5 else layer(A, t, fa, extra_s=1.0 + 1.25 * oa, g=g)
                out = cv2.addWeighted(out, 1 - (seam if p < 0.5 else 1 - seam), o2, (seam if p < 0.5 else 1 - seam), 0)
            extra_flash = 0.12 * math.exp(-((p - 0.5) / 0.08) ** 2)
            return out, extra_flash
        if k.startswith("zoom_out"):
            oa, ib = velocity_pair(p, 3.0)
            if p < 0.5:
                out = layer(A, t, fa, extra_s=1.0 / (1.0 + 0.9 * oa), g=g)
            else:
                out = layer(B, t, fb, extra_s=1.0 / (1.0 + 0.9 * ib), g=g)
            return out, 0.0
        if k in ("pip_zoom", "rebound_swing"):
            # Full-bleed CapCut Rebound Pull-Zoom / Swing (zero bordered inset cards!)
            sgn = 1.0 if (c.b % 2 == 0) else -1.0
            oa, ib = velocity_pair(p, 2.8)
            if p < 0.5:
                out = layer(
                    A, t, fa if fa is not None else sample(A, t)[0],
                    extra_s=1.0 + 0.65 * oa,
                    extra_r=-sgn * 7.5 * oa,
                    extra_ty=-H * 0.06 * oa,
                    g=g,
                )
            else:
                bounce = 1.0 + 0.42 * ib + 0.055 * math.sin((1.0 - p) * math.pi * 2.5) * ib
                out = layer(
                    B, t, fb if fb is not None else sample(B, t)[0],
                    extra_s=bounce,
                    extra_r=sgn * 6.5 * ib,
                    extra_ty=H * 0.05 * ib,
                    g=g,
                )
            seam = smoothstep(0.42, 0.58, p)
            if 0.0 < seam < 1.0 and fa is not None and fb is not None:
                o2 = layer(B, t, fb, extra_s=1.42, extra_r=sgn * 5.0, g=g) if p < 0.5 else layer(A, t, fa, extra_s=1.60, extra_r=-sgn * 5.0, g=g)
                wm = seam if p < 0.5 else (1.0 - seam)
                out = cv2.addWeighted(out, 1.0 - wm, o2, wm, 0)
            blur_env = math.sin(math.pi * p) ** 1.4
            if blur_env > 0.25:
                out = radial_zoom_blur(out, 0.55 * blur_env, samples=4)
                out = apply_chroma(out, max(1, int(6 * blur_env * W / 720)))
            extra_flash = 0.20 * math.exp(-((p - 0.5) / 0.11) ** 2)
            return out, extra_flash
        if k == "wave_ripple":
            la = layer(A, t, fa if fa is not None else sample(A, t)[0], extra_s=1.0 + 0.10 * p, g=g)
            lb = layer(B, t, fb if fb is not None else sample(B, t)[0], extra_s=1.12 - 0.12 * ease_out_cubic(p), g=g)
            mix = smoothstep(0.32, 0.68, p)
            out = cv2.addWeighted(la, 1.0 - mix, lb, mix, 0)
            out = apply_wave_ripple(out, p, c.b)
            inten = math.sin(math.pi * p) ** 1.3
            if inten > 0.25:
                out = apply_chroma(out, max(1, int(5 * inten * W / 720)))
            return out, 0.14 * (inten ** 2)
        if k == "bloom_flash":
            la = layer(A, t, fa if fa is not None else sample(A, t)[0], extra_s=1.0 + 0.08 * p, g=g)
            lb = layer(B, t, fb if fb is not None else sample(B, t)[0], extra_s=1.08 - 0.08 * ease_out_cubic(p), g=g)
            mix = smoothstep(0.35, 0.65, p)
            out = cv2.addWeighted(la, 1.0 - mix, lb, mix, 0)
            inten = math.sin(math.pi * p) ** 1.15
            rad = max(0.8, 18.0 * inten * (W / 720.0))
            out = cv2.GaussianBlur(out, (0, 0), rad)
            out = apply_glow(out, 0.55 * inten, 145)
            return out, 0.42 * (inten ** 1.6)
        if k == "split_slide":
            la = layer(A, t, fa if fa is not None else sample(A, t)[0], g=g)
            lb = layer(B, t, fb if fb is not None else sample(B, t)[0], g=g)
            e = ease_in_quart(p / 0.5) * 0.5 if p < 0.5 else 0.5 + ease_out_quart((p - 0.5) / 0.5) * 0.5
            mid_y = H // 2
            sx = int(round(e * W))
            out = np.empty_like(la)
            # Top half slides left, bottom half slides right
            if sx < W:
                out[:mid_y, : W - sx] = la[:mid_y, sx:]
                out[:mid_y, W - sx :] = lb[:mid_y, :sx]
                out[mid_y:, sx:] = la[mid_y:, : W - sx]
                out[mid_y:, :sx] = lb[mid_y:, W - sx :]
            else:
                out[:] = lb
            return out, 0.12 * math.exp(-((p - 0.5) / 0.10) ** 2)
        if k == "zoom_blur":
            oa, ib = velocity_pair(p, 3.0)
            if p < 0.5:
                out = layer(A, t, fa, extra_s=1.0 + 0.55 * oa, g=g)
            else:
                out = layer(B, t, fb, extra_s=1.0 + 0.55 * ib, g=g)
            seam = smoothstep(0.40, 0.60, p)
            if 0.0 < seam < 1.0 and fa is not None and fb is not None:
                o2 = layer(B, t, fb, extra_s=1.0 + 0.55 * ib, g=g) if p < 0.5 else layer(A, t, fa, extra_s=1.0 + 0.55 * oa, g=g)
                w_mix = seam if p < 0.5 else (1.0 - seam)
                out = cv2.addWeighted(out, 1.0 - w_mix, o2, w_mix, 0)
            blur_amt = math.sin(math.pi * p) ** 1.2
            out = radial_zoom_blur(out, 0.85 * blur_amt, samples=5)
            if blur_amt > 0.3:
                out = apply_chroma(out, max(2, int(8 * blur_amt * W / 720)))
            extra_flash = 0.20 * math.exp(-((p - 0.5) / 0.09) ** 2)
            return out, extra_flash
        if k.startswith("whip_"):
            dirv = {
                "whip_left": (-1, 0), "whip_right": (1, 0), "whip_up": (0, -1), "whip_down": (0, 1),
                "whip_mirror_v": (0, -1), "whip_mirror_h": (-1, 0),
            }.get(k, (-1, 0))
            span = W if dirv[0] else H
            e = ease_in_quart(p / 0.5) * 0.5 if p < 0.5 else 0.5 + ease_out_quart((p - 0.5) / 0.5) * 0.5
            off = e * span
            bmode = cv2.BORDER_REFLECT101
            la = layer(A, t, fa, extra_tx=dirv[0] * off, extra_ty=dirv[1] * off, g=g, border=bmode) if fa is not None else None
            lb = layer(B, t, fb, extra_tx=dirv[0] * (off - span), extra_ty=dirv[1] * (off - span), g=g, border=bmode) if fb is not None else None
            if la is None:
                return lb, 0.0
            if lb is None:
                return la, 0.0
            # hard split where the two frames meet (pure push)
            out = la.copy()
            edge = int(round(off))
            if dirv[0] < 0:
                x = W - edge
                out[:, max(0, x):] = lb[:, max(0, x):]
            elif dirv[0] > 0:
                out[:, :min(W, edge)] = lb[:, :min(W, edge)]
            elif dirv[1] < 0:
                y = H - edge
                out[max(0, y):, :] = lb[max(0, y):, :]
            else:
                out[:min(H, edge), :] = lb[:min(H, edge), :]
            return out, 0.0
        if k.startswith("spin"):
            sgn = 1.0 if k.endswith("cw") and not k.endswith("ccw") else -1.0
            oa, ib = velocity_pair(p, 3.0)
            if p < 0.5:
                return layer(A, t, fa, extra_s=1.0 + 0.5 * oa, extra_r=-sgn * 120.0 * oa, g=g), 0.0
            return layer(B, t, fb, extra_s=1.0 + 0.5 * ib, extra_r=sgn * 120.0 * ib, g=g), 0.0
        if k == "flash":
            if p < 0.5:
                out = layer(A, t, fa, extra_s=1.0 + 0.06 * ease_in_cubic(p / 0.5), g=g)
                return out, ease_in_cubic(p / 0.5) ** 1.5
            out = layer(B, t, fb, extra_s=1.0 + 0.08 * (1 - ease_out_cubic((p - 0.5) / 0.5)), g=g)
            return out, (1.0 - ease_out_cubic((p - 0.5) / 0.5))
        if k in ("dissolve", "luma_glow", "blur", "dip"):
            la = layer(A, t, fa, g=g)
            lb = layer(B, t, fb, g=g)
            if k == "dip":
                if p < 0.5:
                    return fade_black(la, ease_in_cubic(p / 0.5)), 0.0
                return fade_black(lb, 1.0 - ease_out_cubic((p - 0.5) / 0.5)), 0.0
            a = ease_in_out_sine(p)
            if k == "blur":
                r = 1.0 + 26.0 * math.sin(math.pi * p) * (W / 720.0)
                la = cv2.GaussianBlur(la, (0, 0), r)
                lb = cv2.GaussianBlur(lb, (0, 0), r)
            out = cv2.addWeighted(la, 1.0 - a, lb, a, 0)
            if k == "luma_glow":
                out = apply_glow(out, 0.45 * math.sin(math.pi * p), 150)
                extra_flash = 0.18 * math.sin(math.pi * p) ** 2
            return out, extra_flash
        if k == "glitch":
            use_b = p >= 0.5
            rng = np.random.default_rng(int(t * 1000) % 99991)
            if 0.25 < p < 0.75 and rng.random() < 0.35:
                use_b = not use_b
            src = fb if (use_b and fb is not None) else (fa if fa is not None else fb)
            base = layer(B if use_b else A, t, src, g=g)
            inten = math.sin(math.pi * p)
            out = apply_chroma(base, int(4 + 14 * inten * W / 720))
            n_sl = int(3 + 6 * inten)
            for _ in range(n_sl):
                y0 = int(rng.integers(0, H - 8))
                hh = int(rng.integers(6, max(8, H // 14)))
                sh = int(rng.integers(-int(W * 0.12 * inten) - 1, int(W * 0.12 * inten) + 2))
                out[y0:y0 + hh] = np.roll(out[y0:y0 + hh], sh, axis=1)
            return out, 0.0
        # cut / punch: hard switch at the cut point
        if t < c.time:
            return layer(A, t, fa if fa is not None else sample(A, t)[0], g=g), 0.0
        return layer(B, t, fb if fb is not None else sample(B, t)[0], g=g), 0.0

    BLUR_KINDS = (
        "zoom_in", "zoom_out", "whip_left", "whip_right", "whip_up", "whip_down",
        "whip_mirror_v", "whip_mirror_h", "spin_cw", "spin_ccw", "flash",
        "rebound_swing", "pip_zoom", "split_slide",
    )

    total_frames = max(1, int(round(total * fps)))
    open_stream(plans[0])
    if len(plans) > 1:
        open_stream(plans[1])
    progress(1)
    last_pct = -1
    LOOKAHEAD = 2.2

    for fi in range(total_frames):
        t = fi * dt
        # prefetch upcoming / release finished streams
        for p in plans:
            if p.stream is None and p.need_lo - LOOKAHEAD <= t <= p.need_hi:
                open_stream(p)
            elif p.stream is not None and t > p.need_hi + 0.05:
                p.stream.close()
                p.stream = None
        for ov in overlay_plans:
            if ov["stream"] is None and ov["start"] - 1.5 <= t <= ov["end"]:
                open_overlay_stream(ov)
            elif ov["stream"] is not None and t > ov["end"] + 0.1:
                ov["stream"].close()
                ov["stream"] = None

        active = None
        for c in cuts:
            if c.dur > 0 and c.t0 <= t < c.t1:
                active = c
                break

        extra_flash = 0.0
        if active is not None:
            fa_src, fb_src = transition_sources(active, t)
            if active.kind in BLUR_KINDS:
                # true motion blur: supersample the transform across the shutter interval
                n_sub = 7 if quality == "preview" else 10
                acc = None
                fl_acc = 0.0
                for k in range(n_sub):
                    ts = t + (k / (n_sub - 1) - 0.5) * dt * look.shutter
                    fr, fl = render_transition(active, ts, fa_src, fb_src)
                    fl_acc += fl
                    if acc is None:
                        acc = fr.astype(np.float32)
                    else:
                        cv2.accumulate(fr, acc)
                frame = (acc / n_sub).astype(np.uint8)
                extra_flash = fl_acc / n_sub
            else:
                frame, extra_flash = render_transition(active, t, fa_src, fb_src)
        else:
            ci = clip_at(t)
            p = plans[ci]
            src, _ = sample(p, t)
            frame = layer(p, t, src)
            # Elastic cut snap-in + brief radial blur on incoming cuts
            pc = cut_by_b.get(ci)
            if pc is not None:
                x = t - pc.time
                if pc.kind == "punch" and 0 <= x < 0.35:
                    s = 1.0 + 0.17 * math.exp(-x * 15.0) * math.cos(x * 28.0)
                    r = (look.cut_tilt if ci % 2 == 0 else -look.cut_tilt) * math.exp(-x * 13.0)
                    frame = warp(frame, affine(W, H, s, r, 0, 0))
                    if x < 0.055:
                        frame = radial_zoom_blur(frame, 0.55 * (1.0 - x / 0.055), samples=4)
                elif look.cut_snap > 0.01 and pc.kind not in ("cut", "dissolve", "luma_glow", "bloom_flash", "blur") and 0 <= x < 0.28:
                    s = 1.0 + look.cut_snap * math.exp(-x * 14.0) * math.cos(x * 24.0)
                    r = (look.cut_tilt if ci % 2 == 0 else -look.cut_tilt) * math.exp(-x * 13.0)
                    frame = warp(frame, affine(W, H, s, r, 0, 0))
                    if x < 0.045:
                        frame = radial_zoom_blur(frame, 0.38 * (1.0 - x / 0.045), samples=4)

        sm, rot, tx, ty, chroma, flash = global_motion(t)
        if fxtl is not None:
            bdx, bdy, bds = fxtl.camera_blur(t, dt)
            frame = fxtl.motion_blur(frame, bdx, bdy, bds)
            frame = fxtl.grade(frame, t)
            frame = fxtl.post(frame, t)
        # strobe on the drop for strobe styles
        if look.strobe and 0 <= t - drop < 0.28 and int((t - drop) * fps) % 4 == 1:
            flash = max(flash, 0.55)

        # True 2-frame B&W impact frames on AMV drops & hard hits
        if look.impact_frames:
            for (it, s) in impacts:
                dt_imp = t - it
                if 0.0 <= dt_imp < 0.045 and s >= 0.65:
                    g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
                    _, bw = cv2.threshold(g, 118, 255, cv2.THRESH_BINARY)
                    if dt_imp > 0.018:
                        bw = 255 - bw
                    frame = cv2.cvtColor(bw, cv2.COLOR_GRAY2BGR)
                    break

        # CapCut Ghost Afterimage velocity trail on major beat impacts (7481648661630356789)
        if look.ghost_trail:
            for (it, s) in impacts:
                dt_g = t - it
                if 0.0 <= dt_g < 0.22 and s >= 0.5:
                    g_alpha = 0.28 * s * math.exp(-dt_g * 11.0)
                    g_scale = 1.0 + 0.14 * (1.0 - ease_out_cubic(dt_g / 0.22))
                    ghost = warp(frame, affine(W, H, g_scale, 0.0, 0.0, 0.0))
                    frame = cv2.addWeighted(frame, 1.0 - g_alpha, ghost, g_alpha, 0)
                    break

        if (bw_post_drop and t >= drop) or (bw_to_color and t < drop):
            g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
            g = cv2.convertScaleAbs(g, alpha=1.22, beta=-10)
            frame = cv2.cvtColor(g, cv2.COLOR_GRAY2BGR)

        # finishing
        if look.glow > 0:
            frame = apply_glow(frame, look.glow, look.glow_thresh)
        if chroma >= 1.0:
            frame = apply_chroma(frame, int(chroma * W / 720.0))
        if vignette is not None:
            frame = cv2.multiply(frame, vignette, scale=1.0 / 255.0)
        if grain:
            gp, gn = grain[fi % len(grain)]
            frame = cv2.subtract(cv2.add(frame, gp), gn)
        if dark_box_mask is not None:
            frame = cv2.multiply(frame, dark_box_mask, scale=1.0 / 255.0)
        elif look.framing == "cinema_bars" or look.letterbox > 0:
            bh = int(H * (look.letterbox if look.letterbox > 0 else 0.185))
            frame[:bh] = 0
            frame[H - bh:] = 0

        # ---- multi-layer animated inset cards (overlays) ------------------
        for ov in overlay_plans:
            if ov["start"] <= t < ov["end"]:
                age = t - ov["start"]
                left = ov["end"] - t
                ent = ease_out_back(clamp(age / 0.15, 0.0, 1.0), 1.65)
                ex = 0.38 + 0.62 * ease_out_cubic(clamp(left / 0.11, 0.0, 1.0))
                card_s = ent * ex * (1.0 + 0.025 * math.sin(age * 4.5))
                op = clamp(age / 0.05, 0.0, 1.0) * clamp(left / 0.08, 0.0, 1.0)
                dim = 1.0 - ov["dim"] * op
                if dim < 0.99:
                    frame = cv2.convertScaleAbs(frame, alpha=dim)
                card_bgr = sample_overlay(ov, t)
                tilt = ov["tilt"] * (0.7 + 0.3 * math.cos(age * 5.2))
                cy_card = int(H * 0.47) if look.framing == "dark_box" else int(H * 0.44)
                composite_pip_card(
                    frame, card_bgr, W // 2, cy_card,
                    card_s, tilt, op, look.accent_rgb,
                    radius=max(14, int(W * 0.028)), border_px=0,
                )
                break

        # ---- persistent animated top title & bottom hook tag --------------
        if top_title_lay is not None:
            t_op = clamp(t / 0.18, 0.0, 1.0)
            t_bob = int(round(math.sin(t * 2.4) * (H * 0.003)))
            t_cy = int(H * 0.105) + t_bob + int(round(ty * 0.35))
            overlay_bgra(frame, top_title_lay, W // 2 + int(round(tx * 0.35)), t_cy, t_op)
        if bottom_tag_lay is not None:
            b_op = clamp(t / 0.22, 0.0, 1.0)
            overlay_bgra(frame, bottom_tag_lay, W // 2, int(H * 0.875), b_op)

        # ---- kinetic captions (word_pop / center_pop) layered above cards -
        drew_caption = False
        for wc in word_cues:
            if wc.start <= t < wc.end:
                dur_c = max(0.1, wc.end - wc.start)
                age = t - wc.start
                left = wc.end - t
                op = clamp(age / 0.06, 0.0, 1.0) * clamp(left / 0.08, 0.0, 1.0)
                pill_x0 = 0
                pill_h, pill_w = wc.pill_bgra.shape[:2]
                y_pill_top = wc.cy - pill_h // 2
                if cap_max_bg > 0:
                    caption_scrim(frame, wc.cy, int(pill_h * 1.6), cap_max_bg)
                overlay_bgra(frame, wc.pill_bgra, W // 2, wc.cy, op)
                frac = age / dur_c
                for ws in wc.words:
                    if frac >= ws.trigger_frac:
                        w_age = max(0.0, age - ws.trigger_frac * dur_c)
                        if spoken_mode:
                            # Smooth AE kinetic reveal: subtle settle + fade + slight upward drift (no cartoon bounce)
                            p_in = ease_out_cubic(clamp(w_age / 0.11, 0.0, 1.0))
                            w_s = 1.09 - 0.09 * p_in
                            w_op = op * clamp(w_age / 0.075, 0.0, 1.0)
                            dy = int(round((1.0 - p_in) * (H * 0.007)))
                        else:
                            w_s = 0.45 + 0.55 * ease_out_back(clamp(w_age / 0.085, 0.0, 1.0), 1.5)
                            w_op = op
                            dy = 0
                        spr = ws.bgra
                        if abs(w_s - 1.0) > 0.015:
                            sw_ = max(2, int(spr.shape[1] * w_s))
                            sh_ = max(2, int(spr.shape[0] * w_s))
                            spr = cv2.resize(spr, (sw_, sh_), interpolation=cv2.INTER_LINEAR)
                        overlay_bgra(frame, spr, pill_x0 + ws.cx, y_pill_top + ws.cy + dy, w_op)
                drew_caption = True
                break
        if not drew_caption:
            for (c_st, c_en, lay, is_hook, tilt_deg) in center_cues:
                if c_st <= t < c_en:
                    age = t - c_st
                    left = c_en - t
                    s = 0.52 + 0.48 * ease_out_back(clamp(age / 0.095, 0.0, 1.0), 1.75)
                    op = clamp(age / 0.045, 0.0, 1.0) * clamp(left / 0.07, 0.0, 1.0)
                    l2 = lay
                    if abs(s - 1.0) > 0.015:
                        lw = max(2, int(lay.shape[1] * s))
                        lh = max(2, int(lay.shape[0] * s))
                        l2 = cv2.resize(lay, (lw, lh), interpolation=cv2.INTER_LINEAR)
                    if abs(tilt_deg) > 0.1 and age < 0.25:
                        ang = tilt_deg * (1.0 - ease_out_cubic(age / 0.25))
                        lh2, lw2 = l2.shape[:2]
                        M = cv2.getRotationMatrix2D((lw2 * 0.5, lh2 * 0.5), ang, 1.0)
                        l2 = cv2.warpAffine(l2, M, (lw2, lh2), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_CONSTANT, borderValue=(0, 0, 0, 0))
                    if spoken_mode:
                        cy = int(H * (0.58 if H > W else 0.60))
                    elif look.caption_pos == "dark_box":
                        cy = int(H * 0.145) if (is_hook and top_title_lay is None) else int(H * 0.80)
                    elif look.caption_pos == "top_bar":
                        cy = int(H * 0.115) if top_title_lay is None else int(H * 0.78)
                    elif look.caption_pos == "center":
                        cy = int(H * 0.67)
                    else:
                        cy = int(H * 0.76)
                    if cap_max_bg > 0:
                        caption_scrim(frame, cy, int(l2.shape[0] * 1.4), cap_max_bg)
                    overlay_bgra(frame, l2, W // 2, cy, op)
                    break

        if fxtl is not None:
            frame = fxtl.title(frame, t)
            frame = fxtl.flash(frame, t)
        flash_total = clamp(flash + extra_flash, 0.0, 1.0)
        if flash_total > 0:
            frame = screen_white(frame, flash_total)
        # No fade from/to black: frame 0 is the platform thumbnail and shorts loop, so
        # the first and last frames must be real pictures (audio still gets click-free fades).

        if werr:
            break
        wq.put(np.ascontiguousarray(frame).tobytes())
        pct = int(2 + 96 * (fi + 1) / total_frames)
        if pct != last_pct:
            progress(pct)
            last_pct = pct

    wq.put(None)
    wt.join()
    for p in plans:
        if p.stream is not None:
            p.stream.close()
    for ov in overlay_plans:
        if ov["stream"] is not None:
            ov["stream"].close()
    try:
        if enc.stdin:
            enc.stdin.close()
    except Exception:
        pass
    err = enc.stderr.read().decode("utf-8", "ignore") if enc.stderr else ""
    rc = enc.wait()
    if rc != 0 or werr:
        raise SystemExit(f"encoder failed ({rc}): {err.strip()[-800:]} {werr}")
    progress(100)
    sys.stderr.write(
        f"seamless_engine: {total_frames} frames {W}x{H}@{fps:.0f} style={look.name} "
        f"in {time.perf_counter() - t_wall:.1f}s\n"
    )


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    render(sys.argv[1], sys.argv[2])
    return 0


if __name__ == "__main__":
    sys.exit(main())
