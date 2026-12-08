"""
beat_fx.py: renders the per-beat effect timeline (`fx.events`) planned by
`backend/src/pipeline/edit_grammar.rs` from `docs/edit-channel-dna.json`.

Camera-space effects (shake, zoom punch) return an affine offset that `seamless_engine.layer()`
folds into its single warp, and they add matching motion blur. Image-space effects (flash, RGB split,
impact frame, flicker, glow, film burn, letterbox, blur-in, section grade, title) are applied
per output frame.

All sizes in the spec are fractions of the output width, so preview (720p) and final (1080p)
renders look identical.
"""
from __future__ import annotations

import math
import os
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

_FONT_DIR = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "assets", "fonts"))


def _clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else hi if x > hi else x


def _ease_out_cubic(t: float) -> float:
    t = _clamp(t, 0.0, 1.0)
    return 1.0 - (1.0 - t) ** 3


class _Noise:
    """Band-limited deterministic noise (wiggle()-style)."""

    def __init__(self, seed: int) -> None:
        rng = np.random.default_rng(seed)
        self.f = rng.uniform(0.7, 1.0, 4) * np.array([1.0, 1.9, 3.7, 7.3])
        self.p = rng.uniform(0, 2 * math.pi, 4)
        self.a = np.array([1.0, 0.55, 0.3, 0.15])

    def __call__(self, t: float, hz: float) -> float:
        return float((self.a * np.sin(2 * math.pi * hz * self.f * t + self.p)).sum() / 2.0)


def _tint_lut(grade: Dict[str, Any]) -> np.ndarray:
    """(256,1,3) BGR LUT for a section grade: contrast S-curve, crush, lift, split-tone tint."""
    x = np.linspace(0.0, 1.0, 256, dtype=np.float32)
    c = float(grade.get("contrast", 0.0))
    crush = float(grade.get("crush", 0.0))
    lift = float(grade.get("lift", 0.0))
    y = x.copy()
    if crush > 0:
        y = np.clip((y - crush) / (1.0 - crush), 0.0, 1.0)
    if abs(c) > 1e-3:
        s = 1.0 / (1.0 + np.exp(-8.0 * (y - 0.5)))
        s = (s - s[0]) / (s[-1] - s[0])
        y = np.clip(y + c * 2.2 * (s - y), 0.0, 1.0)
    if lift > 0:
        y = lift + y * (1.0 - lift)
    tint = str(grade.get("tint", "clean"))
    sh = np.power(1.0 - y, 2.2)
    hi = np.power(y, 2.2)
    # (B, G, R) shifts for shadows / highlights
    tints = {
        "teal_shadows": ((0.045, 0.02, -0.03), (-0.01, 0.0, 0.015)),
        "teal_orange": ((0.06, 0.025, -0.035), (-0.05, 0.0, 0.05)),
        "warm_fade": ((0.0, 0.01, 0.03), (-0.03, 0.0, 0.03)),
        "clean": ((0.0, 0.0, 0.0), (0.0, 0.0, 0.0)),
    }
    (sb, sg, sr), (hb, hg, hr) = tints.get(tint, tints["clean"])
    chans = []
    for s_, h_ in ((sb, hb), (sg, hg), (sr, hr)):
        chans.append(np.clip((y + s_ * sh + h_ * hi) * 255.0 + 0.5, 0, 255).astype(np.uint8))
    return np.stack(chans, axis=1).reshape(256, 1, 3)


