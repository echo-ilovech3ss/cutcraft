"""
cuts.py: shot boundaries at the reel's native frame rate.

A boundary is a change of picture content, not a change of brightness. Two frames are compared with a
shake-tolerant structural similarity: both are high-passed (so a flash, a dip or a grade does not
matter) and the centre of one is template-matched inside the other (so a shake or a zoom punch does
not matter). Frames with no structure (full white, full black) and impact frames (threshold black and
white) are skipped and bridged.

Dissolves change content over several frames, so no single step looks like a cut. They are found by
comparing a frame with the frame `reach` steps later and fitting a blend weight per frame.
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import List, Optional, Tuple

import cv2
import numpy as np

from .features import Features

CUT_SIM = 0.33          # structural similarity below this between consecutive structured frames is a cut
MIN_STRUCT_STD = 3.0
_HP_SIGMA = 4.0


@dataclass
class Boundary:
    frame: int                  # first frame of the new shot (first blended frame for a dissolve)
    kind: str                   # "cut" or "dissolve"
    end_frame: Optional[int] = None   # dissolve only: first frame that is pure new content
    score: float = 1.0          # 1 - similarity across the boundary


def impact_mask(f: Features) -> np.ndarray:
    """Threshold black-and-white frames: both extremes present, almost no chroma."""
    both = (f.dark_frac > 0.08) & (f.bright_frac > 0.08)
    return both & ((f.dark_frac + f.bright_frac) > 0.9) & (f.chroma < 0.04)


class Similarity:
    """Pairwise structural similarity over the high-passed central band of the thumbnails."""

    def __init__(self, f: Features) -> None:
        t = f.thumbs.astype(np.float32)
        h = t.shape[1]
        t = t[:, int(h * 0.12): int(h * 0.88), :]
        self.raw = t
        self.hp = np.stack([x - cv2.GaussianBlur(x, (0, 0), _HP_SIGMA) for x in t])
        self.valid = (t.reshape(t.shape[0], -1).std(axis=1) > MIN_STRUCT_STD) & (f.luma_std > MIN_STRUCT_STD) & ~impact_mask(f)
        self._m = max(2, int(round(t.shape[2] * 0.08)))

    def _mt(self, a: np.ndarray, b: np.ndarray) -> float:
        m = self._m
        h, w = a.shape
        tpl = a[m:h - m, m:w - m]
        if float(tpl.std()) < 1e-3 or float(b.std()) < 1e-3:
            return 0.0
        r = cv2.matchTemplate(b, tpl, cv2.TM_CCOEFF_NORMED)
        v = float(r.max())
        return v if np.isfinite(v) else 0.0

    def sim(self, i: int, j: int) -> float:
        a, b = self.hp[i], self.hp[j]
        return max(self._mt(a, b), self._mt(b, a))


def hard_cuts(f: Features, S: Similarity) -> List[Boundary]:
    out: List[Boundary] = []
    prev = -1
    for i in range(f.n):
        if not S.valid[i]:
            continue
        if prev >= 0:
            s = S.sim(prev, i)
            if s < CUT_SIM:
                # the first frame that no longer belongs to the old shot
                out.append(Boundary(frame=prev + 1, kind="cut", score=1.0 - s))
        prev = i
    return out


def dissolves(f: Features, S: Similarity, cuts: List[Boundary], max_len_sec: float = 1.0) -> List[Boundary]:
    n, fps = f.n, f.fps
    reach = max(4, int(round(max_len_sec * fps * 0.5)))
    cut_frames = sorted(b.frame for b in cuts)

    def has_cut(lo: int, hi: int) -> bool:
        return any(lo < c <= hi for c in cut_frames)

    differs = np.zeros(n, bool)
    for i in range(0, n - reach):
        j = i + reach
        if not (S.valid[i] and S.valid[j]) or has_cut(i, j):
            continue
        differs[i] = S.sim(i, j) < CUT_SIM
    out: List[Boundary] = []
    i = 0
    while i < n:
        if not differs[i]:
            i += 1
            continue
        k = i
        while k + 1 < n and differs[k + 1]:
            k += 1
        lo, hi = i, k + reach
        # blend weight of every frame between the anchors, in raw (linear) pixel space
        a_vec = S.raw[lo].reshape(-1)
        b_vec = S.raw[hi].reshape(-1)
        d = b_vec - a_vec
        den = float(np.dot(d, d)) + 1e-6
        idx = np.arange(lo, hi + 1)
        alpha = np.array([
            float(np.clip(np.dot(S.raw[q].reshape(-1) - a_vec, d) / den, 0.0, 1.0)) if S.valid[q] else np.nan for q in idx
        ])
        ok = ~np.isnan(alpha)
        starts = idx[ok & (alpha > 0.04)]
        ends = idx[ok & (alpha > 0.92)]
        if starts.size and ends.size:
            s, e = int(starts[0]), int(ends[0])
            if e - s >= 2:
                out.append(Boundary(frame=s, kind="dissolve", end_frame=e, score=0.5))
        i = hi + 1
    return out


def detect(f: Features, S: Optional[Similarity] = None) -> List[Boundary]:
    S = S or Similarity(f)
    cuts = hard_cuts(f, S)
    dis = dissolves(f, S, cuts)
    return sorted(cuts + dis, key=lambda b: b.frame)


def shots_from(boundaries: List[Boundary], n: int) -> List[Tuple[int, int]]:
    """[(start_frame, end_frame_exclusive)] covering the whole reel."""
    starts = sorted(set([0] + [b.frame for b in boundaries if 0 < b.frame < n]))
    return [(s, starts[k + 1] if k + 1 < len(starts) else n) for k, s in enumerate(starts)]
