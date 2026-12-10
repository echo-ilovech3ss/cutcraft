"""
grade_ops.py: the one colour-grade implementation shared by the renderer and the deconstructor.

The renderer (`beat_fx.py`) applies a grade to every section. The deconstructor measures the
reference reel's look and fits the same parameters by analysis-by-synthesis: it searches for the
parameters that, applied here to a neutral image set, reproduce the reference's measured colour
statistics. Using one function on both sides is what makes the fit exact by construction.

Grade parameters (all optional):
    contrast         S-curve strength, -0.5 .. 0.5
    crush            black point, 0 .. 0.2 (levels below it clip to black)
    lift             raised blacks, 0 .. 0.2
    saturation       1.0 is neutral, 0.0 is monochrome
    tint             one of NAMED_TINTS
    shadow_tint      [r, g, b] shift added in the shadows, each -0.15 .. 0.15, overrides `tint`
    highlight_tint   [r, g, b] shift added in the highlights, same range
"""
from __future__ import annotations

from typing import Any, Dict, List, Optional, Sequence, Tuple

import cv2
import numpy as np

# (B, G, R) shifts for shadows / highlights, as the renderer has always stored them.
NAMED_TINTS: Dict[str, Tuple[Tuple[float, float, float], Tuple[float, float, float]]] = {
    "teal_shadows": ((0.045, 0.02, -0.03), (-0.01, 0.0, 0.015)),
    "teal_orange": ((0.06, 0.025, -0.035), (-0.05, 0.0, 0.05)),
    "warm_fade": ((0.0, 0.01, 0.03), (-0.03, 0.0, 0.03)),
    "clean": ((0.0, 0.0, 0.0), (0.0, 0.0, 0.0)),
}

PARAM_KEYS = ("contrast", "crush", "lift", "saturation", "shadow_tint", "highlight_tint")


def _rgb_to_bgr(v: Sequence[float]) -> Tuple[float, float, float]:
    r, g, b = (float(v[0]), float(v[1]), float(v[2]))
    return (b, g, r)


def tint_pair(grade: Dict[str, Any]) -> Tuple[Tuple[float, float, float], Tuple[float, float, float]]:
    """(shadow BGR shift, highlight BGR shift) for a grade dict."""
    if grade.get("shadow_tint") is not None or grade.get("highlight_tint") is not None:
        sh = grade.get("shadow_tint") or (0.0, 0.0, 0.0)
        hi = grade.get("highlight_tint") or (0.0, 0.0, 0.0)
        return _rgb_to_bgr(sh), _rgb_to_bgr(hi)
    return NAMED_TINTS.get(str(grade.get("tint", "clean")), NAMED_TINTS["clean"])


def tint_curves(grade: Dict[str, Any]) -> np.ndarray:
    """(256, 3) float BGR curves in 0..1: black-point crush, contrast S-curve, lift, split-tone tint."""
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
    sh = np.power(1.0 - y, 2.2)
    hi = np.power(y, 2.2)
    (sb, sg, sr), (hb, hg, hr) = tint_pair(grade)
    chans = [np.clip(y + s_ * sh + h_ * hi, 0.0, 1.0) for s_, h_ in ((sb, hb), (sg, hg), (sr, hr))]
    return np.stack(chans, axis=1)


def tint_lut(grade: Dict[str, Any]) -> np.ndarray:
    """(256,1,3) BGR uint8 LUT for cv2.LUT."""
    return (tint_curves(grade) * 255.0 + 0.5).astype(np.uint8).reshape(256, 1, 3)


def apply_grade_float(frame01_bgr: np.ndarray, grade: Dict[str, Any]) -> np.ndarray:
    """The same grade on a float32 BGR image in 0..1, without 8-bit quantisation. Used by the fitter."""
    curves = tint_curves(grade)
    xs = np.linspace(0.0, 1.0, 256, dtype=np.float32)
    out = np.empty_like(frame01_bgr, dtype=np.float32)
    for ch in range(3):
        out[..., ch] = np.interp(frame01_bgr[..., ch], xs, curves[:, ch])
    sat = float(grade.get("saturation", 1.0))
    if abs(sat - 1.0) > 0.02:
        g = 0.114 * out[..., 0] + 0.587 * out[..., 1] + 0.299 * out[..., 2]
        out = np.clip(g[..., None] + (out - g[..., None]) * max(sat, 0.0), 0.0, 1.0)
    return out


def apply_saturation(frame: np.ndarray, sat: float) -> np.ndarray:
    if abs(sat - 1.0) <= 0.02:
        return frame
    g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
    g3 = cv2.cvtColor(g, cv2.COLOR_GRAY2BGR)
    if sat <= 0.02:
        return g3
    return cv2.addWeighted(frame, sat, g3, 1.0 - sat, 0)


