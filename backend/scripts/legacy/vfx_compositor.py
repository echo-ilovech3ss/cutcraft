#!/usr/bin/env python3
# RETIRED. CutCraft renders with `seamless_engine.py` and `beat_fx.py` only.
#
# This compositor drew the "movie edit" look (floating frame, text matte, triptych) for the
# movie-edit, horror-edit, dark-psychology and ai-pov-story skills. Those skills are now styles
# in `styles/*.dna.json` and run through the seamless engine. Nothing imports this file. The audio
# graph builder it used to host lives in `audio_graph.py`. Kept here for reference until the
# fidelity loop confirms the seamless engine covers every look, then it can be deleted.
"""
CutCraft 2026 Multi-Layer VFX Video Compositor
Compiles a CutCraft spec.json (TimelineIR + style preset + beats + SFX cues)
into a pro 1080x1920@60fps (or 720x1280@60fps fast preview) MP4 with multi-layer
VFX and mixed AAC 192k audio.

Usage:
    python backend/scripts/vfx_compositor.py <spec.json> <output.mp4>
"""

from __future__ import annotations

import concurrent.futures
import json
import math
import os
import re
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


# =============================================================================
# Easing & Nonlinear Velocity Curves
# =============================================================================

def clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else (hi if x > hi else x)