class FxTimeline:
    def __init__(self, fx: Dict[str, Any], W: int, H: int, fps: float) -> None:
        self.W, self.H, self.fps = W, H, fps
        self.events: List[Dict[str, Any]] = sorted(
            [e for e in (fx.get("events") or []) if isinstance(e, dict)], key=lambda e: float(e.get("t", 0.0))
        )
        self.sections: List[Dict[str, Any]] = list(fx.get("sections") or [])
        for s in self.sections:
            s["_lut"] = _tint_lut(s.get("grade") or {})
            s["_sat"] = float((s.get("grade") or {}).get("saturation", 1.0))
        self.nx, self.ny, self.nr = _Noise(101), _Noise(202), _Noise(303)
        self._kern: Dict[Tuple[int, int], np.ndarray] = {}
        self._title_cache: Dict[str, Any] = {}
        self._burn = self._build_burn_texture()

    # ------------------------------------------------------------------ helpers
    def _active(self, t: float, kinds: Tuple[str, ...], horizon: float) -> List[Tuple[Dict[str, Any], float]]:
        out = []
        for e in self.events:
            et = float(e.get("t", 0.0))
            if et > t + 1e-6:
                break
            if e.get("type") in kinds and t - et < max(horizon, float(e.get("dur", 0.0)) + 0.02):
                out.append((e, t - et))
        return out

    def section_at(self, t: float) -> Optional[Dict[str, Any]]:
        for s in self.sections:
            if float(s["start"]) <= t < float(s["end"]):
                return s
        return self.sections[-1] if self.sections and t >= float(self.sections[-1]["end"]) else None

    # ------------------------------------------------------------------ camera space
    def camera(self, t: float) -> Tuple[float, float, float, float]:
        """(scale_mul, rot_deg, tx_px, ty_px) from shakes + zoom punches at time t."""
        sm, rot, tx, ty = 1.0, 0.0, 0.0, 0.0
        for e, x in self._active(t, ("shake", "zoom_punch"), 1.2):
            if e["type"] == "shake":
                decay = max(0.03, float(e.get("decay", 0.3)))
                env = math.exp(-x / decay * 2.3) if x >= 0 else 0.0
                if env < 0.01:
                    continue
                amp = float(e.get("amp", 0.02)) * self.W * env
                hz = float(e.get("hz", 12.0))
                seed = float(e.get("t", 0.0)) * 3.1
                tx += amp * self.nx(t + seed, hz)
                ty += amp * self.ny(t + seed, hz)
                rot += float(e.get("rot_deg", 1.0)) * env * self.nr(t + seed, hz)
                sm += 0.9 * float(e.get("amp", 0.02)) * env * 2.0  # cover edges while shaking
            else:
                decay = max(0.03, float(e.get("decay", 0.17)))
                # 1-frame attack, exponential settle (AE "zoom punch")
                att = _clamp(x / 0.025, 0.0, 1.0)
                env = att * math.exp(-max(0.0, x - 0.025) / decay * 2.3)
                sm *= 1.0 + (float(e.get("scale", 1.1)) - 1.0) * env
        return sm, rot, tx, ty

    def camera_blur(self, t: float, dt: float) -> Tuple[float, float, float]:
        """Per-frame camera velocity (dx, dy in px, dscale) for motion blur, weighted by each event's blur."""
        w = 0.0
        for e, x in self._active(t, ("shake", "zoom_punch"), 1.2):
            w = max(w, float(e.get("blur", 0.6)))
        if w <= 0:
            return 0.0, 0.0, 0.0
        a = self.camera(t - dt * 0.5)
        b = self.camera(t + dt * 0.5)
        return (b[2] - a[2]) * w, (b[3] - a[3]) * w, (b[0] - a[0]) * w

    def motion_blur(self, frame: np.ndarray, dx: float, dy: float, ds: float) -> np.ndarray:
        L = math.hypot(dx, dy) * 1.6  # ~290 deg shutter
        if L >= 2.0:
            n = int(min(41, L)) | 1
            ang = int(round(math.degrees(math.atan2(dy, dx)) / 7.5)) % 48
            key = (n, ang)
            k = self._kern.get(key)
            if k is None:
                k = np.zeros((n, n), np.float32)
                c = n // 2
                a = math.radians(ang * 7.5)
                for i in range(n):
                    u = i - c
                    k[int(round(c + u * math.sin(a))), int(round(c + u * math.cos(a)))] = 1.0
                k /= k.sum()
                self._kern[key] = k
            frame = cv2.filter2D(frame, -1, k, borderType=cv2.BORDER_REFLECT)
        if abs(ds) > 0.006:
            frame = radial_blur(frame, min(0.9, abs(ds) * 9.0))
        return frame

    # ------------------------------------------------------------------ image space
    def grade(self, frame: np.ndarray, t: float) -> np.ndarray:
        s = self.section_at(t)
        if s is None:
            return frame
        frame = cv2.LUT(frame, s["_lut"])
        sat = s["_sat"]
        if abs(sat - 1.0) > 0.02:
            g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
            g3 = cv2.cvtColor(g, cv2.COLOR_GRAY2BGR)
            if sat <= 0.02:
                frame = g3
            else:
                frame = cv2.addWeighted(frame, sat, g3, 1.0 - sat, 0)
        return frame

    def post(self, frame: np.ndarray, t: float) -> np.ndarray:
        W, H = self.W, self.H
        # blur-in (defocus -> sharp at the cut)
        for e, x in self._active(t, ("blur_in",), 0.6):
            d = float(e.get("dur", 0.22))
            if 0 <= x < d:
                r = float(e.get("radius", 0.02)) * W * (1.0 - _ease_out_cubic(x / d))
                if r > 0.6:
                    frame = cv2.GaussianBlur(frame, (0, 0), r)
        # glow pulse (highlight bloom)
        for e, x in self._active(t, ("glow",), 1.2):
            amt = float(e.get("amount", 0.5)) * math.exp(-x / max(0.05, float(e.get("decay", 0.35))) * 2.3)
            if amt > 0.03:
                frame = glow(frame, amt)
        # RGB split
        px = 0.0
        for e, x in self._active(t, ("rgb_split",), 0.8):
            px = max(px, float(e.get("px", 0.012)) * W * math.exp(-x / max(0.03, float(e.get("decay", 0.14))) * 2.3))
        if px >= 1.0:
            frame = rgb_split(frame, int(round(px)))
        # film burn
        for e, x in self._active(t, ("film_burn",), 1.0):
            d = float(e.get("dur", 0.55))
            if 0 <= x < d:
                frame = self._film_burn(frame, x / d, float(e.get("alpha", 0.8)), float(e.get("t", 0.0)))
        # flicker (exposure strobe that intensifies into the drop)
        for e, x in self._active(t, ("flicker",), 8.0):
            d = float(e.get("dur", 1.0))
            if 0 <= x < d:
                hz = float(e.get("hz", 15.0))
                ramp = 0.35 + 0.65 * (x / d)
                if int(x * hz * 2.0) % 2 == 1:
                    a = float(e.get("alpha", 0.45)) * ramp
                    frame = cv2.convertScaleAbs(frame, alpha=1.0 - a)
        # impact frame: 2 frames of threshold B&W, the second inverted
        for e, x in self._active(t, ("impact_frame",), 0.2):
            d = float(e.get("dur", 0.067))
            if 0 <= x < d:
                frame = impact_frame(frame, invert=x > d * 0.5)
        # letterbox slam
        for e, x in self._active(t, ("letterbox",), 30.0):
            until = float(e.get("until", float(e.get("t", 0.0)) + 2.0))
            if float(e.get("t", 0.0)) <= t < until:
                p = _ease_out_cubic(x / max(0.02, float(e.get("in", 0.12))))
                bh = int(H * float(e.get("frac", 0.11)) * p)
                if bh > 0:
                    frame[:bh] = 0
                    frame[H - bh:] = 0
        return frame

    def flash(self, frame: np.ndarray, t: float) -> np.ndarray:
        white, black = 0.0, 0.0
        for e, x in self._active(t, ("flash",), 0.6):
            d = max(0.02, float(e.get("dur", 0.07)))
            if x < 0:
                continue
            # hold for the first ~frame then decay over `dur`
            env = 1.0 if x < 1.0 / self.fps else math.exp(-(x - 1.0 / self.fps) / d * 2.3)
            a = float(e.get("alpha", 0.6)) * env
            if e.get("color") == "black":
                black = max(black, a)
            else:
                white = max(white, a)
        if white > 0.01:
            f = frame.astype(np.float32)
            frame = np.clip(f + (255.0 - f) * white, 0, 255).astype(np.uint8)
        if black > 0.01:
            frame = cv2.convertScaleAbs(frame, alpha=1.0 - black)
        return frame

    # ------------------------------------------------------------------ title
    def _title_sprites(self, text: str) -> Dict[str, Any]:
        if text in self._title_cache:
            return self._title_cache[text]
        size = int(self.W * (0.11 if len(text) <= 10 else 0.085 if len(text) <= 16 else 0.065))
        font = None
        for fn in ("Montserrat-BlackItalic.ttf", "Montserrat-ExtraBold.ttf"):
            p = os.path.join(_FONT_DIR, fn)
            if os.path.isfile(p):
                font = ImageFont.truetype(p, size)
                break
        if font is None:
            font = ImageFont.load_default()
        letters = []
        for ch in text:
            if ch == " ":
                letters.append(None)
                continue
            bbox = font.getbbox(ch)
            w, h = bbox[2] - bbox[0] + 8, size + int(size * 0.5)
            img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
            ImageDraw.Draw(img).text((4 - bbox[0], int(size * 0.1)), ch, font=font, fill=(255, 255, 255, 255))
            glow_img = img.filter(ImageFilter.GaussianBlur(size * 0.12))
            letters.append((np.array(img), np.array(glow_img), w))
        space = int(size * 0.32)
        sprite = {"letters": letters, "space": space, "size": size}
        self._title_cache[text] = sprite
        return sprite

    def title(self, frame: np.ndarray, t: float) -> np.ndarray:
        for e, x in self._active(t, ("title",), 10.0):
            d = float(e.get("dur", 1.5))
            if not (0 <= x < d):
                continue
            sp = self._title_sprites(str(e.get("text") or ""))
            # tracking animates from wide to tight (AE "tracking in"), fades in fast, out at the end
            p = _ease_out_cubic(x / min(0.6, d * 0.5))
            widths = [(l[2] if l else sp["space"]) for l in sp["letters"]]
            gaps = max(1, len(widths) - 1)
            # never let the tracked-out title leave the frame
            max_track = max(0.0, (self.W * 0.94 - sum(widths)) / gaps)
            track = int(min(sp["size"] * (0.55 * (1.0 - p) + 0.06), max_track))
            op = _clamp(x / 0.08, 0.0, 1.0) * _clamp((d - x) / 0.18, 0.0, 1.0)
            total_w = sum(widths) + track * (len(widths) - 1)
            x0 = (self.W - total_w) // 2
            y0 = int(self.H * 0.72) - sp["size"] // 2
            cx = x0
            for l, w in zip(sp["letters"], widths):
                if l is not None:
                    rgba, glow_rgba, _ = l
                    _blend_rgba(frame, glow_rgba, cx, y0, op * 0.9, add=True)
                    _blend_rgba(frame, rgba, cx, y0, op)
                cx += w + track
        return frame

    # ------------------------------------------------------------------ film burn
    def _build_burn_texture(self) -> np.ndarray:
        h, w = 96, 64
        rng = np.random.default_rng(7)
        base = rng.random((h // 8, w // 8)).astype(np.float32)
        base = cv2.resize(base, (w, h), interpolation=cv2.INTER_CUBIC)
        base = cv2.GaussianBlur(base, (0, 0), 6)
        return (base - base.min()) / (base.max() - base.min() + 1e-6)

    def _film_burn(self, frame: np.ndarray, p: float, alpha: float, seed: float) -> np.ndarray:
        h, w = self._burn.shape
        env = math.sin(math.pi * _clamp(p, 0.0, 1.0)) ** 0.8 * alpha
        if env < 0.02:
            return frame
        yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
        side = 1.0 if int(seed * 10) % 2 == 0 else -1.0
        cx = w * (0.5 + side * (0.7 - 1.2 * p))
        cy = h * (0.35 + 0.3 * p)
        blob = np.exp(-(((xx - cx) / (w * 0.45)) ** 2 + ((yy - cy) / (h * 0.5)) ** 2))
        m = np.clip(blob * (0.6 + 0.7 * self._burn) * env * 1.6, 0.0, 1.0)
        m = cv2.resize(m, (self.W, self.H), interpolation=cv2.INTER_CUBIC)[..., None]
        m = np.minimum(m, 0.8)
        color = np.array([20.0, 70.0, 235.0], np.float32)  # BGR deep red-orange edge
        hot = np.array([70.0, 175.0, 255.0], np.float32)  # amber core (never pure white)
        col = color + (hot - color) * np.clip(m * 1.3 - 0.3, 0.0, 1.0)
        f = frame.astype(np.float32)
        out = 255.0 - (255.0 - f) * (1.0 - m * col / 255.0)  # screen blend
        return np.clip(out, 0, 255).astype(np.uint8)


# ---------------------------------------------------------------------- primitives
_CLAHE = cv2.createCLAHE(clipLimit=3.0, tileGridSize=(8, 8))


def impact_frame(frame: np.ndarray, invert: bool) -> np.ndarray:
    """Anime-style impact frame: equalized Otsu silhouette + ink edge lines, optionally inverted."""
    g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
    g = _CLAHE.apply(g)
    g = cv2.GaussianBlur(g, (0, 0), 1.4)
    _, bw = cv2.threshold(g, 0, 255, cv2.THRESH_BINARY + cv2.THRESH_OTSU)
    edges = cv2.Canny(g, 50, 130)
    edges = cv2.dilate(edges, np.ones((2, 2), np.uint8))
    bw[edges > 0] = 0
    if invert:
        bw = 255 - bw
    return cv2.cvtColor(bw, cv2.COLOR_GRAY2BGR)


def rgb_split(frame: np.ndarray, px: int) -> np.ndarray:
    if px < 1:
        return frame
    b, g, r = cv2.split(frame)
    M_r = np.float32([[1, 0, px], [0, 1, 0]])
    M_b = np.float32([[1, 0, -px], [0, 1, 0]])
    h, w = frame.shape[:2]
    r = cv2.warpAffine(r, M_r, (w, h), borderMode=cv2.BORDER_REFLECT)
    b = cv2.warpAffine(b, M_b, (w, h), borderMode=cv2.BORDER_REFLECT)
    return cv2.merge([b, g, r])


def glow(frame: np.ndarray, amount: float, thresh: int = 170) -> np.ndarray:
    small = cv2.resize(frame, (frame.shape[1] // 4, frame.shape[0] // 4), interpolation=cv2.INTER_AREA)
    hi = cv2.subtract(small, np.full_like(small, thresh))
    hi = cv2.convertScaleAbs(hi, alpha=255.0 / max(1, 255 - thresh))
    hi = cv2.GaussianBlur(hi, (0, 0), max(2.0, small.shape[1] * 0.03))
    hi = cv2.resize(hi, (frame.shape[1], frame.shape[0]), interpolation=cv2.INTER_LINEAR)
    return cv2.addWeighted(frame, 1.0, hi, amount, 0)


def radial_blur(frame: np.ndarray, strength: float, samples: int = 5) -> np.ndarray:
    h, w = frame.shape[:2]
    acc = frame.astype(np.float32)
    for i in range(1, samples):
        s = 1.0 + strength * 0.04 * i
        M = cv2.getRotationMatrix2D((w * 0.5, h * 0.5), 0.0, s)
        acc += cv2.warpAffine(frame, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT)
    return (acc / samples).astype(np.uint8)


def _blend_rgba(frame: np.ndarray, rgba: np.ndarray, x: int, y: int, op: float, add: bool = False) -> None:
    h, w = rgba.shape[:2]
    H, W = frame.shape[:2]
    x0, y0, x1, y1 = max(0, x), max(0, y), min(W, x + w), min(H, y + h)
    if x1 <= x0 or y1 <= y0 or op <= 0.01:
        return
    sub = rgba[y0 - y:y1 - y, x0 - x:x1 - x]
    a = sub[..., 3:4].astype(np.float32) / 255.0 * op
    col = sub[..., 2::-1].astype(np.float32)  # RGB -> BGR
    dst = frame[y0:y1, x0:x1].astype(np.float32)
    if add:
        out = dst + col * a
    else:
        out = dst * (1.0 - a) + col * a
    frame[y0:y1, x0:x1] = np.clip(out, 0, 255).astype(np.uint8)


def knots_curve(knots: List[List[float]], n: int = 256) -> Tuple[np.ndarray, np.ndarray, np.ndarray]:
    """Absolute speed knots [[u, v], ...] -> (u grid, cumulative source fraction s(u) in
    'source-seconds per timeline-second' units, speed v(u)). s(1) == mean speed."""
    ku = np.array([k[0] for k in knots], np.float64)
    kv = np.array([k[1] for k in knots], np.float64)
    u = np.linspace(0.0, 1.0, n)
    # smooth (eased) interpolation between knots, like AE's Easy Ease on Timewarp speed
    v = np.empty_like(u)
    for i, x in enumerate(u):
        j = int(np.searchsorted(ku, x, side="right")) - 1
        j = max(0, min(len(ku) - 2, j))
        span = max(1e-6, ku[j + 1] - ku[j])
        a = _clamp((x - ku[j]) / span, 0.0, 1.0)
        a = a * a * (3 - 2 * a)
        v[i] = kv[j] + (kv[j + 1] - kv[j]) * a
    s = np.concatenate([[0.0], np.cumsum((v[1:] + v[:-1]) * 0.5 * np.diff(u))])
    # renormalize so the integral matches the planner's trapezoid mean (source span stays exact)
    trap = float(np.sum((kv[1:] + kv[:-1]) * 0.5 * np.diff(ku))) if len(ku) > 1 else float(kv[0])
    if s[-1] > 1e-6:
        k = trap / s[-1]
        s *= k
        v *= k
    return u, s, v
