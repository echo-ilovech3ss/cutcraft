"""
overlay_layers.py: the text layers and the creator's watermark of a compiled edit.

Both read the typed spec that `backend/src/dna/ir.rs` writes (`fx.text_layers` and `fx.brand`).

Text layers carry the user's words in the reference's text style: the same place on the frame, the same
size and the same timing. Their position and size are fractions of the frame, so a 720p preview and a 1080p
final render look the same. They are drawn after the grade and the per-frame effects and before the flash,
the way a text layer sits above the footage in an editor.

The brand layer is the last thing drawn on every frame. No flash, shake, grade or blur reaches it.
"""
from __future__ import annotations

import math
import os
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

_FONT_DIR = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "assets", "fonts"))

# font_class from the Edit DNA -> files to try, best first. Only Montserrat ships with the project, so
# serif, script and mono classes fall back to it. The DNA keeps the class so a font pack can be added later.
_FONTS: Dict[str, Tuple[str, ...]] = {
    "sans bold": ("Montserrat-ExtraBold.ttf", "Montserrat-Bold.ttf"),
    "impact": ("Montserrat-BlackItalic.ttf", "Montserrat-ExtraBold.ttf"),
    "serif": ("Montserrat-Bold.ttf",),
    "script": ("Montserrat-ExtraBoldItalic.ttf", "Montserrat-Bold.ttf"),
    "handwritten": ("Montserrat-ExtraBoldItalic.ttf", "Montserrat-Bold.ttf"),
    "mono": ("Montserrat-Bold.ttf",),
}
_DEFAULT_FONT = ("Montserrat-ExtraBold.ttf", "Montserrat-Bold.ttf")

# Cap height of Montserrat as a share of its font size. The reference's measured size is the height of the
# letters on screen, so the font size is the measured height divided by this.
_CAP = 0.70


def _font(font_class: str, size: int) -> ImageFont.ImageFont:
    for name in _FONTS.get(str(font_class or "").lower(), _DEFAULT_FONT):
        p = os.path.join(_FONT_DIR, name)
        if os.path.isfile(p):
            try:
                return ImageFont.truetype(p, max(8, size))
            except Exception:
                continue
    return ImageFont.load_default()


def _clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else hi if x > hi else x


def _ease_out_back(t: float) -> float:
    t = _clamp(t, 0.0, 1.0)
    c1, c3 = 1.70158, 2.70158
    return 1.0 + c3 * (t - 1.0) ** 3 + c1 * (t - 1.0) ** 2


def _hex_rgb(color: str) -> Tuple[int, int, int]:
    c = str(color or "#ffffff").lstrip("#")
    try:
        return int(c[0:2], 16), int(c[2:4], 16), int(c[4:6], 16)
    except Exception:
        return 255, 255, 255


def blend(frame: np.ndarray, rgba: np.ndarray, x: int, y: int, opacity: float) -> None:
    """Alpha-blends an RGBA sprite onto a BGR frame in place, clipped to the frame."""
    h, w = rgba.shape[:2]
    H, W = frame.shape[:2]
    x0, y0, x1, y1 = max(0, x), max(0, y), min(W, x + w), min(H, y + h)
    if x1 <= x0 or y1 <= y0 or opacity <= 0.01:
        return
    sub = rgba[y0 - y:y1 - y, x0 - x:x1 - x]
    a = sub[..., 3:4].astype(np.float32) / 255.0 * opacity
    col = sub[..., 2::-1].astype(np.float32)  # RGB to BGR
    dst = frame[y0:y1, x0:x1].astype(np.float32)
    frame[y0:y1, x0:x1] = np.clip(dst * (1.0 - a) + col * a, 0, 255).astype(np.uint8)


def _anchor_xy(anchor: str, w: int, h: int, W: int, H: int, margin: int) -> Tuple[int, int]:
    """Top-left corner of a w x h sprite for a nine-point anchor."""
    v, _, hz = str(anchor).partition("_")
    if anchor == "center":
        v, hz = "middle", "center"
    elif not hz:
        hz = "center"
    x = margin if hz == "left" else W - w - margin if hz == "right" else (W - w) // 2
    y = margin if v == "top" else H - h - margin if v == "bottom" else (H - h) // 2
    return int(x), int(y)