def apply_grade(frame: np.ndarray, grade: Dict[str, Any], lut: Optional[np.ndarray] = None) -> np.ndarray:
    """LUT first, then saturation, the same order the renderer has always used."""
    lut = lut if lut is not None else tint_lut(grade)
    out = cv2.LUT(frame, lut)
    return apply_saturation(out, float(grade.get("saturation", 1.0)))


def parse_hex_bgr(color: str, default: Tuple[int, int, int] = (255, 255, 255)) -> Tuple[int, int, int]:
    """Parse '#rrggbb' to (B, G, R) uint8 tuple."""
    c = str(color or "").strip().lstrip("#")
    if len(c) == 6:
        try:
            r, g, b = int(c[0:2], 16), int(c[2:4], 16), int(c[4:6], 16)
            return (b, g, r)
        except ValueError:
            pass
    return default


def apply_duotone(
    frame: np.ndarray,
    shadow_color: str = "#09040a",
    highlight_color: str = "#ff1e6e",
    mix: float = 0.85,
) -> np.ndarray:
    """High-contrast 2-color stylised grade parameterized by shadow and highlight hex colors."""
    m = max(0.0, min(1.0, float(mix)))
    if m <= 0.01:
        return frame
    sb, sg, sr = parse_hex_bgr(shadow_color, (10, 4, 9))
    hb, hg, hr = parse_hex_bgr(highlight_color, (110, 30, 255))
    gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY).astype(np.float32) / 255.0
    # S-curve contrast boost for punchy duotone separation
    t = np.clip((gray - 0.12) / 0.76, 0.0, 1.0)
    t = t * t * (3.0 - 2.0 * t)
    sh = np.array([sb, sg, sr], dtype=np.float32)
    hi = np.array([hb, hg, hr], dtype=np.float32)
    duo = sh[None, None, :] + (hi - sh)[None, None, :] * t[..., None]
    if m >= 0.99:
        return np.clip(duo, 0, 255).astype(np.uint8)
    out = frame.astype(np.float32) * (1.0 - m) + duo * m
    return np.clip(out, 0, 255).astype(np.uint8)


def is_neutral(grade: Dict[str, Any]) -> bool:
    if not grade:
        return True
    if any(abs(float(grade.get(k, 0.0))) > 1e-3 for k in ("contrast", "crush", "lift")):
        return False
    if abs(float(grade.get("saturation", 1.0)) - 1.0) > 0.02:
        return False
    (sb, sg, sr), (hb, hg, hr) = tint_pair(grade)
    return max(abs(sb), abs(sg), abs(sr), abs(hb), abs(hg), abs(hr)) < 1e-3


# ------------------------------------------------------------------ colour statistics
def colour_stats(frames_bgr: Sequence[np.ndarray]) -> Dict[str, Any]:
    """Descriptive look statistics over a set of frames. All values are 0..1 unless noted.

    luma_p*: luma percentiles. sat_mean: mean HSV saturation. shadow/mid/high_ab: mean CIELAB
    chroma offsets (a, b) of the darkest third, middle third and brightest third of pixels,
    scaled by 1/128 so a strong tint is about 0.1.
    """
    px = np.concatenate([cv2.resize(f, (64, 36), interpolation=cv2.INTER_AREA).reshape(-1, 3) for f in frames_bgr], axis=0)
    px = px.reshape(-1, 1, 3)
    luma = (0.114 * px[:, 0, 0] + 0.587 * px[:, 0, 1] + 0.299 * px[:, 0, 2]) / 255.0
    hsv = cv2.cvtColor(px, cv2.COLOR_BGR2HSV).reshape(-1, 3)
    lab = cv2.cvtColor(px, cv2.COLOR_BGR2LAB).reshape(-1, 3).astype(np.float32) - 128.0
    q = np.percentile(luma, [1, 5, 25, 50, 75, 95, 99])
    lo, hi = np.percentile(luma, [33.3, 66.7])
    out: Dict[str, Any] = {
        "luma_p01": float(q[0]),
        "luma_p05": float(q[1]),
        "luma_p25": float(q[2]),
        "luma_p50": float(q[3]),
        "luma_p75": float(q[4]),
        "luma_p95": float(q[5]),
        "luma_p99": float(q[6]),
        "luma_std": float(luma.std()),
        "sat_mean": float(hsv[:, 1].mean() / 255.0),
    }
    for name, m in (("shadow", luma <= lo), ("mid", (luma > lo) & (luma <= hi)), ("high", luma > hi)):
        if m.sum() < 8:
            out[f"{name}_ab"] = [0.0, 0.0]
        else:
            out[f"{name}_ab"] = [float(lab[m, 1].mean() / 128.0), float(lab[m, 2].mean() / 128.0)]
    return out