def ease_out_cubic(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    u = 1.0 - t
    return 1.0 - u * u * u


def ease_in_cubic(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    return t * t * t


def ease_in_out_cubic(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    if t < 0.5:
        return 4.0 * t * t * t
    u = -2.0 * t + 2.0
    return 1.0 - (u * u * u) * 0.5


def ease_in_expo(t: float) -> float:
    t = clamp(t, 0.0, 1.0)
    if t <= 0.0:
        return 0.0
    return math.pow(2.0, 10.0 * t - 10.0)


def smoothstep(edge0: float, edge1: float, x: float) -> float:
    if edge1 <= edge0:
        return 1.0 if x >= edge1 else 0.0
    t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


class VelocityRampLUT:
    """
    True nonlinear Bezier/S-curve velocity speed ramp:
      - First 20%  (u in [0.00, 0.20]): fast ~2.4x whip-in decelerating smoothly
      - Middle 55% (u in [0.20, 0.75]): silky ~0.35x slow-mo hero peak
      - Last 25%   (u in [0.75, 1.00]): smooth ramp up to ~2.2x whip-out
    Precomputes both normalized source-progress S(u) in [0, 1] and instantaneous
    velocity v(u) so sampling is O(1) and monotonic.
    """

    def __init__(self, samples: int = 1024) -> None:
        self.n = samples
        u = np.linspace(0.0, 1.0, samples, dtype=np.float64)
        v = np.empty_like(u)
        for i, x in enumerate(u):
            if x < 0.20:
                # 2.4x -> 0.35x smooth cosine-S deceleration
                blend = smoothstep(0.03, 0.22, x)
                v[i] = 2.40 * (1.0 - blend) + 0.35 * blend
            elif x <= 0.75:
                # Silky slow-mo hero trough (0.35x with gentle breath)
                mid_blend = smoothstep(0.20, 0.28, x) * (1.0 - smoothstep(0.68, 0.75, x))
                v[i] = 0.35 * mid_blend + 0.42 * (1.0 - mid_blend)
            else:
                # 0.35x -> 2.2x smooth whip-out acceleration
                blend = smoothstep(0.73, 0.96, x)
                v[i] = 0.35 * (1.0 - blend) + 2.20 * blend

        # Trapezoidal integration -> normalized S(u) in [0, 1]
        du = 1.0 / (samples - 1)
        cdf = np.zeros(samples, dtype=np.float64)
        cdf[1:] = np.cumsum(0.5 * (v[:-1] + v[1:]) * du)
        total = max(cdf[-1], 1e-6)
        self.s_lut = cdf / total
        self.v_lut = v / total  # effective normalized instantaneous speed

    def sample(self, u: float) -> Tuple[float, float]:
        """Returns (source_progress in [0, 1], instantaneous_speed)."""
        u = clamp(u, 0.0, 1.0)
        idx_f = u * (self.n - 1)
        i0 = int(idx_f)
        i1 = min(i0 + 1, self.n - 1)
        frac = idx_f - i0
        s = float(self.s_lut[i0] * (1.0 - frac) + self.s_lut[i1] * frac)
        vel = float(self.v_lut[i0] * (1.0 - frac) + self.v_lut[i1] * frac)
        return s, vel


VELOCITY_RAMP = VelocityRampLUT()


# =============================================================================
# Genre Style Profiles & Fast Color Grading LUTs
# =============================================================================

@dataclass
class StyleProfile:
    name: str
    lut_bgr: np.ndarray               # (256, 1, 3) uint8 LUT for cv2.LUT
    desat_amount: float               # 0.0 = full color, 0.45 = cold desat
    halation_thresh: int              # 0..255 luma threshold
    halation_strength: float          # 0..0.6
    halation_tint_bgr: Tuple[float, float, float]
    grain_strength: float             # ~4..14 uint8 noise amplitude
    vignette_strength: float          # 0.25..0.78
    rim_color_bgr: Tuple[int, int, int]
    rim_alpha: float
    backlight_bgr: Tuple[int, int, int]
    backlight_strength: float
    accent_rgb: Tuple[int, int, int]  # for typography highlights
    flash_bgr: Tuple[int, int, int]
    strobe_horror: bool = False
    matte_rim_bgr: Tuple[int, int, int] = (140, 220, 160)
    dip_to_black_cuts: bool = False


def _curve_lut(
    contrast: float,
    shadow_crush: float,
    highlight_roll: float,
    b_shift: Tuple[float, float, float],
    g_shift: Tuple[float, float, float],
    r_shift: Tuple[float, float, float],
    matte_lift: float = 0.0,
) -> np.ndarray:
    """
    Builds a (256, 1, 3) uint8 BGR LUT combining S-curve contrast, shadow crush,
    matte black lift, and 3-zone (shadows, mids, highlights) color grading.
    """
    x = np.linspace(0.0, 1.0, 256, dtype=np.float32)

    # Shadow crush
    y = np.clip((x - shadow_crush) / max(1.0 - shadow_crush, 0.1), 0.0, 1.0)

    # Filmic S-curve contrast around midpoint 0.48
    if contrast != 1.0:
        # Smooth logistic-like curve blended with linear
        s = 1.0 / (1.0 + np.exp(-contrast * 6.0 * (y - 0.48)))
        s = (s - s[0]) / max(s[-1] - s[0], 1e-5)
        y = 0.55 * y + 0.45 * s

    # Highlight roll-off
    if highlight_roll > 0.0:
        y = y - highlight_roll * np.power(np.maximum(y - 0.65, 0.0), 2.0)

    # Zone weights: shadows, midtones, highlights
    w_sh = np.power(1.0 - y, 2.2)
    w_hi = np.power(y, 2.2)
    w_mi = 4.0 * y * (1.0 - y)

    channels = []
    for sh, mi, hi in (b_shift, g_shift, r_shift):
        c = y + sh * w_sh + mi * w_mi + hi * w_hi
        if matte_lift > 0.0:
            c = matte_lift + c * (1.0 - matte_lift)
        channels.append(np.clip(c * 255.0, 0, 255).astype(np.uint8))

    lut = np.stack(channels, axis=1).reshape(256, 1, 3)
    return lut


def get_style_profile(preset_name: str) -> StyleProfile:
    key = (preset_name or "movie_edit").strip().lower()
    if key == "horror_edit":
        return StyleProfile(
            name="horror_edit",
            lut_bgr=_curve_lut(
                contrast=1.25,
                shadow_crush=0.06,
                highlight_roll=0.05,
                b_shift=(0.05, 0.04, 0.03),
                g_shift=(0.02, 0.01, -0.01),
                r_shift=(-0.05, -0.05, -0.04),
                matte_lift=0.01,
            ),
            desat_amount=0.46,
            halation_thresh=205,
            halation_strength=0.22,
            halation_tint_bgr=(1.15, 1.05, 0.78),
            grain_strength=13.5,
            vignette_strength=0.72,
            rim_color_bgr=(195, 210, 215),
            rim_alpha=0.45,
            backlight_bgr=(85, 65, 30),
            backlight_strength=0.28,
            accent_rgb=(210, 232, 240),
            flash_bgr=(255, 255, 255),
            strobe_horror=True,
            matte_rim_bgr=(215, 225, 185),
            dip_to_black_cuts=False,
        )
    if key == "dark_psychology":
        return StyleProfile(
            name="dark_psychology",
            lut_bgr=_curve_lut(
                contrast=1.18,
                shadow_crush=0.07,
                highlight_roll=0.08,
                b_shift=(-0.03, -0.03, -0.04),
                g_shift=(-0.01, 0.00, 0.01),
                r_shift=(0.02, 0.03, 0.04),
                matte_lift=0.032,
            ),
            desat_amount=0.28,
            halation_thresh=195,
            halation_strength=0.24,
            halation_tint_bgr=(0.75, 0.88, 1.18),
            grain_strength=9.5,
            vignette_strength=0.64,
            rim_color_bgr=(165, 175, 195),
            rim_alpha=0.42,
            backlight_bgr=(35, 32, 95),
            backlight_strength=0.26,
            accent_rgb=(220, 42, 48),  # subtle crimson hook accent
            flash_bgr=(215, 220, 245),
            strobe_horror=False,
            matte_rim_bgr=(75, 80, 215),
            dip_to_black_cuts=True,
        )
    if key in ("ai_pov", "reel_recreate"):
        return StyleProfile(
            name=key,
            lut_bgr=_curve_lut(
                contrast=1.10,
                shadow_crush=0.03,
                highlight_roll=0.06,
                b_shift=(0.02, -0.01, -0.03),
                g_shift=(0.01, 0.01, 0.01),
                r_shift=(-0.01, 0.02, 0.05),
                matte_lift=0.015,
            ),
            desat_amount=0.06,
            halation_thresh=185,
            halation_strength=0.34,
            halation_tint_bgr=(0.78, 0.96, 1.22),
            grain_strength=6.5,
            vignette_strength=0.42,
            rim_color_bgr=(205, 218, 232),
            rim_alpha=0.50,
            backlight_bgr=(55, 85, 130),
            backlight_strength=0.30,
            accent_rgb=(250, 216, 165),
            flash_bgr=(240, 246, 255),
            strobe_horror=False,
            matte_rim_bgr=(150, 200, 245),
            dip_to_black_cuts=False,
        )

    # Default: "movie_edit" (Lanterns emerald-teal shadows, rich filmic contrast, halation)
    return StyleProfile(
        name="movie_edit",
        lut_bgr=_curve_lut(
            contrast=1.20,
            shadow_crush=0.055,
            highlight_roll=0.06,
            b_shift=(0.02, 0.01, -0.02),
            g_shift=(0.045, 0.035, 0.025),
            r_shift=(-0.04, -0.01, 0.03),
            matte_lift=0.012,
        ),
        desat_amount=0.10,
        halation_thresh=188,
        halation_strength=0.32,
        halation_tint_bgr=(0.92, 1.20, 0.90),  # subtle emerald-warm halation
        grain_strength=7.5,
        vignette_strength=0.50,
        rim_color_bgr=(168, 224, 185),         # silver-emerald rim
        rim_alpha=0.58,
        backlight_bgr=(65, 118, 62),           # soft emerald backlight
        backlight_strength=0.34,
        accent_rgb=(180, 242, 205),
        flash_bgr=(230, 255, 240),
        strobe_horror=False,
        matte_rim_bgr=(135, 235, 165),
        dip_to_black_cuts=False,
    )


# =============================================================================
# Precomputed Fast Effects Assets (Vignette, Grain Sheet, Motion Kernels)
# =============================================================================

def build_vignette_mask(w: int, h: int, strength: float) -> np.ndarray:
    """Returns (H, W, 3) uint8 radial vignette multiplier in [0..255]."""
    yy = np.linspace(-1.0, 1.0, h, dtype=np.float32)[:, None]
    xx = np.linspace(-1.0, 1.0, w, dtype=np.float32)[None, :]
    # Slightly taller ellipse for 9:16 portrait cinema feel
    r2 = (xx * xx) * 0.92 + (yy * yy) * 0.78
    mask = 1.0 - strength * np.power(np.clip(r2, 0.0, 2.2), 1.35)
    mask = np.clip(mask, 0.12, 1.0)
    m_u8 = (mask * 255.0).astype(np.uint8)
    return np.repeat(m_u8[:, :, None], 3, axis=2)


def build_grain_sheet(w: int, h: int, strength: float, pad: int = 96) -> Tuple[np.ndarray, np.ndarray]:
    """
    Precomputes positive and negative 35mm organic grain sheets at half-res
    upsampled slightly for authentic film-stock grain texture.
    Returns (pos_sheet, neg_sheet) of shape (h + pad, w + pad, 3) uint8 so each
    frame does O(1) view slicing + cv2.add / cv2.subtract!
    """
    rng = np.random.default_rng(2026)
    gh = (h + pad) // 2 + 2
    gw = (w + pad) // 2 + 2
    # Slightly correlated luma + tiny chroma grain like 35mm 500T film
    luma_noise = rng.normal(0.0, strength, size=(gh, gw, 1)).astype(np.float32)
    chroma_noise = rng.normal(0.0, strength * 0.22, size=(gh, gw, 3)).astype(np.float32)
    noise_half = luma_noise + chroma_noise
    noise = cv2.resize(noise_half, (w + pad, h + pad), interpolation=cv2.INTER_LINEAR)
    pos = np.clip(noise, 0.0, 48.0).astype(np.uint8)
    neg = np.clip(-noise, 0.0, 48.0).astype(np.uint8)
    return pos, neg


def build_whip_kernels(base_size: int) -> Dict[str, np.ndarray]:
    """Builds compact directional linear motion-blur kernels for cv2.filter2D."""
    k = max(5, base_size | 1)
    # Horizontal linear kernel
    kh = np.zeros((1, k), dtype=np.float32)
    kh[0, :] = 1.0 / k
    # Vertical linear kernel
    kv = np.zeros((k, 1), dtype=np.float32)
    kv[:, 0] = 1.0 / k
    # Subtle diagonal kernel (compact so filter2D stays fast)
    kd_sz = max(5, min(11, (k // 2) | 1))
    kd = np.eye(kd_sz, dtype=np.float32) / kd_sz
    kd_flip = np.fliplr(kd).copy()
    return {"h": kh, "v": kv, "d1": kd, "d2": kd_flip}


def screen_blend_uint8(base: np.ndarray, overlay: np.ndarray, alpha: float) -> np.ndarray:
    """
    Exact Screen blend in uint8 OpenCV SIMD (zero float32 full-frame allocs):
        out = A + (alpha*B) - (A * (alpha*B)) / 255
    """
    if alpha <= 0.001:
        return base
    if alpha < 0.999:
        ov_s = cv2.convertScaleAbs(overlay, alpha=float(alpha))
    else:
        ov_s = overlay
    prod = cv2.multiply(base, ov_s, scale=1.0 / 255.0)
    return cv2.add(base, cv2.subtract(ov_s, prod))


def apply_chromatic_aberration(frame: np.ndarray, shift_px: int) -> np.ndarray:
    """Fast RGB chromatic split: R (+shift_px), B (-shift_px) with edge clamp."""
    if shift_px <= 0:
        return frame
    h, w = frame.shape[:2]
    s = min(shift_px, w // 8)
    if s <= 0:
        return frame
    out = frame.copy()
    # Red channel (index 2) shifted right by +s
    out[:, s:, 2] = frame[:, : w - s, 2]
    out[:, :s, 2] = frame[:, 0:1, 2]
    # Blue channel (index 0) shifted left by -s
    out[:, : w - s, 0] = frame[:, s:, 0]
    out[:, w - s :, 0] = frame[:, w - 1 : w, 0]
    return out


def apply_halation_glow(
    frame: np.ndarray,
    profile: StyleProfile,
) -> np.ndarray:
    """
    Ultra-fast 1/8-res strided bright-highlight halation glow with Screen
    attenuation (1 - A)*B computed at bloom resolution, upsampled once, and
    added in-place! ~1.5ms at 1080x1920 with zero highlight clipping.
    """
    if profile.halation_strength <= 0.01:
        return frame
    h, w = frame.shape[:2]
    small = frame[::8, ::8]
    thresh = int(profile.halation_thresh)
    hi = cv2.subtract(small, (thresh, thresh, thresh, 0))
    gain = (255.0 / max(255 - thresh, 20)) * profile.halation_strength
    tb, tg, tr = profile.halation_tint_bgr
    hi_f = hi.astype(np.float32)
    hi_f[:, :, 0] *= gain * tb
    hi_f[:, :, 1] *= gain * tg
    hi_f[:, :, 2] *= gain * tr
    hi_u8 = np.clip(hi_f, 0, 255).astype(np.uint8)
    blur = cv2.GaussianBlur(hi_u8, (0, 0), sigmaX=5.0, sigmaY=5.0)
    # Screen factor (1 - A) applied at low-freq bloom resolution
    inv = cv2.subtract((255, 255, 255, 0), small)
    att = cv2.multiply(blur, inv, scale=1.0 / 255.0)
    glow = cv2.resize(att, (w, h), interpolation=cv2.INTER_LINEAR)
    cv2.add(frame, glow, dst=frame)
    return frame


def apply_genre_grade_and_finish(
    frame: np.ndarray,
    profile: StyleProfile,
    vignette_u8: np.ndarray,
    grain_pos: np.ndarray,
    grain_neg: np.ndarray,
    frame_idx: int,
) -> np.ndarray:
    """
    In-place SIMD genre color grade LUT + optional desaturation + halation +
    35mm grain + radial vignette (~4.7ms/frame at 1080x1920!).
    """
    if not frame.flags.writeable:
        frame = frame.copy()

    # 1. Optional genre desaturation (horror / dark psychology)
    if profile.desat_amount >= 0.14:
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        gray3 = cv2.cvtColor(gray, cv2.COLOR_GRAY2BGR)
        cv2.addWeighted(
            frame, 1.0 - profile.desat_amount, gray3, profile.desat_amount, 0.0, dst=frame
        )

    # 2. Genre 3-channel 1D LUT (crushed blacks, S-curve, emerald/cyan/warm grade)
    cv2.LUT(frame, profile.lut_bgr, dst=frame)

    # 3. Bright-highlight halation glow
    apply_halation_glow(frame, profile)

    # 4. 35mm organic film grain (O(1) slice from precomputed sheet, in-place)
    if profile.grain_strength > 0.2:
        h, w = frame.shape[:2]
        pad_y = grain_pos.shape[0] - h
        pad_x = grain_pos.shape[1] - w
        if pad_y > 0 and pad_x > 0:
            dy = (frame_idx * 37 + 11) % pad_y
            dx = (frame_idx * 53 + 29) % pad_x
            gp = grain_pos[dy : dy + h, dx : dx + w]
            gn = grain_neg[dy : dy + h, dx : dx + w]
            cv2.add(frame, gp, dst=frame)
            cv2.subtract(frame, gn, dst=frame)

    # 5. Radial cinema vignette (in-place SIMD multiply)
    cv2.multiply(frame, vignette_u8, dst=frame, scale=1.0 / 255.0)
    return frame


# =============================================================================
# Font Discovery & Pre-Rendered Typography Layers (PIL)
# =============================================================================

def _find_font(candidates: List[str]) -> Optional[str]:
    for path in candidates:
        if os.path.isfile(path):
            return path
    return None


def load_serif_italic_font(size: int) -> ImageFont.FreeTypeFont:
    fp = _find_font([
        r"C:\Windows\Fonts\cambriai.ttf",
        r"C:\Windows\Fonts\georgiai.ttf",
        r"C:\Windows\Fonts\timesi.ttf",
        r"C:\Windows\Fonts\ariali.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
    ])
    if fp:
        return ImageFont.truetype(fp, size)
    return ImageFont.load_default()


def load_bold_condensed_font(size: int) -> ImageFont.FreeTypeFont:
    bahnschrift = r"C:\Windows\Fonts\bahnschrift.ttf"
    if os.path.isfile(bahnschrift):
        font = ImageFont.truetype(bahnschrift, size)
        try:
            # Weight=700 (Bold), Width=75 (Condensed)
            font.set_variation_by_axes([700, 75])
        except Exception:
            pass
        return font
    fp = _find_font([
        r"C:\Windows\Fonts\impact.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        r"C:\Windows\Fonts\segoeuib.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ])
    if fp:
        return ImageFont.truetype(fp, size)
    return ImageFont.load_default()


def _wrap_text(text: str, font: ImageFont.FreeTypeFont, max_w: int, draw: ImageDraw.ImageDraw) -> List[str]:
    words = text.strip().split()
    if not words:
        return []
    lines: List[str] = []
    cur = words[0]
    for w in words[1:]:
        test = f"{cur} {w}"
        bbox = draw.textbbox((0, 0), test, font=font)
        if (bbox[2] - bbox[0]) <= max_w:
            cur = test
        else:
            lines.append(cur)
            cur = w
    lines.append(cur)
    return lines


def render_editorial_hook_rgba(
    text: str,
    canvas_w: int,
    style: StyleProfile,
) -> Optional[np.ndarray]:
    """
    Pre-renders crisp editorial serif italic hook typography as BGRA uint8 array
    with soft drop shadow and optional crimson accent word (for dark_psychology).
    """
    text = (text or "").strip()
    if not text:
        return None

    font_size = max(26, int(canvas_w * 0.048))
    font = load_serif_italic_font(font_size)
    max_text_w = int(canvas_w * 0.82)

    tmp_img = Image.new("RGBA", (canvas_w, 400), (0, 0, 0, 0))
    tmp_draw = ImageDraw.Draw(tmp_img)
    lines = _wrap_text(text, font, max_text_w, tmp_draw)
    if not lines:
        return None

    line_h = int(font_size * 1.32)
    pad_y = 28
    out_h = len(lines) * line_h + pad_y * 2
    img = Image.new("RGBA", (canvas_w, out_h), (0, 0, 0, 0))
    shadow_img = Image.new("RGBA", (canvas_w, out_h), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    sdraw = ImageDraw.Draw(shadow_img)

    use_crimson_word = style.name == "dark_psychology"
    accent_rgb = style.accent_rgb
    base_rgb = (242, 244, 246)

    for idx, line in enumerate(lines):
        bbox = draw.textbbox((0, 0), line, font=font)
        tw = bbox[2] - bbox[0]
        x = (canvas_w - tw) // 2
        y = pad_y + idx * line_h

        # Soft shadow pass
        sdraw.text((x, y + 3), line, font=font, fill=(0, 0, 0, 195))

        if use_crimson_word and idx == len(lines) - 1:
            # Highlight final word in subtle crimson accent
            parts = line.rsplit(" ", 1)
            if len(parts) == 2:
                prefix = parts[0] + " "
                last_word = parts[1]
                pb = draw.textbbox((0, 0), prefix, font=font)
                pw = pb[2] - pb[0]
                draw.text((x, y), prefix, font=font, fill=(*base_rgb, 245))
                draw.text((x + pw, y), last_word, font=font, fill=(*accent_rgb, 255))
            else:
                draw.text((x, y), line, font=font, fill=(*accent_rgb, 255))
        else:
            draw.text((x, y), line, font=font, fill=(*base_rgb, 245))

    shadow_img = shadow_img.filter(ImageFilter.GaussianBlur(radius=4))
    combined = Image.alpha_composite(shadow_img, img)
    rgba = np.array(combined, dtype=np.uint8)
    # Convert RGBA -> BGRA
    bgra = cv2.cvtColor(rgba, cv2.COLOR_RGBA2BGRA)
    return bgra


def render_caption_rgba(
    text: str,
    canvas_w: int,
    style: StyleProfile,
) -> Optional[np.ndarray]:
    """Pre-renders a clean editorial lower-third caption cue as BGRA."""
    text = (text or "").strip()
    if not text:
        return None

    font_size = max(24, int(canvas_w * 0.044))
    font = load_bold_condensed_font(font_size) if style.name in ("movie_edit", "horror_edit") else load_serif_italic_font(font_size)
    display_text = text.upper() if style.name in ("movie_edit", "horror_edit") else text
    max_w = int(canvas_w * 0.84)

    tmp = Image.new("RGBA", (canvas_w, 320), (0, 0, 0, 0))
    tdraw = ImageDraw.Draw(tmp)
    lines = _wrap_text(display_text, font, max_w, tdraw)[:3]
    if not lines:
        return None

    line_h = int(font_size * 1.24)
    pad = 24
    out_h = len(lines) * line_h + pad * 2
    img = Image.new("RGBA", (canvas_w, out_h), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (canvas_w, out_h), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    sdraw = ImageDraw.Draw(shadow)

    for idx, line in enumerate(lines):
        bbox = draw.textbbox((0, 0), line, font=font)
        tw = bbox[2] - bbox[0]
        x = (canvas_w - tw) // 2
        y = pad + idx * line_h
        sdraw.text((x, y + 3), line, font=font, fill=(0, 0, 0, 220))
        draw.text(
            (x, y),
            line,
            font=font,
            fill=(248, 250, 252, 245),
            stroke_width=max(1, font_size // 26),
            stroke_fill=(8, 10, 12, 210),
        )

    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=5))
    combined = Image.alpha_composite(shadow, img)
    rgba = np.array(combined, dtype=np.uint8)
    return cv2.cvtColor(rgba, cv2.COLOR_RGBA2BGRA)


@dataclass
class TitleMatteAssets:
    mask_u8: np.ndarray          # (H, W) uint8 alpha mask (255 inside letters)
    rim_glow_u8: np.ndarray      # (H, W) uint8 glowing outer edge mask
    pivot_xy: Tuple[float, float]  # bright stroke pixel near center for zoom-through


def build_title_matte_assets(text: str, w: int, h: int) -> Optional[TitleMatteAssets]:
    """
    Pre-renders giant ultra-bold condensed typography as a real high-contrast
    alpha mask + outer contour rim glow + exact center stroke pivot so the
    zoom-through transition punches right through glowing letter footage!
    """
    cleaned = (text or "").strip().upper()
    if not cleaned:
        return None

    # Split into 1 or 2 stacked lines if long
    words = cleaned.split()
    if len(words) >= 2 and len(cleaned) > 10:
        mid = len(words) // 2
        lines = [" ".join(words[:mid]), " ".join(words[mid:])]
    else:
        lines = [cleaned]

    # Binary search largest font size where widest line fits in 88% of canvas width
    target_w = int(w * 0.88)
    lo, hi = 48, int(w * 0.52)
    best_size = lo
    probe_img = Image.new("L", (w, h), 0)
    probe_draw = ImageDraw.Draw(probe_img)

    while lo <= hi:
        mid_sz = (lo + hi) // 2
        f = load_bold_condensed_font(mid_sz)
        max_lw = 0
        for ln in lines:
            bb = probe_draw.textbbox((0, 0), ln, font=f, stroke_width=max(2, mid_sz // 36))
            max_lw = max(max_lw, bb[2] - bb[0])
        if max_lw <= target_w:
            best_size = mid_sz
            lo = mid_sz + 1
        else:
            hi = mid_sz - 1

    font = load_bold_condensed_font(best_size)
    stroke_w = max(1, best_size // 68)
    img = Image.new("L", (w, h), 0)
    draw = ImageDraw.Draw(img)

    bboxes = [draw.textbbox((0, 0), ln, font=font, stroke_width=stroke_w) for ln in lines]
    heights = [bb[3] - bb[1] for bb in bboxes]
    line_gap = int(best_size * 0.10)
    total_h = sum(heights) + line_gap * max(0, len(lines) - 1)

    cur_y = (h - total_h) // 2
    for ln, bb, lh in zip(lines, bboxes, heights):
        lw = bb[2] - bb[0]
        x = (w - lw) // 2 - bb[0]
        y = cur_y - bb[1]
        draw.text(
            (x, y),
            ln,
            font=font,
            fill=255,
            stroke_width=stroke_w,
            stroke_fill=255,
        )
        cur_y += lh + line_gap

    mask_u8 = np.array(img, dtype=np.uint8)

    # Outer contour rim glow (dilated - mask, then blurred softly)
    k_dil = max(5, (w // 180) | 1)
    kernel = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (k_dil, k_dil))
    dilated = cv2.dilate(mask_u8, kernel, iterations=1)
    edge = cv2.subtract(dilated, mask_u8)
    rim_glow = cv2.GaussianBlur(edge, (0, 0), sigmaX=max(3.0, w * 0.006))

    # Find bright solid interior pixel closest to image center for zoom-through pivot!
    erode_k = max(5, (w // 90) | 1)
    eroded = cv2.erode(mask_u8, np.ones((erode_k, erode_k), np.uint8), iterations=1)
    ys, xs = np.nonzero(eroded > 200)
    if len(xs) == 0:
        ys, xs = np.nonzero(mask_u8 > 200)
    if len(xs) > 0:
        cx0, cy0 = w * 0.5, h * 0.5
        d2 = (xs - cx0) ** 2 + (ys - cy0) ** 2
        best_i = int(np.argmin(d2))
        pivot_xy = (float(xs[best_i]), float(ys[best_i]))
    else:
        pivot_xy = (w * 0.5, h * 0.5)

    return TitleMatteAssets(mask_u8=mask_u8, rim_glow_u8=rim_glow, pivot_xy=pivot_xy)


def overlay_bgra(canvas: np.ndarray, layer_bgra: np.ndarray, x: int, y: int, opacity: float = 1.0) -> None:
    """In-place fast alpha compositing of a BGRA overlay onto BGR canvas."""
    if opacity <= 0.005 or layer_bgra is None:
        return
    ch, cw = canvas.shape[:2]
    lh, lw = layer_bgra.shape[:2]

    x0 = max(0, x)
    y0 = max(0, y)
    x1 = min(cw, x + lw)
    y1 = min(ch, y + lh)
    if x1 <= x0 or y1 <= y0:
        return

    lx0 = x0 - x
    ly0 = y0 - y
    lx1 = lx0 + (x1 - x0)
    ly1 = ly0 + (y1 - y0)

    sub_ov = layer_bgra[ly0:ly1, lx0:lx1]
    alpha = (sub_ov[:, :, 3:4].astype(np.float32) * (opacity / 255.0))
    roi = canvas[y0:y1, x0:x1].astype(np.float32)
    blended = roi * (1.0 - alpha) + sub_ov[:, :, :3].astype(np.float32) * alpha
    canvas[y0:y1, x0:x1] = np.clip(blended, 0, 255).astype(np.uint8)


# =============================================================================
# Fast Rolling Clip Frame Prefetcher (FFmpeg Trim-Decode + OpenCV Fallback)
# =============================================================================

@dataclass
class ClipBuffer:
    frames: List[np.ndarray]
    decode_fps: float
    source_in: float
    source_out: float
    width: int
    height: int

    def sample(self, local_progress: float, blend: bool = False) -> np.ndarray:
        """Samples a frame at normalized progress in [0, 1] with optional slow-mo blend."""
        n = len(self.frames)
        if n == 0:
            return np.zeros((self.height, self.width, 3), dtype=np.uint8)
        if n == 1:
            return self.frames[0]

        p = clamp(local_progress, 0.0, 1.0)
        idx_f = p * (n - 1)
        i0 = int(idx_f)
        if not blend or i0 >= n - 1:
            return self.frames[min(i0, n - 1)]
        frac = idx_f - i0
        if frac < 0.08:
            return self.frames[i0]
        if frac > 0.92:
            return self.frames[i0 + 1]
        return cv2.addWeighted(self.frames[i0], 1.0 - frac, self.frames[i0 + 1], frac, 0.0)


def _generate_fallback_frames(w: int, h: int, count: int = 8, seed: int = 0) -> List[np.ndarray]:
    """Stylized dark cinema light-leak fallback if a source media file is missing."""
    yy = np.linspace(0.0, 1.0, h, dtype=np.float32)[:, None]
    xx = np.linspace(0.0, 1.0, w, dtype=np.float32)[None, :]
    frames: List[np.ndarray] = []
    for k in range(max(1, count)):
        phase = seed * 1.7 + k * 0.45
        cx = 0.5 + 0.28 * math.sin(phase)
        cy = 0.45 + 0.22 * math.cos(phase * 0.8)
        glow = np.exp(-((xx - cx) ** 2 + (yy - cy) ** 2) * 5.5)
        b = np.clip(18.0 + 75.0 * glow, 0, 255).astype(np.uint8)
        g = np.clip(22.0 + 145.0 * glow, 0, 255).astype(np.uint8)
        r = np.clip(14.0 + 68.0 * glow, 0, 255).astype(np.uint8)
        frames.append(np.stack([b, g, r], axis=2))
    return frames


def _cover_crop_resize(img: np.ndarray, target_w: int, target_h: int) -> np.ndarray:
    ih, iw = img.shape[:2]
    if iw == target_w and ih == target_h:
        return img
    scale = max(target_w / max(iw, 1), target_h / max(ih, 1))
    nw = max(target_w, int(round(iw * scale)))
    nh = max(target_h, int(round(ih * scale)))
    resized = cv2.resize(img, (nw, nh), interpolation=cv2.INTER_AREA if scale < 1.0 else cv2.INTER_LINEAR)
    x0 = (nw - target_w) // 2
    y0 = (nh - target_h) // 2
    return resized[y0 : y0 + target_h, x0 : x0 + target_w].copy()


def decode_clip_window(
    path: str,
    media_type: str,
    source_in: float,
    source_out: float,
    target_w: int,
    target_h: int,
    decode_fps: float,
    seed: int = 0,
) -> ClipBuffer:
    """
    Fast pre-decode of ONLY the exact trimmed window [source_in, source_out]
    at (target_w, target_h). Uses FFmpeg fast keyframe seek (-ss before -i) with
    automatic OpenCV fallback and stylized placeholder fallback.
    """
    src_in = max(0.0, float(source_in))
    src_dur = max(0.18, float(source_out) - src_in)
    # Cap decoded window duration so a huge clip never blows RAM
    src_dur = min(src_dur, 12.0)

    norm_path = os.path.normpath(path) if path else ""
    if not norm_path or not os.path.isfile(norm_path) or media_type == "placeholder":
        return ClipBuffer(
            frames=_generate_fallback_frames(target_w, target_h, count=12, seed=seed),
            decode_fps=decode_fps,
            source_in=src_in,
            source_out=src_in + src_dur,
            width=target_w,
            height=target_h,
        )

    ext = os.path.splitext(norm_path)[1].lower()
    if media_type == "image" or ext in (".png", ".jpg", ".jpeg", ".webp", ".bmp"):
        img = cv2.imread(norm_path, cv2.IMREAD_COLOR)
        if img is not None:
            return ClipBuffer(
                frames=[_cover_crop_resize(img, target_w, target_h)],
                decode_fps=decode_fps,
                source_in=0.0,
                source_out=src_dur,
                width=target_w,
                height=target_h,
            )

    # Primary fast path: FFmpeg subprocess trim + scale/crop directly to raw BGR24
    vf = (
        f"scale={target_w}:{target_h}:force_original_aspect_ratio=increase,"
        f"crop={target_w}:{target_h}"
    )
    cmd = [
        "ffmpeg",
        "-hide_banner",
        "-loglevel",
        "error",
        "-threads",
        "2",
        "-ss",
        f"{src_in:.4f}",
        "-t",
        f"{src_dur + 0.06:.4f}",
        "-i",
        norm_path,
        "-an",
        "-sn",
        "-vf",
        vf,
        "-r",
        f"{decode_fps:.3f}",
        "-fps_mode",
        "cfr",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgr24",
        "pipe:1",
    ]
    frame_bytes = target_w * target_h * 3
    frames: List[np.ndarray] = []
    try:
        proc = subprocess.run(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=45,
            check=False,
        )
        raw = proc.stdout
        if raw and len(raw) >= frame_bytes:
            n_frames = len(raw) // frame_bytes
            arr = np.frombuffer(raw[: n_frames * frame_bytes], dtype=np.uint8)
            arr = arr.reshape((n_frames, target_h, target_w, 3))
            # Copy slices or views backed by bytes object (immutable read-only buffer is fine!)
            frames = [arr[i] for i in range(n_frames)]
    except Exception:
        frames = []

    # Fallback path: OpenCV VideoCapture
    if not frames:
        cap = cv2.VideoCapture(norm_path)
        if cap.isOpened():
            cap.set(cv2.CAP_PROP_POS_MSEC, src_in * 1000.0)
            src_fps = cap.get(cv2.CAP_PROP_FPS) or 30.0
            step = max(1, int(round(src_fps / max(decode_fps, 1.0))))
            max_reads = int(math.ceil((src_dur + 0.1) * src_fps)) + 2
            idx = 0
            while idx < max_reads and len(frames) < int(src_dur * decode_fps) + 6:
                ok, fr = cap.read()
                if not ok:
                    break
                if idx % step == 0:
                    frames.append(_cover_crop_resize(fr, target_w, target_h))
                idx += 1
            cap.release()

    if not frames:
        frames = _generate_fallback_frames(target_w, target_h, count=12, seed=seed)

    return ClipBuffer(
        frames=frames,
        decode_fps=decode_fps,
        source_in=src_in,
        source_out=src_in + src_dur,
        width=target_w,
        height=target_h,
    )


@dataclass
class PrefetchJob:
    key: str
    path: str
    media_type: str
    source_in: float
    source_out: float
    width: int
    height: int
    decode_fps: float
    first_t: float
    last_t: float
    seed: int


class RollingClipCache:
    """
    Parallel background prefetcher with automatic eviction of finished clips so
    1080x1920@60fps edits stay fast AND low-memory (<400MB).
    """

    def __init__(self, jobs: List[PrefetchJob], max_workers: int = 3, lookahead_sec: float = 4.5) -> None:
        self.jobs: Dict[str, PrefetchJob] = {j.key: j for j in jobs}
        self.sorted_jobs = sorted(jobs, key=lambda j: j.first_t)
        self.lookahead_sec = lookahead_sec
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=max_workers)
        self.futures: Dict[str, concurrent.futures.Future[ClipBuffer]] = {}
        self.ready: Dict[str, ClipBuffer] = {}
        self.evicted: set[str] = set()

    def prime(self, t: float) -> None:
        """Submits upcoming clip decodes within [t, t + lookahead_sec] and evicts old ones."""
        # Submit upcoming jobs
        for job in self.sorted_jobs:
            if job.key in self.ready or job.key in self.futures or job.key in self.evicted:
                continue
            if job.first_t <= t + self.lookahead_sec and job.last_t >= t - 0.25:
                self.futures[job.key] = self.pool.submit(
                    decode_clip_window,
                    job.path,
                    job.media_type,
                    job.source_in,
                    job.source_out,
                    job.width,
                    job.height,
                    job.decode_fps,
                    job.seed,
                )

        # Evict buffers no longer needed
        to_drop = [k for k in list(self.ready.keys()) if self.jobs[k].last_t < t - 0.35]
        for k in to_drop:
            del self.ready[k]
            self.evicted.add(k)

    def get(self, key: str) -> ClipBuffer:
        if key in self.ready:
            return self.ready[key]
        if key not in self.futures:
            job = self.jobs[key]
            self.futures[key] = self.pool.submit(
                decode_clip_window,
                job.path,
                job.media_type,
                job.source_in,
                job.source_out,
                job.width,
                job.height,
                job.decode_fps,
                job.seed,
            )
        buf = self.futures.pop(key).result()
        self.ready[key] = buf
        return buf

    def close(self) -> None:
        self.ready.clear()
        self.futures.clear()
        self.pool.shutdown(wait=False, cancel_futures=True)


# =============================================================================
# Timeline Helpers (Motion Keyframes, Clip Lookup, Beat Impacts)
# =============================================================================

def _interp_scalar_kf(kfs: List[Dict[str, Any]], t: float, default: float) -> float:
    if not kfs:
        return default
    if t <= kfs[0].get("time_sec", 0.0):
        return float(kfs[0].get("value", default))
    if t >= kfs[-1].get("time_sec", 0.0):
        return float(kfs[-1].get("value", default))
    for i in range(len(kfs) - 1):
        t0 = float(kfs[i].get("time_sec", 0.0))
        t1 = float(kfs[i + 1].get("time_sec", t0))
        if t0 <= t <= t1:
            u = (t - t0) / max(t1 - t0, 1e-6)
            u = ease_in_out_cubic(u)
            v0 = float(kfs[i].get("value", default))
            v1 = float(kfs[i + 1].get("value", default))
            return v0 + (v1 - v0) * u
    return default


def _interp_pos_kf(kfs: List[Dict[str, Any]], t: float, dx: float, dy: float) -> Tuple[float, float]:
    if not kfs:
        return dx, dy
    if t <= kfs[0].get("time_sec", 0.0):
        return float(kfs[0].get("x", dx)), float(kfs[0].get("y", dy))
    if t >= kfs[-1].get("time_sec", 0.0):
        return float(kfs[-1].get("x", dx)), float(kfs[-1].get("y", dy))
    for i in range(len(kfs) - 1):
        t0 = float(kfs[i].get("time_sec", 0.0))
        t1 = float(kfs[i + 1].get("time_sec", t0))
        if t0 <= t <= t1:
            u = ease_in_out_cubic((t - t0) / max(t1 - t0, 1e-6))
            x0, y0 = float(kfs[i].get("x", dx)), float(kfs[i].get("y", dy))
            x1, y1 = float(kfs[i + 1].get("x", dx)), float(kfs[i + 1].get("y", dy))
            return x0 + (x1 - x0) * u, y0 + (y1 - y0) * u
    return dx, dy


def eval_clip_motion(clip: Dict[str, Any], local_t: float) -> Tuple[float, float, float, float]:
    """Returns (scale_factor, offset_x_norm, offset_y_norm, rotation_deg)."""
    motion = clip.get("motion")
    if not motion:
        return 1.0, 0.0, 0.0, 0.0
    base_scale = float(motion.get("scale", 100.0))
    scale_pct = _interp_scalar_kf(motion.get("scale_keyframes") or [], local_t, base_scale)
    cx = float(motion.get("center_x", 0.0))
    cy = float(motion.get("center_y", 0.0))
    cx, cy = _interp_pos_kf(motion.get("position_keyframes") or [], local_t, cx, cy)
    rot = float(motion.get("rotation", 0.0))
    return clamp(scale_pct / 100.0, 0.25, 3.0), cx, cy, rot


def is_speed_ramp_clip(clip: Dict[str, Any], clip_idx: int, beat_drop_sec: float, triptych_end: float) -> bool:
    """Determines whether a clip gets a true nonlinear Bezier velocity speed ramp."""
    dur = float(clip["end_sec"]) - float(clip["start_sec"])
    if dur < 0.42:
        return False
    tag_blob = " ".join(
        str(clip.get(k) or "") for k in ("name", "label", "notes")
    ).lower()
    if any(tok in tag_blob for tok in ("speed_ramp", "velocity", "high_energy", "punch_in", "climax", "hero")):
        return True
    if abs(float(clip.get("speed", 1.0)) - 1.0) > 0.08:
        return True
    # Post-drop clips after triptych get rhythmic velocity ramps automatically
    if float(clip["start_sec"]) >= triptych_end - 0.05 and dur >= 0.55:
        return True
    return False


def warp_frame_combined(
    frame: np.ndarray,
    scale: float,
    tx_px: float,
    ty_px: float,
    rot_deg: float = 0.0,
) -> np.ndarray:
    """
    Single-pass affine transform combining motion keyframes + spring zoom bounce
    + impact camera shake with BORDER_REFLECT_101 (zero black edges!).
    """
    if (
        abs(scale - 1.0) < 1e-4
        and abs(tx_px) < 0.2
        and abs(ty_px) < 0.2
        and abs(rot_deg) < 0.02
    ):
        return frame
    h, w = frame.shape[:2]
    M = cv2.getRotationMatrix2D((w * 0.5, h * 0.5), rot_deg, scale)
    M[0, 2] += tx_px
    M[1, 2] += ty_px
    return cv2.warpAffine(
        frame,
        M,
        (w, h),
        flags=cv2.INTER_LINEAR,
        borderMode=cv2.BORDER_REFLECT_101,
    )


# =============================================================================
# Audio Probing & FFmpeg Multi-Track Audio + SFX Filter Graph Builder
# =============================================================================

def _probe_has_audio(path: str) -> bool:
    if not path or not os.path.isfile(path):
        return False
    try:
        proc = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_type",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                path,
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=8,
            check=False,
        )
        return b"audio" in proc.stdout.lower()
    except Exception:
        return False


def build_ffmpeg_audio_args(
    timeline: Dict[str, Any],
    assets_by_id: Dict[str, Dict[str, Any]],
    sfx_cues: List[Dict[str, Any]],
    total_dur: float,
) -> Tuple[List[str], Optional[str], bool]:
    """
    Constructs deduplicated FFmpeg audio inputs and a clean filter_complex graph
    mixing A1 (and any extra audio tracks) + all sfx_cues via adelay + volume + amix.
    Returns (extra_input_args, filter_complex_str, has_audio).
    """
    @dataclass
    class AudioEvent:
        path: str
        start_sec: float
        src_in: Optional[float]
        src_out: Optional[float]
        volume_db: float
        role: str  # "music" | "dialogue" | "sfx"
        lowpass_hz: float = 0.0

    events: List[AudioEvent] = []
    audio_probe_cache: Dict[str, bool] = {}

    def valid_audio_file(p: str) -> bool:
        np_ = os.path.normpath(p) if p else ""
        if not np_ or not os.path.isfile(np_):
            return False
        if np_ not in audio_probe_cache:
            audio_probe_cache[np_] = _probe_has_audio(np_)
        return audio_probe_cache[np_]

    # 1. Timeline audio tracks (A1 music + A3 dialogue)
    for track in timeline.get("audio_tracks") or []:
        tname = str(track.get("name") or "").lower()
        for clip in track.get("clips") or []:
            asset = assets_by_id.get(clip.get("asset_id", ""))
            if not asset:
                continue
            p = os.path.normpath(asset.get("path", ""))
            if not valid_audio_file(p):
                continue
            s_start = max(0.0, float(clip.get("start_sec", 0.0)))
            if s_start >= total_dur:
                continue
            src_in = max(0.0, float(clip.get("source_in_sec", 0.0)))
            src_out = float(clip.get("source_out_sec", 0.0))
            clip_len = max(0.05, float(clip.get("end_sec", total_dur)) - s_start)
            if src_out <= src_in + 0.02:
                src_out = src_in + clip_len
            vol_db = float(clip.get("volume_db") if clip.get("volume_db") is not None else 0.0)
            cname = str(clip.get("name") or "").lower()
            clabel = str(clip.get("label") or "").lower()
            cid = str(clip.get("id") or "").lower()
            is_dlg = "dialogue" in tname or "dialogue" in cname or "dialogue" in clabel or cid.startswith("a3-")
            lp_m = re.search(r"lowpass (\d+)", clabel)
            events.append(AudioEvent(p, s_start, src_in, src_out, vol_db, role=("dialogue" if is_dlg else "music"),
                                     lowpass_hz=float(lp_m.group(1)) if lp_m else 0.0))

    # 2. Auto-SFX cues from spec.json
    for cue in sfx_cues or []:
        p = os.path.normpath(str(cue.get("path") or ""))
        if not valid_audio_file(p):
            continue
        start_sec = max(0.0, float(cue.get("start_sec", 0.0)))
        if start_sec >= total_dur:
            continue
        vol_db = float(cue.get("volume_db") if cue.get("volume_db") is not None else -3.0)
        events.append(AudioEvent(p, start_sec, None, None, vol_db, role="sfx"))

    if not events:
        return [], None, False

    # Deduplicate unique input file paths and use asplit when reused
    path_to_input_idx: Dict[str, int] = {}
    path_use_counts: Dict[str, int] = {}
    unique_paths: List[str] = []
    for ev in events:
        if ev.path not in path_to_input_idx:
            path_to_input_idx[ev.path] = len(unique_paths) + 1  # input 0 is rawvideo pipe
            unique_paths.append(ev.path)
            path_use_counts[ev.path] = 0
        path_use_counts[ev.path] += 1

    input_args: List[str] = []
    for p in unique_paths:
        input_args.extend(["-i", p])

    filter_parts: List[str] = []
    path_split_cursor: Dict[str, int] = {p: 0 for p in unique_paths}

    # Emit asplit nodes for files referenced more than once
    for p in unique_paths:
        cnt = path_use_counts[p]
        in_idx = path_to_input_idx[p]
        if cnt > 1:
            outs = "".join(f"[in_{in_idx}_{k}]" for k in range(cnt))
            filter_parts.append(f"[{in_idx}:a]asplit={cnt}{outs}")

    music_labels: List[str] = []
    dlg_labels: List[str] = []
    sfx_labels: List[str] = []
    dlg_windows: List[Tuple[float, float]] = []
    for idx, ev in enumerate(events):
        in_idx = path_to_input_idx[ev.path]
        if path_use_counts[ev.path] > 1:
            sub = path_split_cursor[ev.path]
            path_split_cursor[ev.path] += 1
            src_label = f"[in_{in_idx}_{sub}]"
        else:
            src_label = f"[{in_idx}:a]"

        chain: List[str] = []
        if ev.src_in is not None and ev.src_out is not None:
            chain.append(f"atrim=start={ev.src_in:.4f}:end={ev.src_out:.4f}")
        chain.append("asetpts=PTS-STARTPTS")
        chain.append("aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo")
        if ev.role == "dialogue":
            # Crisp viral-edit vocal presence: roll off rumble, boost 2.8kHz intelligibility, compress tightly
            chain.append("highpass=f=85")
            chain.append("equalizer=f=2800:width_type=o:width=1.4:g=2.5")
            chain.append("acompressor=threshold=-16dB:ratio=3.0:attack=8:release=110:makeup=2.2")
            win_len = (ev.src_out - ev.src_in) if (ev.src_in is not None and ev.src_out is not None) else 4.0
            dlg_windows.append((max(0.0, ev.start_sec - 0.10), min(total_dur, ev.start_sec + win_len + 0.08)))
        if ev.lowpass_hz > 40:
            # muffled "under water" music under the hook line, opens up on the build
            chain.append(f"lowpass=f={ev.lowpass_hz:.0f}:p=2")
        if abs(ev.volume_db) > 0.05:
            chain.append(f"volume={ev.volume_db:.2f}dB")
        delay_ms = int(round(ev.start_sec * 1000.0))
        if delay_ms > 0:
            chain.append(f"adelay={delay_ms}|{delay_ms}")

        out_lbl = f"[m{idx}]"
        filter_parts.append(f"{src_label}{','.join(chain)}{out_lbl}")
        if ev.role == "music":
            music_labels.append(out_lbl)
        elif ev.role == "dialogue":
            dlg_labels.append(out_lbl)
        else:
            sfx_labels.append(out_lbl)

    final_mix_inputs: List[str] = []
    if music_labels and dlg_labels:
        if len(music_labels) == 1:
            mus_src = music_labels[0]
        else:
            filter_parts.append(
                f"{''.join(music_labels)}amix=inputs={len(music_labels)}:duration=longest:dropout_transition=0:normalize=0[mus_raw]"
            )
            mus_src = "[mus_raw]"
        # Smooth piecewise-linear ramped ducking (80ms attack / 250ms release — ZERO hard step click!)
        # combined with responsive sidechain compression so music breathes naturally around speech
        def _smooth_duck_term(st: float, en: float) -> str:
            atk = 0.08
            rel = 0.25
            s0 = max(0.0, st - atk)
            e1 = min(total_dur, en + rel)
            return (
                f"if(between(t,{s0:.3f},{st:.3f}),(t-{s0:.3f})/{atk:.3f},"
                f"if(between(t,{st:.3f},{en:.3f}),1,"
                f"if(between(t,{en:.3f},{e1:.3f}),({e1:.3f}-t)/{rel:.3f},0)))"
            )
        duck_sum = "+".join(_smooth_duck_term(st, en) for (st, en) in dlg_windows) or "0"
        # Maps smooth envelope [0..1] -> gain [1.0 .. 0.22] (~ -13.2 dB under dialogue, smooth ramp into drop!)
        filter_parts.append(
            f"{mus_src}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"volume='1.0-0.78*min(1.0,{duck_sum})':eval=frame[mus_pad]"
        )

        if len(dlg_labels) == 1:
            dlg_src = dlg_labels[0]
        else:
            filter_parts.append(
                f"{''.join(dlg_labels)}amix=inputs={len(dlg_labels)}:duration=longest:dropout_transition=0:normalize=0[dlg_raw]"
            )
            dlg_src = "[dlg_raw]"
        filter_parts.append(
            f"{dlg_src}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},asplit=2[dlg_sc][dlg_mix]"
        )
        # Responsive sidechain compression over ramped bed
        filter_parts.append(
            "[mus_pad][dlg_sc]sidechaincompress=threshold=0.03:ratio=8:attack=60:release=350:makeup=1.0[mus_ducked]"
        )
        final_mix_inputs.extend(["[mus_ducked]", "[dlg_mix]"])
        final_mix_inputs.extend(sfx_labels)
    else:
        final_mix_inputs = music_labels + dlg_labels + sfx_labels

    fade_dur = min(0.25, max(0.05, total_dur * 0.05))
    fade_st = max(0.0, total_dur - fade_dur)

    if len(final_mix_inputs) == 1:
        filter_parts.append(
            f"{final_mix_inputs[0]}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"afade=t=out:st={fade_st:.4f}:d={fade_dur:.4f}[aout]"
        )
    else:
        joined = "".join(final_mix_inputs)
        # Broadcast-grade -11 LUFS / <= -1.0 dBTP mastering (0.82 sample ceiling keeps AAC true-peak <= -1.0 dBTP)
        filter_parts.append(
            f"{joined}amix=inputs={len(final_mix_inputs)}:duration=longest:dropout_transition=0:normalize=0,"
            f"loudnorm=I=-11:TP=-1.5:LRA=8,alimiter=limit=0.78:attack=2:release=40:level=disabled,"
            f"apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"afade=t=out:st={fade_st:.4f}:d={fade_dur:.4f}[aout]"
        )

    return input_args, ";".join(filter_parts), True


# =============================================================================
# Act Compositors: Floating Cinema Frame, Track Matte, 3-Panel Triptych
# =============================================================================

def render_floating_cinema_frame(
    src_frame: np.ndarray,
    w: int,
    h: int,
    progress: float,
    style: StyleProfile,
    hook_bgra: Optional[np.ndarray],
    t_sec: float,
    act1_dur: float,
) -> np.ndarray:
    """
    Feature 1: Opening Floating Cinema Frame on matte jet-black #090A0C with
    soft halation backlight, subtle 1px-2px silver/emerald RGBA rim border,
    smooth expansion toward full-frame as the beat drop approaches, and
    editorial serif italic hook typography with fade + upward settle.
    """
    # Matte jet-black #090A0C (BGR = 12, 10, 9)
    canvas = np.empty((h, w, 3), dtype=np.uint8)
    canvas[:, :, 0] = 12
    canvas[:, :, 1] = 10
    canvas[:, :, 2] = 9

    # Smoothly expand floating window from crisp 4:3/16:10 -> near full-frame
    p_ease = ease_in_out_cubic(progress)
    # Late push accelerates gently in the final 30% of Act 1
    p_push = smoothstep(0.62, 1.0, progress)

    win_w = int(round(w * (0.78 + 0.16 * p_ease + 0.05 * p_push)))
    # Aspect transitions smoothly from cinema ~16:10 (0.66) -> taller ~4:5 (1.12)
    aspect_h_over_w = 0.66 + 0.24 * p_ease + 0.22 * p_push
    win_h = min(int(h * 0.86), int(round(win_w * aspect_h_over_w)))
    win_w = min(w - 8, max(64, win_w))
    win_h = max(64, win_h)

    cx = w // 2
    # Slightly above center early so editorial hook sits cleanly underneath
    cy = int(round(h * (0.45 + 0.05 * p_ease)))
    x0 = clamp(cx - win_w // 2, 4, w - win_w - 4)
    y0 = clamp(cy - win_h // 2, 4, h - win_h - 4)
    x0, y0 = int(x0), int(y0)
    x1, y1 = x0 + win_w, y0 + win_h

    # Soft halation backlight behind the cinema frame (computed at 1/8 res -> fast!)
    sw, sh = max(32, w // 8), max(32, h // 8)
    bl = np.zeros((sh, sw, 3), dtype=np.uint8)
    bx0, by0 = max(1, x0 // 8), max(1, y0 // 8)
    bx1, by1 = min(sw - 1, x1 // 8), min(sh - 1, y1 // 8)
    cv2.rectangle(bl, (bx0, by0), (bx1, by1), style.backlight_bgr, thickness=-1)
    bl = cv2.GaussianBlur(bl, (0, 0), sigmaX=max(6.0, sw * 0.12), sigmaY=max(6.0, sh * 0.09))
    bl_full = cv2.resize(bl, (w, h), interpolation=cv2.INTER_LINEAR)
    bl_strength = style.backlight_strength * (0.82 + 0.35 * p_ease)
    canvas = cv2.addWeighted(canvas, 1.0, bl_full, bl_strength, 0.0)

    # Crop & gentle internal push-in zoom inside the cinema window
    inner_zoom = 1.0 + 0.09 * progress
    sh_s, sw_s = src_frame.shape[:2]
    # Cover-crop src_frame to (win_w, win_h) with internal zoom
    scale_cover = max(win_w / max(sw_s, 1), win_h / max(sh_s, 1)) * inner_zoom
    crop_w = min(sw_s, max(16, int(round(win_w / scale_cover))))
    crop_h = min(sh_s, max(16, int(round(win_h / scale_cover))))
    sx0 = (sw_s - crop_w) // 2
    sy0 = (sh_s - crop_h) // 2
    sub = src_frame[sy0 : sy0 + crop_h, sx0 : sx0 + crop_w]
    win_img = cv2.resize(sub, (win_w, win_h), interpolation=cv2.INTER_LINEAR)

    # Subtle internal dark rim shadow inside window edge
    canvas[y0:y1, x0:x1] = win_img

    # Crisp 1px-2px RGBA silver/emerald rim border around floating window
    rim_t = max(1, w // 540)
    rim_alpha = style.rim_alpha * (1.0 - 0.55 * p_push)
    if rim_alpha > 0.02:
        rim_col = np.array(style.rim_color_bgr, dtype=np.float32)
        for slice_roi in (
            canvas[y0 : y0 + rim_t, x0:x1],
            canvas[y1 - rim_t : y1, x0:x1],
            canvas[y0:y1, x0 : x0 + rim_t],
            canvas[y0:y1, x1 - rim_t : x1],
        ):
            blended = slice_roi.astype(np.float32) * (1.0 - rim_alpha) + rim_col * rim_alpha
            slice_roi[:] = np.clip(blended, 0, 255).astype(np.uint8)

    # Editorial serif italic hook typography below the floating frame
    if hook_bgra is not None and act1_dur > 0.35:
        fade_in = smoothstep(0.08, min(0.65, act1_dur * 0.32), t_sec)
        fade_out = 1.0 - smoothstep(max(0.0, act1_dur - 0.42), act1_dur - 0.04, t_sec)
        text_alpha = clamp(fade_in * fade_out, 0.0, 1.0)
        if text_alpha > 0.01:
            # Smooth upward settle (+22px -> 0px)
            settle_u = ease_out_cubic(clamp(t_sec / max(0.75, act1_dur * 0.35), 0.0, 1.0))
            settle_px = int(round((1.0 - settle_u) * (h * 0.016)))
            ty = min(h - hook_bgra.shape[0] - int(h * 0.06), y1 + int(h * 0.048) + settle_px)
            overlay_bgra(canvas, hook_bgra, 0, ty, opacity=text_alpha)

    return canvas


def render_track_matte_reveal(
    src_frame: np.ndarray,
    matte: TitleMatteAssets,
    progress: float,
    style: StyleProfile,
) -> np.ndarray:
    """
    Feature 2: Footage-Inside-Text Track Matte Reveal on pure obsidian black.
    Live glowing high-action footage plays inside giant bold condensed letters
    while smoothly zooming 100% -> 260%+ ("zoom-through-text" slam into beat drop!).
    """
    h, w = src_frame.shape[:2]
    p = clamp(progress, 0.0, 1.0)

    # Phase 1 (0 -> 0.52): dramatic settle 0.94 -> 1.12
    # Phase 2 (0.52 -> 1.0): explosive zoom-through 1.12 -> 2.60 -> 4.60
    if p < 0.52:
        u1 = p / 0.52
        scale = 0.94 + 0.18 * ease_out_cubic(u1)
        pivot_blend = 0.0
    else:
        u2 = (p - 0.52) / 0.48
        # Hits 2.60x around u2=0.80 and punches through to ~4.6x on final frames
        scale = 1.12 + 1.48 * math.pow(u2, 2.3) + 2.0 * math.pow(max(0.0, (u2 - 0.65) / 0.35), 2.5)
        pivot_blend = smoothstep(0.0, 0.75, u2)

    cx = (w * 0.5) * (1.0 - pivot_blend) + matte.pivot_xy[0] * pivot_blend
    cy = (h * 0.5) * (1.0 - pivot_blend) + matte.pivot_xy[1] * pivot_blend

    M = cv2.getRotationMatrix2D((cx, cy), 0.0, scale)
    # Shift pivot slightly toward screen center during zoom-through
    M[0, 2] += (w * 0.5 - cx) * pivot_blend * 0.85
    M[1, 2] += (h * 0.5 - cy) * pivot_blend * 0.85

    warped_mask = cv2.warpAffine(
        matte.mask_u8, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_CONSTANT, borderValue=0
    )

    # Auto-lift footage exposure inside the letters so dark cinema scenes still glow vividly
    mean_luma = float(np.mean(src_frame[::8, ::8]))
    lift_alpha = min(2.35, max(1.28, 120.0 / max(mean_luma, 22.0)))
    footage = cv2.convertScaleAbs(src_frame, alpha=lift_alpha, beta=24)
    # Slight zoom on footage itself for 3D parallax inside the text
    footage = warp_frame_combined(footage, 1.04 + 0.18 * p, 0.0, 0.0)

    # Mask footage inside text on pure matte black (#050608)
    mask3 = cv2.cvtColor(warped_mask, cv2.COLOR_GRAY2BGR)
    out = cv2.multiply(footage, mask3, scale=1.0 / 255.0)

    # Add luminous contour rim glow around letter edges (fades out during final punch-through)
    rim_vis = (1.0 - smoothstep(0.70, 0.95, p)) * smoothstep(0.0, 0.16, p)
    if rim_vis > 0.02:
        warped_rim = cv2.warpAffine(
            matte.rim_glow_u8, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_CONSTANT, borderValue=0
        )
        rb, rg, rr = style.matte_rim_bgr
        rim_col = np.empty((h, w, 3), dtype=np.uint8)
        rim_col[:, :, 0] = cv2.convertScaleAbs(warped_rim, alpha=float(rb / 255.0 * rim_vis))
        rim_col[:, :, 1] = cv2.convertScaleAbs(warped_rim, alpha=float(rg / 255.0 * rim_vis))
        rim_col[:, :, 2] = cv2.convertScaleAbs(warped_rim, alpha=float(rr / 255.0 * rim_vis))
        out = cv2.add(out, rim_col)

    # On final 12% right before beat drop, blend background footage + pre-drop flash ramp
    punch_bg = smoothstep(0.84, 1.0, p)
    if punch_bg > 0.01:
        out = cv2.addWeighted(out, 1.0 - punch_bg * 0.75, footage, punch_bg * 0.75, punch_bg * 45.0)

    return out


def render_triptych_collage(
    panel_frames: List[np.ndarray],
    w: int,
    h: int,
    t_sec: float,
    panel_entry_times: List[float],
    triptych_start: float,
    triptych_dur: float,
    style: StyleProfile,
    whip_h_kernel: np.ndarray,
) -> np.ndarray:
    """
    Feature 3: 3-Panel Vertical Triptych Split-Screen Collage (@editmotion.id style!).
    3 sleek stacked horizontal cinema panels separated by crisp 3px-4px dark
    borders + 1px hairline accent, sliding in sequentially Left -> Right -> Left
    on 3 consecutive beats with cubic ease-out (t^3), whip-blur slide entry,
    and individual subtle zoom motion inside each panel!
    """
    canvas = np.empty((h, w, 3), dtype=np.uint8)
    canvas[:, :, 0] = 9
    canvas[:, :, 1] = 10
    canvas[:, :, 2] = 12

    border_px = max(3, int(round(h * 0.0028)))  # crisp ~4px-5px obsidian separator
    usable_h = h - border_px * 4
    panel_h = usable_h // 3
    y_starts = [
        border_px,
        border_px * 2 + panel_h,
        border_px * 3 + panel_h * 2,
    ]
    panel_heights = [
        panel_h,
        panel_h,
        h - border_px - y_starts[2],
    ]

    # Subtle ambient dark blurred backdrop from panel 0 before panels 1 & 2 arrive
    if len(panel_frames) > 0 and t_sec < panel_entry_times[-1] + 0.18:
        bg_small = cv2.resize(panel_frames[0], (max(32, w // 12), max(32, h // 12)), interpolation=cv2.INTER_AREA)
        bg_blur = cv2.GaussianBlur(bg_small, (0, 0), sigmaX=4.0)
        bg_full = cv2.resize(bg_blur, (w, h), interpolation=cv2.INTER_LINEAR)
        canvas = cv2.addWeighted(canvas, 0.78, bg_full, 0.22, 0.0)

    directions = [-1, 1, -1]  # Left -> Right -> Left staggered slam
    slide_dur = 0.24
    rim_col = np.array(style.rim_color_bgr, dtype=np.float32)

    for idx in range(3):
        entry_t = panel_entry_times[idx]
        if t_sec < entry_t - 0.002:
            continue

        dt = t_sec - entry_t
        slide_u = clamp(dt / slide_dur, 0.0, 1.0)
        eased = ease_out_cubic(slide_u)
        offset_x = int(round((1.0 - eased) * w * directions[idx]))

        ph = panel_heights[idx]
        py0 = y_starts[idx]
        py1 = py0 + ph

        src = panel_frames[idx]
        # Individual subtle zoom-in + opposite micro-drift inside each panel
        panel_age = clamp(dt / max(triptych_dur, 0.5), 0.0, 1.0)
        zoom = 1.04 + 0.11 * panel_age + (0.04 if idx == 1 else 0.0)
        pan_x = (panel_age - 0.5) * (w * 0.025) * (-directions[idx])

        # Cover-fit src into (w, ph) with zoom & pan
        sh_s, sw_s = src.shape[:2]
        if sw_s != w or sh_s != ph:
            panel_img = _cover_crop_resize(src, w, ph)
        else:
            panel_img = src
        panel_img = warp_frame_combined(panel_img, zoom, pan_x, 0.0)

        # Whip-blur + crisp entrance flash during the slide-in!
        if slide_u < 0.78:
            blur_strength = (1.0 - slide_u / 0.78)
            if blur_strength > 0.25:
                blurred = cv2.filter2D(panel_img, -1, whip_h_kernel)
                panel_img = cv2.addWeighted(panel_img, 1.0 - blur_strength * 0.75, blurred, blur_strength * 0.75, 0.0)
            flash_b = int(52 * (1.0 - slide_u) ** 2)
            if flash_b > 2:
                panel_img = cv2.add(panel_img, (flash_b, flash_b, flash_b, 0))

        # Place sliding panel horizontally into canvas[py0:py1, :]
        if offset_x == 0:
            canvas[py0:py1, 0:w] = panel_img
        elif offset_x > 0:
            vis = w - offset_x
            if vis > 0:
                canvas[py0:py1, offset_x:w] = panel_img[:, 0:vis]
        else:
            vis = w + offset_x
            if vis > 0:
                canvas[py0:py1, 0:vis] = panel_img[:, -offset_x:w]

        # Crisp 1px top/bottom hairline rim on settled panels
        if slide_u > 0.3:
            ha = 0.28 * slide_u
            for edge_roi in (canvas[py0 : py0 + 1, :], canvas[py1 - 1 : py1, :]):
                edge_roi[:] = np.clip(
                    edge_roi.astype(np.float32) * (1.0 - ha) + rim_col * ha, 0, 255
                ).astype(np.uint8)

    # Re-stamp crisp 3px dark obsidian dividers so seams stay razor-sharp
    for sep_y in (0, y_starts[1] - border_px, y_starts[2] - border_px, h - border_px):
        y_a = max(0, sep_y)
        y_b = min(h, sep_y + border_px)
        canvas[y_a:y_b, :, 0] = 9
        canvas[y_a:y_b, :, 1] = 10
        canvas[y_a:y_b, :, 2] = 12

    return canvas


# =============================================================================
# Main Compositor Engine
# =============================================================================

@dataclass
class ImpactEvent:
    time_sec: float
    strength: float       # 0.35 (beat pulse), 0.72 (beat cut), 1.0 (mega beat drop)
    is_cut: bool = True
    whip_dir: str = "h"
    strobe: bool = False


def _pick_triptych_beats(beat_drop_sec: float, beats: List[float], triptych_end: float) -> List[float]:
    """Selects 3 consecutive beat timestamps starting at beat_drop_sec for the 3-panel reveal."""
    b0 = beat_drop_sec
    cands = [b for b in sorted(beats) if b > b0 + 0.22 and b < triptych_end - 0.45]
    if len(cands) >= 2:
        b1 = cands[0]
        # Ensure b2 is at least 0.22s after b1
        b2_list = [b for b in cands[1:] if b >= b1 + 0.22]
        b2 = b2_list[0] if b2_list else min(b1 + 0.42, triptych_end - 0.5)
        return [b0, b1, b2]
    step = min(0.45, max(0.28, (triptych_end - b0) * 0.22))
    return [b0, b0 + step, b0 + step * 2.0]


def _pick_distinct_clip_indices(v1_clips: List[Dict[str, Any]], anchor_idx: int, count: int) -> List[int]:
    """Picks `count` clip indices preferring distinct assets & non-identical clips."""
    n = len(v1_clips)
    if n == 0:
        return []
    chosen: List[int] = [anchor_idx % n]
    used_assets = {v1_clips[chosen[0]].get("asset_id")}

    # First pass: prefer clips after anchor with distinct assets
    for offset in range(1, n):
        idx = (anchor_idx + offset) % n
        if idx in chosen:
            continue
        aid = v1_clips[idx].get("asset_id")
        if aid not in used_assets:
            chosen.append(idx)
            used_assets.add(aid)
            if len(chosen) >= count:
                return chosen

    # Second pass: any distinct clip index
    for offset in range(1, n):
        idx = (anchor_idx + offset) % n
        if idx not in chosen:
            chosen.append(idx)
            if len(chosen) >= count:
                return chosen

    while len(chosen) < count:
        chosen.append(chosen[-1])
    return chosen


def _find_clip_at(clips: List[Dict[str, Any]], t: float) -> Tuple[int, Optional[Dict[str, Any]]]:
    for i, c in enumerate(clips):
        if float(c["start_sec"]) <= t < float(c["end_sec"]):
            return i, c
    if clips:
        if t < float(clips[0]["start_sec"]):
            return 0, clips[0]
        return len(clips) - 1, clips[-1]
    return -1, None


def render_vfx_composition(spec_path: str, output_path: str) -> None:
    t_wall_start = time.perf_counter()

    with open(spec_path, "r", encoding="utf-8") as f:
        spec = json.load(f)

    timeline = spec.get("timeline") or {}
    style_preset = str(spec.get("style_preset") or "movie_edit")
    style = get_style_profile(style_preset)

    fast_preview = bool(spec.get("fast_preview", False))
    req_w = int(spec.get("width") or timeline.get("width") or 1080)
    req_h = int(spec.get("height") or timeline.get("height") or 1920)
    fps = float(spec.get("fps") or timeline.get("fps") or 60.0)
    fps = clamp(fps, 15.0, 120.0)

    if fast_preview and (req_w > 720 or req_h > 1280):
        scale_down = min(720.0 / req_w, 1280.0 / req_h)
        w = int(round(req_w * scale_down))
        h = int(round(req_h * scale_down))
    else:
        w, h = req_w, req_h
    w = max(128, w - (w % 2))
    h = max(128, h - (h % 2))

    # Assets map
    assets_by_id: Dict[str, Dict[str, Any]] = {
        a["id"]: a for a in (timeline.get("assets") or []) if "id" in a
    }

    # Video tracks
    video_tracks = timeline.get("video_tracks") or []
    v1_track = video_tracks[0] if len(video_tracks) > 0 else {"clips": [], "transitions": []}
    v1_clips = sorted(v1_track.get("clips") or [], key=lambda c: float(c.get("start_sec", 0.0)))
    v1_transitions = v1_track.get("transitions") or []
    v2_clips = sorted(
        (video_tracks[1].get("clips") or []) if len(video_tracks) > 1 else [],
        key=lambda c: float(c.get("start_sec", 0.0)),
    )

    # Duration
    total_dur = float(timeline.get("duration_sec") or 0.0)
    if v1_clips:
        max_end = max(float(c.get("end_sec", 0.0)) for c in v1_clips)
        if total_dur <= 0.1:
            total_dur = max_end
        else:
            total_dur = min(max(total_dur, 0.5), max(max_end, total_dur))
    if total_dur <= 0.1:
        total_dur = 5.0

    # Beats & Beat Drop timing
    beats_sec = sorted(float(b) for b in (spec.get("beats_sec") or []) if 0.0 <= float(b) <= total_dur)
    if not beats_sec:
        # Extract from timeline markers if any
        for mk in timeline.get("markers") or []:
            if "beat" in str(mk.get("name", "")).lower():
                beats_sec.append(float(mk.get("time_sec", 0.0)))
        beats_sec.sort()

    raw_drop = spec.get("beat_drop_sec")
    if raw_drop is None:
        beat_drop_sec = clamp(total_dur * 0.27, 1.8, min(6.5, total_dur * 0.55))
    else:
        beat_drop_sec = float(raw_drop)
    beat_drop_sec = clamp(beat_drop_sec, 0.0, max(0.0, total_dur - 1.2))

    # Act boundaries
    title_matte_text = spec.get("title_matte_text")
    if title_matte_text is None:
        # Derive a punchy default from timeline name
        raw_name = str(timeline.get("name") or "LANTERNS").replace("_", " ").strip()
        title_matte_text = raw_name.split()[0].upper() if raw_name else "CUT"
    title_matte_text = str(title_matte_text).strip()

    subtitle_hook = str(spec.get("subtitle_hook") or "").strip()
    if not subtitle_hook and (timeline.get("captions") or []):
        first_cap = timeline["captions"][0]
        if float(first_cap.get("start_sec", 99.0)) < beat_drop_sec:
            subtitle_hook = str(first_cap.get("text") or "").strip()

    # Act 1: Floating Cinema Frame [0, matte_start)
    # Act 1.5: Track Matte Reveal [matte_start, beat_drop_sec) (~1.1s)
    # Act 2A: 3-Panel Triptych [beat_drop_sec, triptych_end) (~2.4s)
    # Act 2B+: Full-frame Velocity Ramps + Double-Exposure + Beat-Hit Stack
    use_matte = bool(title_matte_text) and beat_drop_sec >= 0.85
    matte_dur = min(1.12, max(0.65, beat_drop_sec * 0.34)) if use_matte else 0.0
    matte_start = max(0.0, beat_drop_sec - matte_dur) if use_matte else beat_drop_sec
    use_floating_intro = matte_start >= 0.65

    rem_after_drop = total_dur - beat_drop_sec
    use_triptych = rem_after_drop >= 1.6 and len(v1_clips) >= 1
    triptych_dur = min(2.40, max(1.40, rem_after_drop * 0.35)) if use_triptych else 0.0
    # Snap triptych_end to nearest strong beat or clip boundary within +-0.22s for razor rhythm
    triptych_end = beat_drop_sec + triptych_dur
    if use_triptych:
        snap_cands = [float(c["start_sec"]) for c in v1_clips] + beats_sec
        best_snap = min(snap_cands, key=lambda x: abs(x - triptych_end), default=triptych_end)
        if abs(best_snap - triptych_end) <= 0.25 and best_snap > beat_drop_sec + 1.35:
            triptych_end = min(total_dur, best_snap)
            triptych_dur = triptych_end - beat_drop_sec

    panel_entry_times = _pick_triptych_beats(beat_drop_sec, beats_sec, triptych_end) if use_triptych else []

    # Pick 3 distinct V1 clips for the 3-panel triptych
    drop_clip_idx, _ = _find_clip_at(v1_clips, beat_drop_sec)
    triptych_clip_indices = _pick_distinct_clip_indices(v1_clips, max(0, drop_clip_idx), 3) if use_triptych else []

    # Pick high-action clip for track matte reveal (prefer clip right at/before beat drop)
    matte_clip_idx = max(0, drop_clip_idx) if v1_clips else -1

    # Assign secondary double-exposure ghost clips to alternating post-drop hero clips
    ghost_map: Dict[int, int] = {}
    if len(v1_clips) >= 2:
        post_counter = 0
        for idx, c in enumerate(v1_clips):
            if float(c["end_sec"]) <= triptych_end + 0.05:
                continue
            dur = float(c["end_sec"]) - float(c["start_sec"])
            if dur >= 0.45:
                if post_counter % 2 == 0:
                    # Pick a distinct secondary clip for screen-blended ghost layer
                    alt = _pick_distinct_clip_indices(v1_clips, idx, 2)[1]
                    if alt != idx:
                        ghost_map[idx] = alt
                post_counter += 1

    # -------------------------------------------------------------------------
    # Build Prefetch Jobs with Exact Lifetimes & Aspect-Optimal Decode Targets
    # -------------------------------------------------------------------------
    decode_fps = 24.0
    prefetch_jobs: Dict[str, PrefetchJob] = {}

    def register_job(
        key: str,
        clip: Dict[str, Any],
        target_w: int,
        target_h: int,
        first_t: float,
        last_t: float,
        seed: int,
        extra_src_offset: float = 0.0,
    ) -> None:
        if key in prefetch_jobs:
            j = prefetch_jobs[key]
            j.first_t = min(j.first_t, first_t)
            j.last_t = max(j.last_t, last_t)
            return
        asset = assets_by_id.get(clip.get("asset_id", ""), {})
        s_in = max(0.0, float(clip.get("source_in_sec", 0.0)) + extra_src_offset)
        s_out = float(clip.get("source_out_sec", s_in + max(0.5, float(clip["end_sec"]) - float(clip["start_sec"]))))
        if extra_src_offset > 0.0:
            s_out = s_in + max(0.8, s_out - float(clip.get("source_in_sec", 0.0)))
        a_dur = float(asset.get("duration_sec") or 0.0)
        if a_dur > 0.3 and s_in >= a_dur - 0.2:
            s_in = s_in % max(0.3, a_dur - 0.5)
            s_out = min(a_dur, s_in + max(0.5, float(clip["end_sec"]) - float(clip["start_sec"])))
        prefetch_jobs[key] = PrefetchJob(
            key=key,
            path=str(asset.get("path") or ""),
            media_type=str(asset.get("media_type") or "video"),
            source_in=s_in,
            source_out=max(s_in + 0.2, s_out),
            width=target_w,
            height=target_h,
            decode_fps=decode_fps,
            first_t=max(0.0, first_t),
            last_t=min(total_dur, last_t),
            seed=seed,
        )

    # Register V1 clips
    for idx, c in enumerate(v1_clips):
        c_st = float(c["start_sec"])
        c_en = float(c["end_sec"])
        register_job(f"v1_{idx}", c, w, h, c_st - 0.25, c_en + 0.25, seed=idx + 1)

        # For Act 1 floating cinema window clips, if source is landscape, decode a wider buffer
        # so 16:9 cinema footage keeps its widescreen composition inside the floating frame!
        if use_floating_intro and c_st < matte_start:
            asset = assets_by_id.get(c.get("asset_id", ""), {})
            aw = int(asset.get("width") or 0)
            ah = int(asset.get("height") or 0)
            if aw > ah and aw > 0:
                fw = w
                fh = max(64, int(round(w * 0.78)) & ~1)
                register_job(f"act1_{idx}", c, fw, fh, c_st, min(c_en, matte_start) + 0.1, seed=idx + 101)

    # Extend track matte clip lifetime
    if use_matte and matte_clip_idx >= 0:
        register_job(
            f"v1_{matte_clip_idx}",
            v1_clips[matte_clip_idx],
            w,
            h,
            matte_start - 0.1,
            beat_drop_sec + 0.1,
            seed=matte_clip_idx + 1,
        )

    # Register 3 Triptych panel clips at exact panel widescreen aspect (3x lighter RAM + full 16:9 framing!)
    if use_triptych and triptych_clip_indices:
        panel_h = max(64, ((h - 16) // 3) & ~1)
        seen_triptych_idx: Dict[int, int] = {}
        for p_i, c_idx in enumerate(triptych_clip_indices):
            occ = seen_triptych_idx.get(c_idx, 0)
            seen_triptych_idx[c_idx] = occ + 1
            register_job(
                f"trip_{p_i}",
                v1_clips[c_idx],
                w,
                panel_h,
                beat_drop_sec - 0.1,
                triptych_end + 0.15,
                seed=200 + p_i,
                extra_src_offset=occ * 0.65,
            )

    # Extend ghost clip lifetimes
    for host_idx, ghost_idx in ghost_map.items():
        hc = v1_clips[host_idx]
        register_job(
            f"v1_{ghost_idx}",
            v1_clips[ghost_idx],
            w,
            h,
            float(hc["start_sec"]) - 0.1,
            float(hc["end_sec"]) + 0.1,
            seed=ghost_idx + 1,
        )

    # Register V2 overlay clips
    for idx, c in enumerate(v2_clips):
        register_job(
            f"v2_{idx}",
            c,
            max(128, (w * 2 // 3) & ~1),
            max(128, (h * 2 // 3) & ~1),
            float(c["start_sec"]) - 0.1,
            float(c["end_sec"]) + 0.1,
            seed=400 + idx,
        )

    cache = RollingClipCache(list(prefetch_jobs.values()), max_workers=4, lookahead_sec=5.5)
    cache.prime(0.0)  # Start background decoding immediately while we build LUTs/masks!

    # -------------------------------------------------------------------------
    # Precompute Static VFX Assets & Typography Layers
    # -------------------------------------------------------------------------
    vignette_u8 = build_vignette_mask(w, h, style.vignette_strength)
    grain_pos, grain_neg = build_grain_sheet(w, h, style.grain_strength)
    whip_kernels = build_whip_kernels(max(9, int(round(w * 0.024))))
    hook_bgra = render_editorial_hook_rgba(subtitle_hook, w, style) if (use_floating_intro and subtitle_hook) else None
    matte_assets = build_title_matte_assets(title_matte_text, w, h) if use_matte else None

    # Pre-render timeline captions (excluding opening hook window to avoid clutter)
    caption_layers: List[Tuple[float, float, np.ndarray]] = []
    for cap in timeline.get("captions") or []:
        c_st = float(cap.get("start_sec", 0.0))
        c_en = float(cap.get("end_sec", 0.0))
        c_txt = str(cap.get("text") or "").strip()
        if not c_txt or c_en <= c_st + 0.08:
            continue
        # Skip captions inside track matte reveal or identical to Act 1 hook
        if use_matte and c_st >= matte_start - 0.1 and c_en <= beat_drop_sec + 0.15:
            continue
        if use_floating_intro and c_st < matte_start and c_txt.lower() == subtitle_hook.lower():
            continue
        layer = render_caption_rgba(c_txt, w, style)
        if layer is not None:
            caption_layers.append((c_st, c_en, layer))

    # -------------------------------------------------------------------------
    # Build Beat-Hit Impact & Cut Seam Schedule
    # -------------------------------------------------------------------------
    impacts: List[ImpactEvent] = []
    cut_seams: List[Tuple[float, str]] = []  # (time_sec, whip_dir)
    whip_cycle = ["h", "v", "d1", "h", "d2"]

    # Mega impact at beat drop
    if beat_drop_sec > 0.05:
        impacts.append(ImpactEvent(beat_drop_sec, strength=1.0, is_cut=True, whip_dir="h", strobe=True))
        cut_seams.append((beat_drop_sec, "h"))

    # Triptych panel entrances (beat hits) & triptych exit slam
    if use_triptych:
        for p_i, et in enumerate(panel_entry_times[1:], start=1):
            impacts.append(ImpactEvent(et, strength=0.65, is_cut=False, whip_dir="h", strobe=style.strobe_horror))
        impacts.append(ImpactEvent(triptych_end, strength=0.92, is_cut=True, whip_dir="v", strobe=True))
        cut_seams.append((triptych_end, "v"))

    # Post-drop V1 cut boundaries
    for idx, c in enumerate(v1_clips):
        t_cut = float(c["start_sec"])
        if t_cut <= 0.1:
            continue
        if use_triptych and beat_drop_sec - 0.08 <= t_cut <= triptych_end + 0.08:
            continue
        if use_matte and matte_start - 0.05 <= t_cut <= beat_drop_sec + 0.05:
            continue
        wdir = whip_cycle[idx % len(whip_cycle)]
        if t_cut >= beat_drop_sec:
            # Check if aligned with a strong beat
            near_beat = any(abs(b - t_cut) <= 0.12 for b in beats_sec)
            strength = 0.80 if near_beat else 0.65
            impacts.append(ImpactEvent(t_cut, strength=strength, is_cut=True, whip_dir=wdir, strobe=style.strobe_horror))
            cut_seams.append((t_cut, wdir))

    # Mid-clip post-drop beat pulses (not already covered by a cut)
    for b in beats_sec:
        if b <= triptych_end + 0.25 or b >= total_dur - 0.15:
            continue
        if any(abs(ev.time_sec - b) < 0.22 for ev in impacts):
            continue
        impacts.append(ImpactEvent(b, strength=0.38, is_cut=False, whip_dir="h", strobe=False))

    # WhipFlash transitions from TimelineIR
    for tr in v1_transitions:
        if tr.get("kind") == "whip_flash":
            t_mid = 0.5 * (float(tr.get("start_sec", 0.0)) + float(tr.get("end_sec", 0.0)))
            impacts.append(ImpactEvent(t_mid, strength=0.90, is_cut=True, whip_dir="h", strobe=True))
            cut_seams.append((t_mid, "h"))

    impacts.sort(key=lambda e: e.time_sec)
    cut_seams.sort(key=lambda s: s[0])

    # Pre-index active transitions (CrossDissolve / DipToBlack)
    dissolves = [tr for tr in v1_transitions if tr.get("kind") == "cross_dissolve"]
    dips = [tr for tr in v1_transitions if tr.get("kind") == "dip_to_black"]

    # -------------------------------------------------------------------------
    # Launch FFmpeg Encoder Process (Raw BGR24 Video Pipe + Mixed Audio/SFX)
    # -------------------------------------------------------------------------
    out_dir = os.path.dirname(os.path.abspath(output_path))
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)

    audio_input_args, audio_filter, has_audio = build_ffmpeg_audio_args(
        timeline, assets_by_id, spec.get("sfx_cues") or [], total_dur
    )

    x264_preset = "veryfast" if fast_preview else "fast"
    x264_crf = "21" if fast_preview else "19"

    ffmpeg_cmd = [
        "ffmpeg",
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgr24",
        "-s",
        f"{w}x{h}",
        "-r",
        f"{fps:.4f}",
        "-i",
        "pipe:0",
    ]
    ffmpeg_cmd.extend(audio_input_args)
    if has_audio and audio_filter:
        ffmpeg_cmd.extend(["-filter_complex", audio_filter, "-map", "0:v", "-map", "[aout]"])
    else:
        ffmpeg_cmd.extend(["-map", "0:v"])

    ffmpeg_cmd.extend([
        "-c:v",
        "libx264",
        "-preset",
        x264_preset,
        "-crf",
        x264_crf,
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
    ])
    if has_audio:
        ffmpeg_cmd.extend(["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2"])
    ffmpeg_cmd.append(output_path)

    enc_proc = subprocess.Popen(
        ffmpeg_cmd,
        stdin=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )

    total_frames = max(1, int(round(total_dur * fps)))
    dt_frame = 1.0 / fps
    t_render_start = time.perf_counter()

    # -------------------------------------------------------------------------
    # Helper to sample a V1 clip with true Nonlinear Velocity Speed Ramp
    # -------------------------------------------------------------------------
    def sample_v1_clip(clip_idx: int, t_sec: float, use_act1_wide: bool = False) -> Tuple[np.ndarray, float]:
        clip = v1_clips[clip_idx]
        c_st = float(clip["start_sec"])
        c_en = float(clip["end_sec"])
        c_dur = max(0.05, c_en - c_st)
        u = clamp((t_sec - c_st) / c_dur, 0.0, 1.0)

        key = f"act1_{clip_idx}" if (use_act1_wide and f"act1_{clip_idx}" in prefetch_jobs) else f"v1_{clip_idx}"
        buf = cache.get(key)

        if is_speed_ramp_clip(clip, clip_idx, beat_drop_sec, triptych_end):
            s_prog, inst_vel = VELOCITY_RAMP.sample(u)
            frame = buf.sample(s_prog, blend=(inst_vel < 0.58))
            return frame, inst_vel
        else:
            speed = clamp(float(clip.get("speed", 1.0)), 0.15, 4.0)
            s_prog = (u * speed) % 1.0 if (u * speed) > 1.0 else (u * speed)
            return buf.sample(s_prog, blend=(speed < 0.75)), speed

    # Async zero-copy pipe writer so Python rendering & libx264 encoding overlap!
    write_q: "queue.Queue[Optional[np.ndarray]]" = queue.Queue(maxsize=12)
    writer_err: List[BaseException] = []

    def _pipe_writer() -> None:
        try:
            assert enc_proc.stdin is not None
            while True:
                item = write_q.get()
                if item is None:
                    break
                enc_proc.stdin.write(memoryview(item))
            enc_proc.stdin.close()
        except BaseException as exc:
            writer_err.append(exc)

    writer_thread = threading.Thread(target=_pipe_writer, daemon=True)
    writer_thread.start()

    # -------------------------------------------------------------------------
    # Frame-by-Frame 2026 Multi-Layer VFX Render Loop
    # -------------------------------------------------------------------------
    try:
        for f_idx in range(total_frames):
            if writer_err:
                raise writer_err[0]
            t = f_idx * dt_frame
            if f_idx % 12 == 0:
                cache.prime(t)

            # Determine active stage
            if use_floating_intro and t < matte_start:
                # -------------------------------------------------------------
                # ACT 1: Floating Cinema Frame + Editorial Hook Typography
                # -------------------------------------------------------------
                c_idx, clip = _find_clip_at(v1_clips, t)
                if clip is not None:
                    raw_src, _ = sample_v1_clip(c_idx, t, use_act1_wide=True)
                else:
                    raw_src = np.zeros((h, w, 3), dtype=np.uint8)
                p_act1 = clamp(t / max(matte_start, 0.01), 0.0, 1.0)
                frame = render_floating_cinema_frame(
                    raw_src, w, h, p_act1, style, hook_bgra, t, matte_start
                )
                # Subtle cinema fade-in on first 0.35s
                if t < 0.35:
                    fade_a = ease_out_cubic(t / 0.35)
                    frame = cv2.convertScaleAbs(frame, alpha=float(fade_a))

            elif use_matte and matte_assets is not None and matte_start <= t < beat_drop_sec:
                # -------------------------------------------------------------
                # ACT 1.5: Footage-Inside-Text Track Matte Zoom-Through Reveal
                # -------------------------------------------------------------
                p_matte = clamp((t - matte_start) / max(matte_dur, 0.01), 0.0, 1.0)
                if matte_clip_idx >= 0:
                    buf = cache.get(f"v1_{matte_clip_idx}")
                    src_f = buf.sample(p_matte * 0.85, blend=False)
                else:
                    src_f = np.zeros((h, w, 3), dtype=np.uint8)
                frame = render_track_matte_reveal(src_f, matte_assets, p_matte, style)

            elif use_triptych and beat_drop_sec <= t < triptych_end:
                # -------------------------------------------------------------
                # ACT 2A: 3-Panel Vertical Triptych Split-Screen Collage
                # -------------------------------------------------------------
                p_trip = clamp((t - beat_drop_sec) / max(triptych_dur, 0.01), 0.0, 1.0)
                p_frames = [
                    cache.get(f"trip_{p_i}").sample(p_trip, blend=False)
                    for p_i in range(3)
                ]
                frame = render_triptych_collage(
                    p_frames,
                    w,
                    h,
                    t,
                    panel_entry_times,
                    beat_drop_sec,
                    triptych_dur,
                    style,
                    whip_kernels["h"],
                )

            else:
                # -------------------------------------------------------------
                # ACT 2B & 3: Full-Frame Nonlinear Velocity + Multi-Layer Edit
                # -------------------------------------------------------------
                c_idx, clip = _find_clip_at(v1_clips, t)
                if clip is not None:
                    frame, inst_vel = sample_v1_clip(c_idx, t, use_act1_wide=False)
                    local_t = max(0.0, t - float(clip["start_sec"]))
                    m_scale, m_cx, m_cy, m_rot = eval_clip_motion(clip, local_t)
                else:
                    frame = np.zeros((h, w, 3), dtype=np.uint8)
                    inst_vel = 1.0
                    m_scale, m_cx, m_cy, m_rot = 1.0, 0.0, 0.0, 0.0

                # Cross-Dissolve transition handling
                for tr in dissolves:
                    tr_s = float(tr["start_sec"])
                    tr_e = float(tr["end_sec"])
                    if tr_s <= t <= tr_e and tr_e > tr_s and c_idx >= 0:
                        mid = 0.5 * (tr_s + tr_e)
                        other_idx = (c_idx + 1) if t < mid else (c_idx - 1)
                        if 0 <= other_idx < len(v1_clips):
                            other_f, _ = sample_v1_clip(other_idx, t, use_act1_wide=False)
                            u_d = clamp((t - tr_s) / (tr_e - tr_s), 0.0, 1.0)
                            w_other = u_d if t < mid else (1.0 - u_d)
                            frame = cv2.addWeighted(frame, 1.0 - w_other, other_f, w_other, 0.0)
                        break

                # Double-Exposure Ghost Overlay (26% Screen Blend + slow drift)
                if c_idx in ghost_map:
                    g_idx = ghost_map[c_idx]
                    c_st = float(clip["start_sec"])
                    c_dur = max(0.1, float(clip["end_sec"]) - c_st)
                    u_c = clamp((t - c_st) / c_dur, 0.0, 1.0)
                    g_buf = cache.get(f"v1_{g_idx}")
                    g_frame = g_buf.sample(u_c * 0.9, blend=False)
                    # Slow cinematic drift + gentle zoom on ghost layer
                    g_drift_x = (u_c - 0.5) * (w * 0.055) * (1 if (c_idx % 2 == 0) else -1)
                    g_drift_y = (u_c - 0.5) * (h * 0.020)
                    g_frame = warp_frame_combined(g_frame, 1.08 + 0.06 * u_c, g_drift_x, g_drift_y)
                    # Smooth fade-in/out envelope peaking at 26% Screen blend
                    g_env = smoothstep(0.0, 0.16, u_c) * (1.0 - smoothstep(0.82, 1.0, u_c))
                    frame = screen_blend_uint8(frame, g_frame, 0.26 * g_env)

                # Explicit V2 track overlay clips (PiP / Accents from TimelineIR)
                for v2_i, v2c in enumerate(v2_clips):
                    v2_st = float(v2c["start_sec"])
                    v2_en = float(v2c["end_sec"])
                    if v2_st <= t < v2_en:
                        v2_dur = max(0.05, v2_en - v2_st)
                        v2_u = clamp((t - v2_st) / v2_dur, 0.0, 1.0)
                        v2_buf = cache.get(f"v2_{v2_i}")
                        v2_img = v2_buf.sample(v2_u, blend=False)
                        v2_sc, v2_cx, v2_cy, _ = eval_clip_motion(v2c, t - v2_st)
                        pw = max(64, int(round(w * clamp(v2_sc, 0.22, 0.92))))
                        ph = max(64, int(round(h * clamp(v2_sc, 0.22, 0.92) * 0.62)))
                        pip = _cover_crop_resize(v2_img, pw, ph)
                        px = int(round(w * (0.5 + v2_cx) - pw * 0.5))
                        py = int(round(h * (0.5 + v2_cy) - ph * 0.5))
                        px = int(clamp(px, 8, w - pw - 8))
                        py = int(clamp(py, 8, h - ph - 8))
                        v2_op = clamp(float(v2c.get("opacity") or 100.0) / 100.0, 0.0, 1.0)
                        # Soft envelope on PiP entrance/exit
                        v2_env = smoothstep(0.0, 0.12, v2_u) * (1.0 - smoothstep(0.86, 1.0, v2_u))
                        alpha = v2_op * v2_env
                        if alpha > 0.02:
                            roi = frame[py : py + ph, px : px + pw]
                            frame[py : py + ph, px : px + pw] = cv2.addWeighted(roi, 1.0 - alpha, pip, alpha, 0.0)
                            # Crisp 1px border around PiP
                            cv2.rectangle(frame, (px, py), (px + pw - 1, py + ph - 1), style.rim_color_bgr, 1)

                # Apply clip motion + beat-hit impact camera shake + spring zoom bounce in ONE affine pass!
                shake_x = 0.0
                shake_y = 0.0
                bounce_scale = 1.0

                for ev in impacts:
                    dt_ev = t - ev.time_sec
                    if 0.0 <= dt_ev < 0.26:
                        # Damped sinusoidal X/Y micro-shake (+-14px scaled to width & strength)
                        amp = (w / 1080.0) * 14.0 * ev.strength * math.exp(-15.0 * dt_ev)
                        shake_x += amp * math.sin(dt_ev * 92.0 + ev.time_sec * 13.0)
                        shake_y += amp * 0.85 * math.cos(dt_ev * 78.0 + ev.time_sec * 7.0)
                        # Spring zoom bounce: 122% -> 100% smoothly damped
                        sp = 0.22 * ev.strength * math.exp(-13.5 * dt_ev) * abs(math.cos(dt_ev * 16.0))
                        bounce_scale = max(bounce_scale, 1.0 + sp)

                # Subtle velocity punch zoom when speed ramp whips fast (>1.7x)
                if inst_vel > 1.7:
                    bounce_scale *= 1.0 + min(0.04, (inst_vel - 1.7) * 0.04)

                total_scale = m_scale * bounce_scale
                total_tx = m_cx * w + shake_x
                total_ty = m_cy * h + shake_y
                frame = warp_frame_combined(frame, total_scale, total_tx, total_ty, m_rot)

            # -----------------------------------------------------------------
            # Global Post-Drop Beat-Hit FX Stack (applies cleanly to Triptych & Full-Frame)
            # -----------------------------------------------------------------
            if t >= beat_drop_sec - 0.035:
                # Apply beat-drop shake/bounce on triptych entrance too (Act 2A)
                if use_triptych and beat_drop_sec <= t < triptych_end:
                    shake_x, shake_y, b_sc = 0.0, 0.0, 1.0
                    for ev in impacts:
                        dt_ev = t - ev.time_sec
                        if 0.0 <= dt_ev < 0.20:
                            amp = (w / 1080.0) * 11.0 * ev.strength * math.exp(-18.0 * dt_ev)
                            shake_x += amp * math.sin(dt_ev * 95.0)
                            shake_y += amp * 0.7 * math.cos(dt_ev * 82.0)
                            b_sc = max(b_sc, 1.0 + 0.14 * ev.strength * math.exp(-16.0 * dt_ev))
                    if b_sc > 1.001 or abs(shake_x) > 0.3:
                        frame = warp_frame_combined(frame, b_sc, shake_x, shake_y)

                # 1. Directional Whip-Blur Seam (4 frames across high-energy cut seams)
                seam_window = 2.2 * dt_frame
                for s_t, s_dir in cut_seams:
                    dist = abs(t - s_t)
                    if dist <= seam_window:
                        u_w = 1.0 - (dist / seam_window)
                        kern = whip_kernels.get(s_dir, whip_kernels["h"])
                        blurred = cv2.filter2D(frame, -1, kern)
                        frame = cv2.addWeighted(frame, 1.0 - u_w * 0.85, blurred, u_w * 0.85, 0.0)
                        break

                # 2. RGB Chromatic Aberration Split (6-frame smooth decay on beat-drop & peak cuts)
                ca_window = 6.5 * dt_frame
                ca_shift = 0
                for ev in impacts:
                    dt_ev = t - ev.time_sec
                    if 0.0 <= dt_ev <= ca_window and ev.strength >= 0.55:
                        decay = (1.0 - dt_ev / ca_window) ** 1.6
                        px = int(round((w / 1080.0) * 12.5 * ev.strength * decay))
                        if px > ca_shift:
                            ca_shift = px
                if ca_shift > 0:
                    frame = apply_chromatic_aberration(frame, ca_shift)

                # 3. Exposure Flash Hit (5-frame crisp additive bloom + horror strobe)
                flash_window = 5.2 * dt_frame
                flash_amt = 0.0
                for ev in impacts:
                    dt_ev = t - ev.time_sec
                    if 0.0 <= dt_ev <= flash_window and (ev.strength >= 0.72 or (style.strobe_horror and ev.strobe)):
                        decay = (1.0 - dt_ev / flash_window) ** 1.9
                        # Horror strobe hits sharply on frame 0-1
                        mult = 1.25 if (style.strobe_horror and ev.strobe) else 0.78
                        flash_amt = max(flash_amt, ev.strength * decay * mult)
                if flash_amt > 0.02:
                    fb, fg, fr = style.flash_bgr
                    add_val = (
                        int(clamp(fb * flash_amt * 0.55, 0, 210)),
                        int(clamp(fg * flash_amt * 0.55, 0, 210)),
                        int(clamp(fr * flash_amt * 0.55, 0, 210)),
                        0,
                    )
                    frame = cv2.add(frame, add_val)

            # Dip-to-Black transitions (explicit TimelineIR or dark_psychology signature)
            for tr in dips:
                tr_s, tr_e = float(tr["start_sec"]), float(tr["end_sec"])
                if tr_s <= t <= tr_e and tr_e > tr_s:
                    u_dip = (t - tr_s) / (tr_e - tr_s)
                    dark = 1.0 - abs(u_dip - 0.5) * 2.0  # 1.0 at center
                    frame = cv2.convertScaleAbs(frame, alpha=float(clamp(1.0 - dark * 0.92, 0.08, 1.0)))
                    break

            if style.dip_to_black_cuts and t > triptych_end:
                for s_t, _ in cut_seams:
                    dist = abs(t - s_t)
                    if dist < 0.055:
                        dark = 1.0 - dist / 0.055
                        frame = cv2.convertScaleAbs(frame, alpha=float(clamp(1.0 - dark * 0.72, 0.28, 1.0)))
                        break

            # 4. Genre Color Grade + Halation Glow + 35mm Film Grain + Vignette
            frame = apply_genre_grade_and_finish(
                frame, style, vignette_u8, grain_pos, grain_neg, f_idx
            )

            # 5. Editorial Captions (safe lower zone, post-drop / non-cluttered)
            for c_st, c_en, cap_bgra in caption_layers:
                if c_st <= t <= c_en:
                    c_dur = max(0.1, c_en - c_st)
                    fade = smoothstep(0.0, min(0.14, c_dur * 0.25), t - c_st) * (
                        1.0 - smoothstep(max(0.0, c_dur - 0.14), c_dur, t - c_st)
                    )
                    cy = int(h * 0.77) - cap_bgra.shape[0] // 2
                    overlay_bgra(frame, cap_bgra, 0, cy, opacity=fade)
                    break

            # Clean final 0.30s fade-out to obsidian
            if t > total_dur - 0.30 and total_dur > 1.0:
                fade_end = clamp((total_dur - t) / 0.30, 0.0, 1.0)
                frame = cv2.convertScaleAbs(frame, alpha=float(fade_end))

            write_q.put(np.ascontiguousarray(frame))

        write_q.put(None)
        writer_thread.join()
        if writer_err:
            raise writer_err[0]
    except BrokenPipeError:
        stderr_out = enc_proc.stderr.read().decode("utf-8", errors="replace") if enc_proc.stderr else ""
        cache.close()
        raise RuntimeError(f"FFmpeg pipe closed unexpectedly:\n{stderr_out}")
    finally:
        cache.close()

    stderr_bytes = enc_proc.stderr.read() if enc_proc.stderr else b""
    ret = enc_proc.wait()
    if ret != 0:
        err_msg = stderr_bytes.decode("utf-8", errors="replace")
        raise RuntimeError(f"FFmpeg exited with code {ret}:\n{err_msg}")

    t_wall_end = time.perf_counter()
    total_sec = t_wall_end - t_wall_start
    render_sec = t_wall_end - t_render_start
    eff_fps = total_frames / max(render_sec, 1e-6)
    out_mb = os.path.getsize(output_path) / (1024 * 1024) if os.path.isfile(output_path) else 0.0
    print(
        f"[CutCraft VFX] Rendered {total_frames} frames ({w}x{h} @ {fps:.0f}fps, "
        f"preset={style.name}, audio={'yes' if has_audio else 'no'}) -> {output_path} "
        f"({out_mb:.2f} MB) in {total_sec:.2f}s ({eff_fps:.1f} fps)",
        flush=True,
    )


def main() -> int:
    if len(sys.argv) < 3:
        print("Usage: python vfx_compositor.py <spec.json> <output.mp4>", file=sys.stderr)
        return 2
    spec_path = sys.argv[1]
    output_path = sys.argv[2]
    render_vfx_composition(spec_path, output_path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
