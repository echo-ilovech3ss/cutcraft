"""
motion_fx.py: deterministic, offline-safe renderers for the 18 viral motion-tracked edit effects.

All functions operate on uint8 BGR numpy frames (H, W, 3) and return a uint8 BGR frame of the same shape.
Progress `p` is normalized to [0.0, 1.0] across each effect's duration.
"""
from __future__ import annotations

import math
import os
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

import grade_ops
import overlay_layers

_FONT_DIR = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "assets", "fonts"))
_FACE_CASCADE: Optional[cv2.CascadeClassifier] = None
_FACE_CASCADE_TRIED = False


def _clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else hi if x > hi else x


def _ease_out_cubic(t: float) -> float:
    t = _clamp(t, 0.0, 1.0)
    return 1.0 - (1.0 - t) ** 3


def _hex_rgb(color: str, default: Tuple[int, int, int] = (255, 255, 255)) -> Tuple[int, int, int]:
    b, g, r = grade_ops.parse_hex_bgr(color, (default[2], default[1], default[0]))
    return (r, g, b)


def _hex_bgr(color: str, default: Tuple[int, int, int] = (255, 255, 255)) -> Tuple[int, int, int]:
    return grade_ops.parse_hex_bgr(color, default)


def _load_font(size: int, italic: bool = False) -> ImageFont.ImageFont:
    names = ("Montserrat-BlackItalic.ttf", "Montserrat-ExtraBold.ttf") if italic else ("Montserrat-ExtraBold.ttf", "Montserrat-Bold.ttf")
    for fn in names:
        p = os.path.join(_FONT_DIR, fn)
        if os.path.isfile(p):
            try:
                return ImageFont.truetype(p, max(10, size))
            except Exception:
                continue
    return ImageFont.load_default()


def _get_face_cascade() -> Optional[cv2.CascadeClassifier]:
    global _FACE_CASCADE, _FACE_CASCADE_TRIED
    if not _FACE_CASCADE_TRIED:
        _FACE_CASCADE_TRIED = True
        try:
            xml = os.path.join(cv2.data.haarcascades, "haarcascade_frontalface_default.xml")
            if os.path.isfile(xml):
                c = cv2.CascadeClassifier(xml)
                if not c.empty():
                    _FACE_CASCADE = c
        except Exception:
            _FACE_CASCADE = None
    return _FACE_CASCADE


