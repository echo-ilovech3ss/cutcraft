"""
exposure.py: adaptive per-shot exposure and grade normalisation for channel edits.

Dark TV/film sources (Daredevil, Breaking Bad night scenes) often sit at a median luma of
10-25 % (on a 0-255 scale: 25-60), while the edit channels we measured keep a frame median of about 35-40 %
and a p95 of about 80 % (see `docs/edit-channel-dna.json` -> `archetypes.*.exposure`). This stage lifts each shot
toward that target before the creative grade runs. It keeps the result cinematic:

  1. chroma denoise + shadow-weighted luma smoothing   (lifted shadows must not turn to mud)
  2. per-shot auto levels: black point to `black`, white point stretched toward `white` (gain cap)
  3. gamma so the shot's median luma lands on `target_median` (gamma bounds keep blacks dense)
  4. highlight protection: a soft shoulder above `knee`, so practicals and faces never clip
  5. local contrast: CLAHE on a downscaled luma, applied as a smooth gain map (no halo, no noise)

Stats are measured on a 1/8-size luma per frame and smoothed with an EMA that resets on a cut
(internal TV cuts inside the hook clip), so the exposure never pumps within a shot.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Any, Dict, Optional

import cv2
import numpy as np


@dataclass
class ExposureCfg:
    target_median: float = 0.36  # frame median luma (0..1) the shot is lifted toward
    target_p95: float = 0.80
    black: float = 0.025  # output black point (keeps a cinematic, dense black)
    max_gain: float = 2.6  # cap on the median lift (avoid grey, noisy soup)
    min_gamma: float = 0.42
    knee: float = 0.78  # highlight shoulder start
    clahe: float = 0.45  # 0..1 mix of the CLAHE gain map
    clahe_clip: float = 1.8
    denoise: float = 0.7  # 0..1 strength of chroma + shadow luma smoothing
    sat_comp: float = 0.35  # how much chroma follows the luma lift (0 = luma only)
    strength: float = 1.0  # 0 disables

    @staticmethod
    def from_dict(d: Optional[Dict[str, Any]], **over: Any) -> "ExposureCfg":
        c = ExposureCfg()
        for k, v in (d or {}).items():
            if hasattr(c, k) and isinstance(v, (int, float)):
                setattr(c, k, float(v))
        for k, v in over.items():
            if v is not None and hasattr(c, k):
                setattr(c, k, float(v))
        return c


def luma_stats(frame: np.ndarray) -> Dict[str, float]:
    small = cv2.resize(frame, (max(16, frame.shape[1] // 8), max(16, frame.shape[0] // 8)), interpolation=cv2.INTER_AREA)
    y = cv2.cvtColor(small, cv2.COLOR_BGR2GRAY).astype(np.float32) / 255.0
    p1, p50, p95, p995 = np.percentile(y, [1, 50, 95, 99.5])
    return {"p1": float(p1), "p50": float(p50), "p95": float(p95), "p995": float(p995), "mean": float(y.mean())}


class AdaptiveExposure:
    def __init__(self, cfg: ExposureCfg) -> None:
        self.cfg = cfg
        self.state: Optional[Dict[str, float]] = None
        self._lut: Optional[np.ndarray] = None
        self._lut_key: Optional[tuple] = None
        self._clahe = cv2.createCLAHE(clipLimit=cfg.clahe_clip, tileGridSize=(6, 6))

    # ------------------------------------------------------------------ curve
    def curve_params(self, st: Dict[str, float]) -> Dict[str, float]:
        c = self.cfg
        bp = min(st["p1"], 0.12)
        wp = max(st["p995"], bp + 0.15)
        # white point: stretch toward the target p95 but never more than 1.6x
        wp_target = max(wp, min(0.97, wp * 1.6))
        if st["p95"] > c.target_p95:
            wp_target = wp
        med_lv = (st["p50"] - bp) / max(1e-3, wp - bp)
        med_lv = min(max(med_lv, 0.01), 0.99)
        target = (c.target_median - c.black) / max(1e-3, wp_target - c.black)
        target = min(max(target, 0.05), 0.9)
        gamma = math.log(target) / math.log(med_lv) if med_lv < 0.999 else 1.0
        gamma = min(max(gamma, c.min_gamma), 1.15)
        # cap the total median lift
        out_med = c.black + (wp_target - c.black) * med_lv ** gamma
        if st["p50"] > 1e-3 and out_med / st["p50"] > c.max_gain:
            want = st["p50"] * c.max_gain
            t2 = (want - c.black) / max(1e-3, wp_target - c.black)
            gamma = min(max(math.log(max(t2, 1e-3)) / math.log(med_lv), c.min_gamma), 1.15)
        s = c.strength
        return {"bp": bp * s, "wp": 1.0 + (wp - 1.0) * s, "wpt": 1.0 + (wp_target - 1.0) * s, "gamma": 1.0 + (gamma - 1.0) * s,
                "black": c.black * s}

    def build_lut(self, p: Dict[str, float]) -> np.ndarray:
        c = self.cfg
        x = np.linspace(0.0, 1.0, 256, dtype=np.float64)
        lv = np.clip((x - p["bp"]) / max(1e-3, p["wp"] - p["bp"]), 0.0, 1.0)
        y = p["black"] + (p["wpt"] - p["black"]) * np.power(lv, p["gamma"])
        # soft highlight shoulder (Reinhard-style) above the knee, keeps faces/practicals from clipping
        k = c.knee
        over = y > k
        y[over] = k + (1.0 - k) * (1.0 - np.exp(-(y[over] - k) / (1.0 - k) * 1.25)) / (1.0 - math.exp(-1.25))
        # keep true black near black: below the input black point, fade smoothly to 0
        y = np.where(x < p["bp"], x / max(1e-3, p["bp"]) * p["black"], y)
        return np.clip(y * 255.0 + 0.5, 0, 255).astype(np.uint8)

    # ------------------------------------------------------------------ apply
    def update(self, frame: np.ndarray) -> Dict[str, float]:
        st = luma_stats(frame)
        if self.state is None or abs(st["p50"] - self.state["p50"]) > 0.10 or abs(st["p95"] - self.state["p95"]) > 0.18:
            self.state = dict(st)  # new shot: reset
        else:
            a = 0.12
            for k_ in st:
                self.state[k_] = self.state[k_] * (1 - a) + st[k_] * a
        return self.state

    def process(self, frame: np.ndarray) -> np.ndarray:
        c = self.cfg
        if c.strength <= 0.01:
            return frame
        st = self.update(frame)
        p = self.curve_params(st)
        key = tuple(round(v, 3) for v in p.values())
        if key != self._lut_key:
            self._lut = self.build_lut(p)
            self._lut_key = key
        ycc = cv2.cvtColor(frame, cv2.COLOR_BGR2YCrCb)
        Y, Cr, Cb = cv2.split(ycc)
        lift = p["gamma"] < 0.95 or p["bp"] > 0.01
        if c.denoise > 0.01 and lift:
            # chroma noise is what turns lifted shadows into mud: smooth chroma at 1/2 res
            h, w = Y.shape
            for ch in (Cr, Cb):
                sm = cv2.resize(ch, (w // 2, h // 2), interpolation=cv2.INTER_AREA)
                sm = cv2.GaussianBlur(sm, (0, 0), 1.2 * c.denoise + 0.3)
                ch[:] = cv2.resize(sm, (w, h), interpolation=cv2.INTER_LINEAR)
            # shadow-weighted luma smoothing (edge-aware enough at this radius; highlights untouched)
            blur = cv2.GaussianBlur(Y, (0, 0), 0.9 + 0.6 * c.denoise)
            wgt = np.clip(1.0 - Y.astype(np.float32) / 90.0, 0.0, 1.0) * (0.75 * c.denoise)
            Y = (Y.astype(np.float32) * (1.0 - wgt) + blur.astype(np.float32) * wgt).astype(np.uint8)
        Y2 = cv2.LUT(Y, self._lut)
        if c.clahe > 0.01:
            h, w = Y2.shape
            sw_, sh_ = max(32, w // 4), max(32, h // 4)
            small = cv2.resize(Y2, (sw_, sh_), interpolation=cv2.INTER_AREA)
            eq = self._clahe.apply(small)
            gain = (eq.astype(np.float32) + 6.0) / (small.astype(np.float32) + 6.0)
            gain = cv2.GaussianBlur(gain, (0, 0), 2.0)
            gain = 1.0 + (np.clip(gain, 0.6, 1.8) - 1.0) * c.clahe
            gain = cv2.resize(gain, (w, h), interpolation=cv2.INTER_LINEAR)
            Y2 = np.clip(Y2.astype(np.float32) * gain, 0, 255).astype(np.uint8)
        # chroma follows the lift partly, so lifted shots don't go grey
        if c.sat_comp > 0.01 and lift:
            ratio = (Y2.astype(np.float32) + 8.0) / (Y.astype(np.float32) + 8.0)
            ratio = np.clip(1.0 + (ratio - 1.0) * c.sat_comp, 1.0, 1.6)
            Cr = np.clip(128.0 + (Cr.astype(np.float32) - 128.0) * ratio, 0, 255).astype(np.uint8)
            Cb = np.clip(128.0 + (Cb.astype(np.float32) - 128.0) * ratio, 0, 255).astype(np.uint8)
        return cv2.cvtColor(cv2.merge([Y2, Cr, Cb]), cv2.COLOR_YCrCb2BGR)


def shadow_aware_sharpen(frame: np.ndarray, amount: float = 0.45, sigma: float = 1.2) -> np.ndarray:
    """Unsharp mask whose strength fades out in deep shadows (where it would only sharpen noise)."""
    blur = cv2.GaussianBlur(frame, (0, 0), sigma)
    sharp = cv2.addWeighted(frame, 1.0 + amount, blur, -amount, 0)
    y = cv2.cvtColor(blur, cv2.COLOR_BGR2GRAY).astype(np.float32)
    w = np.clip((y - 18.0) / 50.0, 0.0, 1.0)[..., None]
    return (frame.astype(np.float32) * (1.0 - w) + sharp.astype(np.float32) * w).astype(np.uint8)