def _stroked_sprite(lines: List[str], font: ImageFont.ImageFont, size: int, fill: Tuple[int, int, int], stroke: int, align: str) -> np.ndarray:
    tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
    widths = [tmp.textlength(ln, font=font) for ln in lines]
    line_h = int(size * 1.18)
    pad = stroke + max(4, size // 8)
    w = int(max(widths)) + pad * 2
    h = line_h * len(lines) + pad * 2
    img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    shadow = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    d, sd = ImageDraw.Draw(img), ImageDraw.Draw(shadow)
    for i, ln in enumerate(lines):
        lw = widths[i]
        x = pad if align == "left" else w - pad - lw if align == "right" else (w - lw) / 2.0
        y = pad + i * line_h
        sd.text((x, y + size * 0.05), ln, font=font, fill=(0, 0, 0, 200))
        d.text((x, y), ln, font=font, fill=fill + (255,), stroke_width=stroke, stroke_fill=(0, 0, 0, 255))
    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=max(2, size // 14)))
    return np.array(Image.alpha_composite(shadow, img), dtype=np.uint8)


class TextLayers:
    """Draws each layer between its start and end. Sprites are built once."""

    def __init__(self, layers: List[Dict[str, Any]], W: int, H: int) -> None:
        self.W, self.H = W, H
        self.layers: List[Dict[str, Any]] = []
        for raw in layers or []:
            text = " ".join(str(raw.get("text") or "").split())
            if not text:
                continue
            box = list(raw.get("box") or [0.1, 0.45, 0.8, 0.08])
            line_frac = float(raw.get("size_frac") or 0.05)
            size = max(10, int(line_frac * H / _CAP))
            cls = str(raw.get("font_class") or "")
            font = _font(cls, size)
            max_w = int(W * 0.92)
            probe = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
            width = probe.textlength(text, font=font)
            lines = [text]
            if width > max_w:
                # Longer words than the reference had: shrink a little to keep one line, and wrap only when
                # that would make the letters much smaller than the reference's.
                fit = max_w / width
                if fit >= 0.7:
                    size = max(10, int(size * fit))
                    font = _font(cls, size)
                else:
                    size = max(10, int(size * 0.85))
                    font = _font(cls, size)
                    lines = self._wrap(text, font, max_w)
                    while size > 12 and max(probe.textlength(ln, font=font) for ln in lines) > max_w:
                        size = int(size * 0.92)
                        font = _font(cls, size)
                        lines = self._wrap(text, font, max_w)
            anchor = str(raw.get("anchor") or "center")
            align = "left" if anchor.endswith("left") else "right" if anchor.endswith("right") else "center"
            sprite = _stroked_sprite(lines, font, size, (255, 255, 255), max(2, size // 14), align)
            self.layers.append({
                "start": float(raw.get("start_sec", 0.0)), "end": float(raw.get("end_sec", 0.0)),
                "box": box, "align": align, "sprite": sprite, "animation": str(raw.get("animation") or "unknown").lower(),
            })

    @staticmethod
    def _wrap(text: str, font: ImageFont.ImageFont, max_w: int) -> List[str]:
        tmp = ImageDraw.Draw(Image.new("RGBA", (8, 8)))
        words = text.split(" ")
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
        return lines[:3]

    def _place(self, layer: Dict[str, Any], sw: int, sh: int) -> Tuple[int, int]:
        x, y, w, h = layer["box"]
        cy = (y + h / 2.0) * self.H
        if layer["align"] == "left":
            left = x * self.W
        elif layer["align"] == "right":
            left = (x + w) * self.W - sw
        else:
            left = (x + w / 2.0) * self.W - sw / 2.0
        left = _clamp(left, 0, max(0, self.W - sw))
        return int(left), int(cy - sh / 2.0)

    def draw(self, frame: np.ndarray, t: float) -> np.ndarray:
        for ly in self.layers:
            if not (ly["start"] <= t < ly["end"]):
                continue
            x = t - ly["start"]
            left = ly["end"] - t
            sprite = ly["sprite"]
            anim = ly["animation"]
            scale, op, dy = 1.0, 1.0, 0.0
            if anim in ("none", "static", "cut"):
                pass
            elif anim in ("fade", "dissolve"):
                op = _clamp(x / 0.18, 0, 1) * _clamp(left / 0.18, 0, 1)
            elif anim in ("slide_up", "rise"):
                p = _clamp(x / 0.22, 0, 1)
                dy = (1.0 - (1.0 - (1.0 - p) ** 3)) * 0.04 * self.H
                op = _clamp(x / 0.12, 0, 1) * _clamp(left / 0.12, 0, 1)
            else:
                # pop: overshoot in over 0.18 s, short fade out. This is the common reel caption entrance
                # and the fallback when the reference's own motion could not be classified.
                scale = 0.6 + 0.4 * _ease_out_back(x / 0.18)
                op = _clamp(x / 0.06, 0, 1) * _clamp(left / 0.10, 0, 1)
            sp = sprite
            if abs(scale - 1.0) > 0.01:
                sp = cv2.resize(sprite, (max(2, int(sprite.shape[1] * scale)), max(2, int(sprite.shape[0] * scale))), interpolation=cv2.INTER_AREA if scale < 1 else cv2.INTER_LINEAR)
            px, py = self._place(ly, sp.shape[1], sp.shape[0])
            blend(frame, sp, px, int(py + dy), op)
        return frame


class BrandLayer:
    """The creator's watermark. Built once, drawn last."""

    def __init__(self, spec: Optional[Dict[str, Any]], W: int, H: int) -> None:
        self.W, self.H = W, H
        self.sprite: Optional[np.ndarray] = None
        self.xy = (0, 0)
        self.opacity = 1.0
        if not spec:
            return
        size_h = max(8, int(float(spec.get("size_frac", 0.03)) * H))
        margin = int(float(spec.get("margin_frac", 0.04)) * W)
        self.opacity = _clamp(float(spec.get("opacity", 0.8)), 0.05, 1.0)
        if spec.get("kind") == "image" and spec.get("image") and os.path.isfile(str(spec["image"])):
            img = Image.open(str(spec["image"])).convert("RGBA")
            scale = size_h / max(1, img.height)
            w = min(int(img.width * scale), int(W * 0.5))
            img = img.resize((max(2, w), max(2, int(img.height * (w / max(1, img.width))))), Image.LANCZOS)
            self.sprite = np.array(img, dtype=np.uint8)
        elif spec.get("text"):
            font = _font("sans bold", int(size_h / _CAP))
            size = int(size_h / _CAP)
            self.sprite = _stroked_sprite([str(spec["text"])], font, size, _hex_rgb(str(spec.get("color"))), max(1, size // 18), "center")
        if self.sprite is not None:
            h, w = self.sprite.shape[:2]
            self.xy = _anchor_xy(str(spec.get("anchor") or "bottom_right"), w, h, W, H, margin)

    def draw(self, frame: np.ndarray, t: float) -> np.ndarray:
        if self.sprite is not None:
            blend(frame, self.sprite, self.xy[0], self.xy[1], self.opacity)
        return frame


def render_subtitle_caption(
    frame: np.ndarray,
    text: str,
    color: str = "#ffffff",
    bg_alpha: float = 0.55,
    y_frac: float = 0.86,
    opacity: float = 1.0,
) -> np.ndarray:
    """Clean lyric/dialogue bottom caption with optional translucent dark pill background."""
    cleaned = " ".join(str(text or "").split())
    if not cleaned or opacity <= 0.01:
        return frame
    H, W = frame.shape[:2]
    size = max(14, int(H * 0.036 / _CAP))
    font = _font("sans bold", size)
    max_w = int(W * 0.86)
    lines = TextLayers._wrap(cleaned, font, max_w)
    fill = _hex_rgb(color)
    sprite = _stroked_sprite(lines, font, size, fill, max(2, size // 16), "center")
    sh, sw = sprite.shape[:2]
    px = max(0, (W - sw) // 2)
    py = int(_clamp(y_frac, 0.5, 0.96) * H - sh / 2.0)
    py = int(_clamp(py, 0, max(0, H - sh)))
    out = frame.copy()
    if bg_alpha > 0.01:
        pad_x = max(10, size // 2)
        pad_y = max(6, size // 4)
        x0, y0 = max(0, px - pad_x), max(0, py - pad_y)
        x1, y1 = min(W, px + sw + pad_x), min(H, py + sh + pad_y)
        if x1 > x0 and y1 > y0:
            roi = out[y0:y1, x0:x1].astype(np.float32)
            a = _clamp(bg_alpha, 0.0, 1.0) * _clamp(opacity, 0.0, 1.0)
            out[y0:y1, x0:x1] = np.clip(roi * (1.0 - a), 0, 255).astype(np.uint8)
    blend(out, sprite, px, py, _clamp(opacity, 0.0, 1.0))
    return out