def extract_subject_mask(frame: np.ndarray) -> np.ndarray:
    """Fast, offline-safe foreground subject mask in float32 [0.0, 1.0], shape (H, W).

    Uses border-color contrast + center-weighted saliency with morphological cleanup so it works
    deterministically on portrait 9:16 video without external model downloads.
    """
    H, W = frame.shape[:2]
    sw, sh = max(32, min(160, W // 4)), max(32, min(284, H // 4))
    small = cv2.resize(frame, (sw, sh), interpolation=cv2.INTER_AREA)
    lab = cv2.cvtColor(small, cv2.COLOR_BGR2LAB).astype(np.float32)

    # Estimate background color from frame border pixels
    border = np.concatenate([lab[0, :], lab[-1, :], lab[:, 0], lab[:, -1]], axis=0)
    bg_med = np.median(border, axis=0)
    dist = np.linalg.norm(lab - bg_med[None, None, :], axis=2)
    d_max = float(np.percentile(dist, 98)) + 1e-4
    sal = np.clip(dist / d_max, 0.0, 1.0)

    # Center-lower portrait prior (subjects in vertical reels sit near center/lower-center)
    yy, xx = np.mgrid[0:sh, 0:sw].astype(np.float32)
    prior = np.exp(-(((xx / sw - 0.5) / 0.36) ** 2 + ((yy / sh - 0.56) / 0.42) ** 2))

    # Boost detected face/torso region if Haar cascade finds a face
    casc = _get_face_cascade()
    if casc is not None:
        gray = cv2.cvtColor(small, cv2.COLOR_BGR2GRAY)
        faces = casc.detectMultiScale(gray, scaleFactor=1.15, minNeighbors=3, minSize=(max(12, sw // 10), max(12, sw // 10)))
        if len(faces) > 0:
            fx, fy, fw, fh = max(faces, key=lambda r: r[2] * r[3])
            cx, cy = fx + fw * 0.5, fy + fh * 0.5
            face_prior = np.exp(-(((xx - cx) / (fw * 0.9)) ** 2 + ((yy - cy) / (fh * 0.9)) ** 2))
            torso_prior = np.exp(-(((xx - cx) / (fw * 1.6)) ** 2 + ((yy - (cy + fh * 1.4)) / (fh * 1.8)) ** 2))
            prior = np.maximum(prior, np.maximum(face_prior, torso_prior))

    score = sal * 0.65 + prior * 0.35
    thresh = float(np.clip(np.percentile(score, 62), 0.25, 0.75))
    mask = (score >= thresh).astype(np.uint8) * 255
    k = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (5, 5))
    mask = cv2.morphologyEx(mask, cv2.MORPH_CLOSE, k)
    mask = cv2.morphologyEx(mask, cv2.MORPH_OPEN, k)
    mask_f = cv2.GaussianBlur(mask.astype(np.float32) / 255.0, (0, 0), 1.8)
    return cv2.resize(mask_f, (W, H), interpolation=cv2.INTER_LINEAR)


def detect_subject_anchor(frame: np.ndarray) -> Tuple[float, float, float]:
    """Returns (cx, cy, scale_px) for motion-tracked doodles (face center or salient upper-center)."""
    H, W = frame.shape[:2]
    casc = _get_face_cascade()
    if casc is not None:
        sw = max(64, min(240, W // 3))
        sh = max(64, int(H * (sw / max(1, W))))
        small = cv2.resize(frame, (sw, sh), interpolation=cv2.INTER_AREA)
        gray = cv2.cvtColor(small, cv2.COLOR_BGR2GRAY)
        faces = casc.detectMultiScale(gray, scaleFactor=1.15, minNeighbors=3, minSize=(max(16, sw // 10), max(16, sw // 10)))
        if len(faces) > 0:
            fx, fy, fw, fh = max(faces, key=lambda r: r[2] * r[3])
            sx, sy = W / sw, H / sh
            return (fx + fw * 0.5) * sx, (fy + fh * 0.5) * sy, fw * sx
    # Fallback: centroid of upper-middle high-contrast pixels
    gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
    y0, y1 = int(H * 0.15), int(H * 0.55)
    x0, x1 = int(W * 0.2), int(W * 0.8)
    roi = cv2.Sobel(gray[y0:y1, x0:x1], cv2.CV_32F, 1, 1, ksize=3)
    mag = np.abs(roi)
    s = float(mag.sum())
    if s > 1e-3:
        yy, xx = np.mgrid[0:mag.shape[0], 0:mag.shape[1]].astype(np.float32)
        cx = x0 + float((xx * mag).sum() / s)
        cy = y0 + float((yy * mag).sum() / s)
        return cx, cy, W * 0.22
    return W * 0.5, H * 0.35, W * 0.22


def _radial_zoom_blur(frame: np.ndarray, strength: float, samples: int = 6) -> np.ndarray:
    if strength <= 0.01:
        return frame
    h, w = frame.shape[:2]
    acc = frame.astype(np.float32)
    for i in range(1, samples):
        s = 1.0 + strength * 0.18 * (i / max(1, samples - 1))
        M = cv2.getRotationMatrix2D((w * 0.5, h * 0.5), 0.0, s)
        acc += cv2.warpAffine(frame, M, (w, h), borderMode=cv2.BORDER_REFLECT)
    return np.clip(acc / samples, 0, 255).astype(np.uint8)


def _render_text_rgba(
    text: str,
    W: int,
    size_px: int,
    fill_rgb: Tuple[int, int, int],
    stroke_px: int = 0,
    stroke_rgb: Tuple[int, int, int] = (0, 0, 0),
    hollow: bool = False,
    italic: bool = False,
) -> np.ndarray:
    font = _load_font(size_px, italic=italic)
    cleaned = " ".join(str(text or "").split()) or "EDIT"
    probe = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    tw = probe.textlength(cleaned, font=font)
    max_w = W * 0.92
    if tw > max_w and tw > 1:
        size_px = max(12, int(size_px * (max_w / tw)))
        font = _load_font(size_px, italic=italic)
        tw = probe.textlength(cleaned, font=font)
    bbox = font.getbbox(cleaned)
    th = max(size_px, bbox[3] - bbox[1])
    pad = max(8, stroke_px * 2 + size_px // 6)
    img = Image.new("RGBA", (int(tw) + pad * 2, int(th) + pad * 2), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    fill = (0, 0, 0, 0) if hollow else fill_rgb + (255,)
    draw.text((pad - bbox[0], pad - bbox[1]), cleaned, font=font, fill=fill, stroke_width=stroke_px, stroke_fill=stroke_rgb + (255,))
    return np.array(img, dtype=np.uint8)


def _blend_behind_subject(base: np.ndarray, overlay_bgr: np.ndarray, overlay_alpha: np.ndarray, subject_mask: np.ndarray) -> np.ndarray:
    """Composites overlay behind the foreground subject mask."""
    a = np.clip(overlay_alpha, 0.0, 1.0) * (1.0 - np.clip(subject_mask, 0.0, 1.0))
    a3 = a[..., None]
    out = base.astype(np.float32) * (1.0 - a3) + overlay_bgr.astype(np.float32) * a3
    return np.clip(out, 0, 255).astype(np.uint8)


# ---------------------------------------------------------------------- 18 effects

def fx_shape_layer_burst(frame: np.ndarray, p: float, count: int = 12, color: str = "#ff2a6d", alpha: float = 0.85, seed: float = 0.0) -> np.ndarray:
    """1. Explosive geometric/vector radial burst on beat hit."""
    p = _clamp(p, 0.0, 1.0)
    env = math.sin(math.pi * p) ** 0.7 * _clamp(alpha, 0.0, 1.0)
    if env <= 0.01:
        return frame
    H, W = frame.shape[:2]
    cx, cy = W // 2, H // 2
    bgr = _hex_bgr(color, (109, 42, 255))
    layer = np.zeros_like(frame)
    n = max(3, min(64, int(count)))
    max_r = math.hypot(W, H) * 0.52
    r_in = max_r * (0.08 + 0.55 * _ease_out_cubic(p))
    r_out = max_r * (0.20 + 0.80 * _ease_out_cubic(p))
    thick = max(2, int(W * 0.008 * (1.0 - 0.5 * p)))
    for i in range(n):
        ang = (2.0 * math.pi * i / n) + seed * 0.7
        x0, y0 = int(cx + r_in * math.cos(ang)), int(cy + r_in * math.sin(ang))
        x1, y1 = int(cx + r_out * math.cos(ang)), int(cy + r_out * math.sin(ang))
        cv2.line(layer, (x0, y0), (x1, y1), bgr, thick, cv2.LINE_AA)
        if i % 2 == 0:
            cv2.circle(layer, (x1, y1), max(3, thick + 2), bgr, -1, cv2.LINE_AA)
    cv2.circle(layer, (cx, cy), max(4, int(r_in * 0.9)), bgr, max(2, thick // 2), cv2.LINE_AA)
    return cv2.addWeighted(frame, 1.0, layer, env, 0)


def fx_text_behind_subject(frame: np.ndarray, p: float, text: str = "DROP", color: str = "#ffffff", size_frac: float = 0.16, y_frac: float = 0.42) -> np.ndarray:
    """2. Bold display text composited behind the foreground subject mask."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.12, 0.0, 1.0) * _clamp((1.0 - p) / 0.18, 0.0, 1.0)
    if op <= 0.01:
        return frame
    H, W = frame.shape[:2]
    size_px = max(16, int(H * _clamp(size_frac, 0.04, 0.35)))
    rgba = _render_text_rgba(text, W, size_px, _hex_rgb(color), stroke_px=max(2, size_px // 20))
    sh, sw = rgba.shape[:2]
    canvas = np.zeros((H, W, 3), dtype=np.uint8)
    alpha = np.zeros((H, W), dtype=np.float32)
    px = max(0, (W - sw) // 2)
    py = int(_clamp(y_frac, 0.05, 0.95) * H - sh * 0.5)
    x0, y0, x1, y1 = max(0, px), max(0, py), min(W, px + sw), min(H, py + sh)
    if x1 > x0 and y1 > y0:
        sub = rgba[y0 - py:y1 - py, x0 - px:x1 - px]
        canvas[y0:y1, x0:x1] = sub[..., 2::-1]
        alpha[y0:y1, x0:x1] = (sub[..., 3].astype(np.float32) / 255.0) * op
    mask = extract_subject_mask(frame)
    return _blend_behind_subject(frame, canvas, alpha, mask)


def fx_subtitle_captions(frame: np.ndarray, p: float, text: str = "", color: str = "#ffffff", bg_alpha: float = 0.55, y_frac: float = 0.86) -> np.ndarray:
    """3. Clean lyric/dialogue bottom captions."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.08, 0.0, 1.0) * _clamp((1.0 - p) / 0.12, 0.0, 1.0)
    return overlay_layers.render_subtitle_caption(frame, text, color=color, bg_alpha=bg_alpha, y_frac=y_frac, opacity=op)


def fx_shatter_particle_burst(frame: np.ndarray, p: float, count: int = 24, color: str = "#00f0ff", alpha: float = 0.9, seed: float = 0.0) -> np.ndarray:
    """4. Shattered geometric shards/particles exploding outward on impact."""
    p = _clamp(p, 0.0, 1.0)
    env = (1.0 - p) ** 0.7 * _clamp(alpha, 0.0, 1.0)
    if env <= 0.01:
        return frame
    H, W = frame.shape[:2]
    rng = np.random.default_rng(int(abs(seed) * 1000) + 42)
    n = max(4, min(120, int(count)))
    bgr = _hex_bgr(color, (255, 240, 0))
    layer = np.zeros_like(frame)
    cx, cy = W * 0.5, H * 0.5
    prog = _ease_out_cubic(p)
    for _ in range(n):
        ang = rng.uniform(0.0, 2.0 * math.pi)
        spd = rng.uniform(0.18, 0.68) * min(W, H)
        px = cx + math.cos(ang) * spd * prog
        py = cy + math.sin(ang) * spd * prog + 0.12 * H * (p * p)
        sz = rng.uniform(0.012, 0.036) * W * (1.0 - 0.35 * p)
        rot = rng.uniform(0.0, 2.0 * math.pi) + p * rng.uniform(-4.0, 4.0)
        pts = np.array(
            [[int(px + sz * math.cos(rot + k * 2.1)), int(py + sz * math.sin(rot + k * 2.1))] for k in range(3)],
            dtype=np.int32,
        )
        cv2.fillConvexPoly(layer, pts, bgr, cv2.LINE_AA)
    return cv2.addWeighted(frame, 1.0, layer, env, 0)


def fx_flash_zoom_blur(frame: np.ndarray, p: float, strength: float = 0.6, flash_alpha: float = 0.75) -> np.ndarray:
    """5. White flash + radial zoom blur transition."""
    p = _clamp(p, 0.0, 1.0)
    env = math.exp(-p * 3.0)
    out = _radial_zoom_blur(frame, _clamp(strength, 0.0, 1.0) * env, samples=6)
    fa = _clamp(flash_alpha, 0.0, 1.0) * env
    if fa > 0.01:
        f = out.astype(np.float32)
        out = np.clip(f + (255.0 - f) * fa, 0, 255).astype(np.uint8)
    return out


def fx_duotone_grade(frame: np.ndarray, p: float, shadow_color: str = "#09040a", highlight_color: str = "#ff1e6e", mix: float = 0.85) -> np.ndarray:
    """6. High-contrast 2-color stylised grade."""
    p = _clamp(p, 0.0, 1.0)
    env = _clamp(p / 0.1, 0.0, 1.0) * _clamp((1.0 - p) / 0.1, 0.0, 1.0)
    return grade_ops.apply_duotone(frame, shadow_color=shadow_color, highlight_color=highlight_color, mix=mix * env)


def fx_text_3d_extruded(
    frame: np.ndarray,
    p: float,
    text: str = "LEVEL UP",
    color: str = "#ffffff",
    extrude_color: str = "#ff1e6e",
    depth: float = 0.025,
    behind_subject: bool = True,
) -> np.ndarray:
    """7. 3D extruded/beveled perspective title text behind or over subject."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.12, 0.0, 1.0) * _clamp((1.0 - p) / 0.16, 0.0, 1.0)
    if op <= 0.01:
        return frame
    H, W = frame.shape[:2]
    size_px = max(18, int(H * 0.11))
    front = _render_text_rgba(text, W, size_px, _hex_rgb(color), stroke_px=max(2, size_px // 24), italic=True)
    back = _render_text_rgba(text, W, size_px, _hex_rgb(extrude_color), stroke_px=max(2, size_px // 24), italic=True)
    sh, sw = front.shape[:2]
    steps = max(3, min(20, int(_clamp(depth, 0.005, 0.08) * W * 0.5)))
    canvas = np.zeros((H, W, 3), dtype=np.uint8)
    alpha = np.zeros((H, W), dtype=np.float32)
    bx = max(0, (W - sw) // 2)
    by = int(H * 0.42 - sh * 0.5)
    for s in range(steps, 0, -1):
        px, py = bx + s, by + s
        x0, y0, x1, y1 = max(0, px), max(0, py), min(W, px + sw), min(H, py + sh)
        if x1 > x0 and y1 > y0:
            sub = back[y0 - py:y1 - py, x0 - px:x1 - px]
            a = (sub[..., 3].astype(np.float32) / 255.0) * op * 0.85
            canvas[y0:y1, x0:x1] = np.clip(canvas[y0:y1, x0:x1] * (1.0 - a[..., None]) + sub[..., 2::-1] * a[..., None], 0, 255).astype(np.uint8)
            alpha[y0:y1, x0:x1] = np.maximum(alpha[y0:y1, x0:x1], a)
    x0, y0, x1, y1 = max(0, bx), max(0, by), min(W, bx + sw), min(H, by + sh)
    if x1 > x0 and y1 > y0:
        sub = front[y0 - by:y1 - by, x0 - bx:x1 - bx]
        a = (sub[..., 3].astype(np.float32) / 255.0) * op
        canvas[y0:y1, x0:x1] = np.clip(canvas[y0:y1, x0:x1] * (1.0 - a[..., None]) + sub[..., 2::-1] * a[..., None], 0, 255).astype(np.uint8)
        alpha[y0:y1, x0:x1] = np.maximum(alpha[y0:y1, x0:x1], a)
    if behind_subject:
        return _blend_behind_subject(frame, canvas, alpha, extract_subject_mask(frame))
    a3 = alpha[..., None]
    return np.clip(frame.astype(np.float32) * (1.0 - a3) + canvas.astype(np.float32) * a3, 0, 255).astype(np.uint8)


def fx_graffiti_sticker_overlay(
    frame: np.ndarray,
    p: float,
    text: str = "RAW",
    color: str = "#ffe600",
    x_frac: float = 0.22,
    y_frac: float = 0.25,
    rot_deg: float = -12.0,
) -> np.ndarray:
    """8. Procedural street-graffiti tag / sticker decal composited over frame."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.1, 0.0, 1.0) * _clamp((1.0 - p) / 0.15, 0.0, 1.0)
    if op <= 0.01:
        return frame
    H, W = frame.shape[:2]
    size_px = max(18, int(W * 0.11))
    rgba = _render_text_rgba(text, W, size_px, _hex_rgb(color), stroke_px=max(4, size_px // 9), stroke_rgb=(15, 15, 18), italic=True)
    pil = Image.fromarray(rgba, mode="RGBA").rotate(float(rot_deg), expand=True, resample=Image.BICUBIC)
    sp = np.array(pil, dtype=np.uint8)
    out = frame.copy()
    px = int(_clamp(x_frac, 0.0, 1.0) * W - sp.shape[1] * 0.5)
    py = int(_clamp(y_frac, 0.0, 1.0) * H - sp.shape[0] * 0.5)
    overlay_layers.blend(out, sp, px, py, op)
    return out


def fx_directional_blur_whip(frame: np.ndarray, p: float, angle_deg: float = 0.0, strength: float = 0.06) -> np.ndarray:
    """9. High-speed directional motion-blur whip transition."""
    p = _clamp(p, 0.0, 1.0)
    env = math.sin(math.pi * p)
    klen = int(round(_clamp(strength, 0.01, 0.15) * frame.shape[1] * env)) | 1
    if klen < 3:
        return frame
    klen = min(klen, 51)
    k = np.zeros((klen, klen), dtype=np.float32)
    c = klen // 2
    rad = math.radians(float(angle_deg))
    for i in range(klen):
        u = i - c
        yy = int(round(c + u * math.sin(rad)))
        xx = int(round(c + u * math.cos(rad)))
        if 0 <= yy < klen and 0 <= xx < klen:
            k[yy, xx] = 1.0
    s = float(k.sum())
    if s > 0:
        k /= s
    return cv2.filter2D(frame, -1, k, borderType=cv2.BORDER_REFLECT)


def fx_camera_3d_flythrough(frame: np.ndarray, p: float, text: str = "ENTER", tilt_deg: float = 18.0, zoom_end: float = 2.0, color: str = "#ffffff") -> np.ndarray:
    """10. 3D perspective plane/typography camera fly-through via homography."""
    p = _clamp(p, 0.0, 1.0)
    H, W = frame.shape[:2]
    prog = _ease_out_cubic(p)
    z = 1.0 + (_clamp(zoom_end, 1.05, 3.5) - 1.0) * prog
    tilt = math.radians(_clamp(tilt_deg, -45.0, 45.0)) * (1.0 - 0.5 * prog)
    dx = math.sin(tilt) * W * 0.14
    src = np.float32([[0, 0], [W, 0], [W, H], [0, H]])
    dst = np.float32([
        [W * 0.5 - (W * 0.5 * z) + dx, H * 0.5 - (H * 0.5 * z)],
        [W * 0.5 + (W * 0.5 * z) - dx, H * 0.5 - (H * 0.5 * z)],
        [W * 0.5 + (W * 0.5 * z) + dx * 0.5, H * 0.5 + (H * 0.5 * z)],
        [W * 0.5 - (W * 0.5 * z) - dx * 0.5, H * 0.5 + (H * 0.5 * z)],
    ])
    M = cv2.getPerspectiveTransform(src, dst)
    out = cv2.warpPerspective(frame, M, (W, H), borderMode=cv2.BORDER_REFLECT)
    if text:
        op = _clamp(p / 0.15, 0.0, 1.0) * _clamp((1.0 - p) / 0.2, 0.0, 1.0)
        if op > 0.01:
            size_px = max(16, int(H * 0.09 * (0.85 + 0.5 * prog)))
            rgba = _render_text_rgba(text, W, size_px, _hex_rgb(color), stroke_px=max(2, size_px // 18))
            overlay_layers.blend(out, rgba, (W - rgba.shape[1]) // 2, (H - rgba.shape[0]) // 2, op)
    return out


def fx_light_streak_flare(frame: np.ndarray, p: float, color: str = "#00e5ff", angle_deg: float = -15.0, alpha: float = 0.85) -> np.ndarray:
    """11. Anamorphic neon light streak / flare sweep across frame."""
    p = _clamp(p, 0.0, 1.0)
    env = math.sin(math.pi * p) * _clamp(alpha, 0.0, 1.0)
    if env <= 0.01:
        return frame
    H, W = frame.shape[:2]
    bgr = _hex_bgr(color, (255, 229, 0))
    layer = np.zeros((H, W, 3), dtype=np.uint8)
    cy = int(H * (0.2 + 0.6 * p))
    cx = int(W * (0.1 + 0.8 * p))
    rad = math.radians(float(angle_deg))
    L = int(W * 0.9)
    dx, dy = int(math.cos(rad) * L), int(math.sin(rad) * L)
    cv2.line(layer, (cx - dx, cy - dy), (cx + dx, cy + dy), bgr, max(4, int(H * 0.018)), cv2.LINE_AA)
    cv2.line(layer, (cx - dx // 2, cy - dy // 2), (cx + dx // 2, cy + dy // 2), (255, 255, 255), max(2, int(H * 0.006)), cv2.LINE_AA)
    layer = cv2.GaussianBlur(layer, (0, 0), max(3.0, W * 0.02))
    return cv2.addWeighted(frame, 1.0, layer, env, 0)


def fx_zoom_blur_push(frame: np.ndarray, p: float, strength: float = 0.7, flash_alpha: float = 0.65) -> np.ndarray:
    """12. Aggressive radial zoom-blur push into bright flash."""
    p = _clamp(p, 0.0, 1.0)
    ramp = p * p
    out = _radial_zoom_blur(frame, _clamp(strength, 0.0, 1.0) * ramp, samples=7)
    fa = _clamp(flash_alpha, 0.0, 1.0) * (ramp ** 1.5)
    if fa > 0.01:
        f = out.astype(np.float32)
        out = np.clip(f + (255.0 - f) * fa, 0, 255).astype(np.uint8)
    return out


def fx_neon_write_on_stroke(frame: np.ndarray, p: float, color: str = "#39ff14", thickness: float = 0.012, pattern: str = "wave") -> np.ndarray:
    """13. Animated glowing neon stroke drawing onto screen over time."""
    p = _clamp(p, 0.0, 1.0)
    if p <= 0.01:
        return frame
    H, W = frame.shape[:2]
    bgr = _hex_bgr(color, (20, 255, 57))
    thick = max(2, int(_clamp(thickness, 0.003, 0.04) * W))
    n_pts = 48
    k = max(2, int(n_pts * p))
    pat = str(pattern or "wave").lower()
    pts = []
    for i in range(k):
        u = i / max(1, n_pts - 1)
        if pat == "circle":
            ang = u * 2.0 * math.pi
            x, y = W * (0.5 + 0.28 * math.cos(ang)), H * (0.48 + 0.18 * math.sin(ang))
        elif pat == "bolt":
            xs = [0.62, 0.38, 0.56, 0.34]
            ys = [0.22, 0.46, 0.50, 0.78]
            seg = min(2, int(u * 3))
            lu = u * 3 - seg
            x = W * (xs[seg] + (xs[seg + 1] - xs[seg]) * lu)
            y = H * (ys[seg] + (ys[seg + 1] - ys[seg]) * lu)
        elif pat == "slash":
            x, y = W * (0.15 + 0.70 * u), H * (0.72 - 0.44 * u)
        else:
            x, y = W * (0.12 + 0.76 * u), H * (0.5 + 0.12 * math.sin(u * 3.0 * math.pi))
        pts.append([int(x), int(y)])
    arr = np.array(pts, dtype=np.int32)
    glow_layer = np.zeros_like(frame)
    cv2.polylines(glow_layer, [arr], False, bgr, thick * 2, cv2.LINE_AA)
    glow_layer = cv2.GaussianBlur(glow_layer, (0, 0), max(3.0, thick * 1.5))
    core_layer = np.zeros_like(frame)
    cv2.polylines(core_layer, [arr], False, (255, 255, 255), max(1, thick // 2), cv2.LINE_AA)
    out = cv2.addWeighted(frame, 1.0, glow_layer, 0.95, 0)
    return cv2.addWeighted(out, 1.0, core_layer, 0.9, 0)


def fx_masked_text_glow_stroke(frame: np.ndarray, p: float, text: str = "VIBE", color: str = "#00f0ff", size_frac: float = 0.18, y_frac: float = 0.45) -> np.ndarray:
    """14. Hollow/outlined glowing typography masked behind the subject."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.12, 0.0, 1.0) * _clamp((1.0 - p) / 0.18, 0.0, 1.0)
    if op <= 0.01:
        return frame
    H, W = frame.shape[:2]
    size_px = max(18, int(H * _clamp(size_frac, 0.04, 0.35)))
    rgb = _hex_rgb(color, (0, 240, 255))
    rgba = _render_text_rgba(text, W, size_px, rgb, stroke_px=max(2, size_px // 18), stroke_rgb=rgb, hollow=True)
    pil_glow = Image.fromarray(rgba, mode="RGBA").filter(ImageFilter.GaussianBlur(radius=max(2, size_px // 14)))
    combined = np.array(Image.alpha_composite(pil_glow, Image.fromarray(rgba, mode="RGBA")), dtype=np.uint8)
    sh, sw = combined.shape[:2]
    canvas = np.zeros((H, W, 3), dtype=np.uint8)
    alpha = np.zeros((H, W), dtype=np.float32)
    px = max(0, (W - sw) // 2)
    py = int(_clamp(y_frac, 0.05, 0.95) * H - sh * 0.5)
    x0, y0, x1, y1 = max(0, px), max(0, py), min(W, px + sw), min(H, py + sh)
    if x1 > x0 and y1 > y0:
        sub = combined[y0 - py:y1 - py, x0 - px:x1 - px]
        canvas[y0:y1, x0:x1] = sub[..., 2::-1]
        alpha[y0:y1, x0:x1] = (sub[..., 3].astype(np.float32) / 255.0) * op
    return _blend_behind_subject(frame, canvas, alpha, extract_subject_mask(frame))


def fx_motion_tracked_doodle(frame: np.ndarray, p: float, color: str = "#ffea00", style: str = "eye_glow", alpha: float = 0.9) -> np.ndarray:
    """15. Glowing doodles/sparks/eye-glow tracked to subject face or salient keypoints."""
    p = _clamp(p, 0.0, 1.0)
    env = _clamp(p / 0.1, 0.0, 1.0) * _clamp((1.0 - p) / 0.15, 0.0, 1.0) * _clamp(alpha, 0.0, 1.0)
    if env <= 0.01:
        return frame
    cx, cy, sc = detect_subject_anchor(frame)
    bgr = _hex_bgr(color, (0, 234, 255))
    layer = np.zeros_like(frame)
    st = str(style or "eye_glow").lower()
    thick = max(2, int(sc * 0.04))
    if st == "halo":
        cv2.ellipse(layer, (int(cx), int(cy - sc * 0.65)), (int(sc * 0.45), int(sc * 0.14)), 0, 0, 360, bgr, thick, cv2.LINE_AA)
    elif st == "crown":
        pts = np.array([
            [int(cx - sc * 0.38), int(cy - sc * 0.50)],
            [int(cx - sc * 0.28), int(cy - sc * 0.80)],
            [int(cx - sc * 0.10), int(cy - sc * 0.62)],
            [int(cx), int(cy - sc * 0.88)],
            [int(cx + sc * 0.10), int(cy - sc * 0.62)],
            [int(cx + sc * 0.28), int(cy - sc * 0.80)],
            [int(cx + sc * 0.38), int(cy - sc * 0.50)],
        ], dtype=np.int32)
        cv2.polylines(layer, [pts], False, bgr, thick, cv2.LINE_AA)
    elif st == "sparks":
        for i in range(6):
            ang = i * math.pi / 3.0 + p * 3.0
            r0, r1 = sc * 0.45, sc * (0.65 + 0.15 * math.sin(p * 6.0 + i))
            cv2.line(layer, (int(cx + r0 * math.cos(ang)), int(cy + r0 * math.sin(ang))), (int(cx + r1 * math.cos(ang)), int(cy + r1 * math.sin(ang))), bgr, thick, cv2.LINE_AA)
    else:
        # eye_glow
        ey = int(cy - sc * 0.10)
        ex_off = int(sc * 0.20)
        r = max(3, int(sc * 0.08))
        cv2.circle(layer, (int(cx - ex_off), ey), r, bgr, -1, cv2.LINE_AA)
        cv2.circle(layer, (int(cx + ex_off), ey), r, bgr, -1, cv2.LINE_AA)
    glow_layer = cv2.GaussianBlur(layer, (0, 0), max(3.0, sc * 0.08))
    out = cv2.addWeighted(frame, 1.0, glow_layer, env, 0)
    return cv2.addWeighted(out, 1.0, layer, env * 0.85, 0)


def fx_luma_matte_flash(frame: np.ndarray, p: float, bg_color: str = "#ffffff", fg_color: str = "#0b0b0f", alpha: float = 0.9) -> np.ndarray:
    """16. Subject silhouette luma-matte flash transition on white/colored backdrop."""
    p = _clamp(p, 0.0, 1.0)
    env = math.sin(math.pi * p) ** 0.6 * _clamp(alpha, 0.0, 1.0)
    if env <= 0.01:
        return frame
    mask = extract_subject_mask(frame)[..., None]
    bg = np.array(_hex_bgr(bg_color, (255, 255, 255)), dtype=np.float32)
    fg = np.array(_hex_bgr(fg_color, (15, 11, 11)), dtype=np.float32)
    matte = bg[None, None, :] * (1.0 - mask) + fg[None, None, :] * mask
    out = frame.astype(np.float32) * (1.0 - env) + matte * env
    return np.clip(out, 0, 255).astype(np.uint8)


def fx_rotoscope_cutout(frame: np.ndarray, p: float, bg_color: str = "#1b0029", outline_color: str = "#ff2a6d", outline_px: float = 0.006) -> np.ndarray:
    """17. Foreground subject cut-out isolated over stylized/duotone/FX background."""
    p = _clamp(p, 0.0, 1.0)
    env = _clamp(p / 0.1, 0.0, 1.0) * _clamp((1.0 - p) / 0.12, 0.0, 1.0)
    if env <= 0.01:
        return frame
    H, W = frame.shape[:2]
    mask = extract_subject_mask(frame)
    bg_bgr = np.array(_hex_bgr(bg_color, (41, 0, 27)), dtype=np.float32)
    bg = np.broadcast_to(bg_bgr[None, None, :], (H, W, 3)).astype(np.float32)
    comp = bg * (1.0 - mask[..., None]) + frame.astype(np.float32) * mask[..., None]
    px = int(round(_clamp(outline_px, 0.0, 0.02) * W))
    if px >= 1:
        bin_m = (mask > 0.5).astype(np.uint8) * 255
        k = cv2.getStructuringElement(cv2.MORPH_ELLIPSE, (px * 2 + 1, px * 2 + 1))
        edge = cv2.subtract(cv2.dilate(bin_m, k), bin_m).astype(np.float32) / 255.0
        oc = np.array(_hex_bgr(outline_color, (109, 42, 255)), dtype=np.float32)
        comp = comp * (1.0 - edge[..., None]) + oc[None, None, :] * edge[..., None]
    out = frame.astype(np.float32) * (1.0 - env) + comp * env
    return np.clip(out, 0, 255).astype(np.uint8)


def fx_text_3d_plane_burst(frame: np.ndarray, p: float, text: str = "BOOM", color: str = "#ffffff", burst_color: str = "#ff2a6d", tilt_deg: float = -16.0) -> np.ndarray:
    """18. Angled 3D text plane + neon radial light burst behind subject."""
    p = _clamp(p, 0.0, 1.0)
    op = _clamp(p / 0.1, 0.0, 1.0) * _clamp((1.0 - p) / 0.16, 0.0, 1.0)
    if op <= 0.01:
        return frame
    H, W = frame.shape[:2]
    burst = fx_shape_layer_burst(np.zeros_like(frame), p, count=14, color=burst_color, alpha=0.95, seed=tilt_deg)
    size_px = max(18, int(H * 0.13))
    rgba = _render_text_rgba(text, W, size_px, _hex_rgb(color), stroke_px=max(2, size_px // 20), italic=True)
    sh, sw = rgba.shape[:2]
    plane = np.zeros((H, W, 3), dtype=np.uint8)
    alpha = np.zeros((H, W), dtype=np.float32)
    px, py = max(0, (W - sw) // 2), int(H * 0.44 - sh * 0.5)
    x0, y0, x1, y1 = max(0, px), max(0, py), min(W, px + sw), min(H, py + sh)
    if x1 > x0 and y1 > y0:
        sub = rgba[y0 - py:y1 - py, x0 - px:x1 - px]
        plane[y0:y1, x0:x1] = sub[..., 2::-1]
        alpha[y0:y1, x0:x1] = (sub[..., 3].astype(np.float32) / 255.0) * op
    tilt = math.radians(_clamp(tilt_deg, -45.0, 45.0))
    skew = math.sin(tilt) * W * 0.12
    src = np.float32([[0, 0], [W, 0], [W, H], [0, H]])
    dst = np.float32([[skew, 0], [W - skew, H * 0.04], [W + skew * 0.5, H], [-skew * 0.5, H * 0.96]])
    M = cv2.getPerspectiveTransform(src, dst)
    plane = cv2.warpPerspective(plane, M, (W, H))
    alpha = cv2.warpPerspective(alpha, M, (W, H))
    combined_bgr = np.clip(burst.astype(np.float32) + plane.astype(np.float32), 0, 255).astype(np.uint8)
    combined_a = np.clip(np.maximum(alpha, (burst.max(axis=2).astype(np.float32) / 255.0) * op), 0.0, 1.0)
    return _blend_behind_subject(frame, combined_bgr, combined_a, extract_subject_mask(frame))


MOTION_FX_TYPES = (
    "shape_layer_burst",
    "text_behind_subject",
    "subtitle_captions",
    "shatter_particle_burst",
    "flash_zoom_blur",
    "duotone_grade",
    "text_3d_extruded",
    "graffiti_sticker_overlay",
    "directional_blur_whip",
    "camera_3d_flythrough",
    "light_streak_flare",
    "zoom_blur_push",
    "neon_write_on_stroke",
    "masked_text_glow_stroke",
    "motion_tracked_doodle",
    "luma_matte_flash",
    "rotoscope_cutout",
    "text_3d_plane_burst",
)


def apply_event(frame: np.ndarray, event: Dict[str, Any], x: float) -> np.ndarray:
    """Dispatch a single motion_fx event at elapsed time `x` seconds since event start."""
    kind = str(event.get("type") or "")
    dur = max(0.05, float(event.get("dur", 0.5)))
    if not (0.0 <= x < dur):
        return frame
    p = x / dur
    seed = float(event.get("t", 0.0))
    if kind == "shape_layer_burst":
        return fx_shape_layer_burst(frame, p, int(event.get("count", 12)), str(event.get("color", "#ff2a6d")), float(event.get("alpha", 0.85)), seed=seed)
    if kind == "text_behind_subject":
        return fx_text_behind_subject(frame, p, str(event.get("text", "DROP")), str(event.get("color", "#ffffff")), float(event.get("size_frac", 0.16)), float(event.get("y_frac", 0.42)))
    if kind == "subtitle_captions":
        return fx_subtitle_captions(frame, p, str(event.get("text", "")), str(event.get("color", "#ffffff")), float(event.get("bg_alpha", 0.55)), float(event.get("y_frac", 0.86)))
    if kind == "shatter_particle_burst":
        return fx_shatter_particle_burst(frame, p, int(event.get("count", 24)), str(event.get("color", "#00f0ff")), float(event.get("alpha", 0.9)), seed=seed)
    if kind == "flash_zoom_blur":
        return fx_flash_zoom_blur(frame, p, float(event.get("strength", 0.6)), float(event.get("flash_alpha", 0.75)))
    if kind == "duotone_grade":
        return fx_duotone_grade(frame, p, str(event.get("shadow_color", "#09040a")), str(event.get("highlight_color", "#ff1e6e")), float(event.get("mix", 0.85)))
    if kind == "text_3d_extruded":
        return fx_text_3d_extruded(frame, p, str(event.get("text", "LEVEL UP")), str(event.get("color", "#ffffff")), str(event.get("extrude_color", "#ff1e6e")), float(event.get("depth", 0.025)), bool(event.get("behind_subject", True)))
    if kind == "graffiti_sticker_overlay":
        return fx_graffiti_sticker_overlay(frame, p, str(event.get("text", "RAW")), str(event.get("color", "#ffe600")), float(event.get("x_frac", 0.22)), float(event.get("y_frac", 0.25)), float(event.get("rot_deg", -12.0)))
    if kind == "directional_blur_whip":
        return fx_directional_blur_whip(frame, p, float(event.get("angle_deg", 0.0)), float(event.get("strength", 0.06)))
    if kind == "camera_3d_flythrough":
        return fx_camera_3d_flythrough(frame, p, str(event.get("text", "ENTER")), float(event.get("tilt_deg", 18.0)), float(event.get("zoom_end", 2.0)), str(event.get("color", "#ffffff")))
    if kind == "light_streak_flare":
        return fx_light_streak_flare(frame, p, str(event.get("color", "#00e5ff")), float(event.get("angle_deg", -15.0)), float(event.get("alpha", 0.85)))
    if kind == "zoom_blur_push":
        return fx_zoom_blur_push(frame, p, float(event.get("strength", 0.7)), float(event.get("flash_alpha", 0.65)))
    if kind == "neon_write_on_stroke":
        return fx_neon_write_on_stroke(frame, p, str(event.get("color", "#39ff14")), float(event.get("thickness", 0.012)), str(event.get("pattern", "wave")))
    if kind == "masked_text_glow_stroke":
        return fx_masked_text_glow_stroke(frame, p, str(event.get("text", "VIBE")), str(event.get("color", "#00f0ff")), float(event.get("size_frac", 0.18)), float(event.get("y_frac", 0.45)))
    if kind == "motion_tracked_doodle":
        return fx_motion_tracked_doodle(frame, p, str(event.get("color", "#ffea00")), str(event.get("style", "eye_glow")), float(event.get("alpha", 0.9)))
    if kind == "luma_matte_flash":
        return fx_luma_matte_flash(frame, p, str(event.get("bg_color", "#ffffff")), str(event.get("fg_color", "#0b0b0f")), float(event.get("alpha", 0.9)))
    if kind == "rotoscope_cutout":
        return fx_rotoscope_cutout(frame, p, str(event.get("bg_color", "#1b0029")), str(event.get("outline_color", "#ff2a6d")), float(event.get("outline_px", 0.006)))
    if kind == "text_3d_plane_burst":
        return fx_text_3d_plane_burst(frame, p, str(event.get("text", "BOOM")), str(event.get("color", "#ffffff")), str(event.get("burst_color", "#ff2a6d")), float(event.get("tilt_deg", -16.0)))
    return frame