def colour_stats_float(frames01_bgr: Sequence[np.ndarray]) -> Dict[str, Any]:
    """`colour_stats` for float32 BGR images in 0..1 (same quantities, no quantisation)."""
    px = np.concatenate([f.reshape(-1, 3) for f in frames01_bgr], axis=0).astype(np.float32)
    luma = 0.114 * px[:, 0] + 0.587 * px[:, 1] + 0.299 * px[:, 2]
    img = px.reshape(-1, 1, 3)
    hsv = cv2.cvtColor(img, cv2.COLOR_BGR2HSV).reshape(-1, 3)
    lab = cv2.cvtColor(img, cv2.COLOR_BGR2LAB).reshape(-1, 3)
    q = np.percentile(luma, [1, 5, 25, 50, 75, 95, 99])
    lo, hi = np.percentile(luma, [33.3, 66.7])
    out: Dict[str, Any] = {
        "luma_p01": float(q[0]), "luma_p05": float(q[1]), "luma_p25": float(q[2]), "luma_p50": float(q[3]),
        "luma_p75": float(q[4]), "luma_p95": float(q[5]), "luma_p99": float(q[6]),
        "luma_std": float(luma.std()), "sat_mean": float(hsv[:, 1].mean()),
    }
    for name, m in (("shadow", luma <= lo), ("mid", (luma > lo) & (luma <= hi)), ("high", luma > hi)):
        if m.sum() < 8:
            out[f"{name}_ab"] = [0.0, 0.0]
        else:
            out[f"{name}_ab"] = [float(lab[m, 1].mean() / 128.0), float(lab[m, 2].mean() / 128.0)]
    return out


STAT_VECTOR_KEYS = (
    "luma_p01", "luma_p05", "luma_p25", "luma_p50", "luma_p75", "luma_p95", "luma_p99", "luma_std", "sat_mean",
)


def stats_vector(stats: Dict[str, Any]) -> np.ndarray:
    v = [float(stats[k]) for k in STAT_VECTOR_KEYS]
    for name in ("shadow", "mid", "high"):
        v.extend(float(x) for x in stats[f"{name}_ab"])
    return np.asarray(v, np.float64)


# ------------------------------------------------------------------ canonical neutral image set
def neutral_images(n: int = 8, size: Tuple[int, int] = (96, 54), seed: int = 20260101) -> List[np.ndarray]:
    """Deterministic natural-ish test images: soft colour fields, soft blobs, hard-edged objects with colours
    spread over the whole range, and mild noise.

    Real footage has deep blacks, bright highlights and saturated objects, so the set spans the full tonal
    range. A grade fitted against it describes the grade relative to typical footage, not one scene. Fitted
    values are relative to this set ("canonical_neutral_v2"). For an exact match on known footage, fit
    against that footage instead."""
    rng = np.random.default_rng(seed)
    w, h = size
    out: List[np.ndarray] = []
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    for i in range(n):
        base = rng.uniform(0.18, 0.78, 3).astype(np.float32)
        grad_dir = rng.uniform(0, 2 * np.pi)
        g = (np.cos(grad_dir) * (xx / w - 0.5) + np.sin(grad_dir) * (yy / h - 0.5)) * rng.uniform(0.4, 0.9)
        img = np.stack([base[c] + g * rng.uniform(-0.5, 0.5) for c in range(3)], axis=-1)
        for _ in range(rng.integers(8, 14)):
            cx, cy = rng.uniform(0, w), rng.uniform(0, h)
            r = rng.uniform(0.05, 0.22) * w
            col = rng.uniform(0.0, 1.0, 3).astype(np.float32)
            m = np.exp(-(((xx - cx) ** 2 + (yy - cy) ** 2) / (2 * r * r)))[..., None]
            img = img * (1 - m * 0.8) + col * (m * 0.8)
        canvas = np.clip(img * 255.0, 0, 255).astype(np.uint8)
        for _ in range(int(rng.integers(30, 55))):
            col = tuple(int(c) for c in rng.integers(0, 256, 3))
            x0, y0 = int(rng.uniform(0, w)), int(rng.uniform(0, h))
            if rng.random() < 0.5:
                cv2.rectangle(canvas, (x0, y0), (x0 + int(rng.uniform(3, 14)), y0 + int(rng.uniform(3, 20))), col, -1)
            else:
                cv2.ellipse(canvas, (x0, y0), (int(rng.uniform(2, 9)), int(rng.uniform(2, 9))), float(rng.uniform(0, 180)), 0, 360, col, -1)
        noise = rng.normal(0, 3.0, canvas.shape).astype(np.float32)
        out.append(np.clip(canvas.astype(np.float32) + noise, 0, 255).astype(np.uint8))
    return out
