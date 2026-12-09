"""
align.py: find which section of a full music track a reel plays, and at what speed.

Method. Both signals become centred chroma sequences (about 10.8 frames per second). The reel's chroma is
resampled in time for each candidate playback rate and slid over the track with an FFT cross-correlation that
sums over the 12 pitch classes. Chroma is centred before normalising, so unrelated music scores near zero and a
true match scores well above it. Two pitch hypotheses are tried per rate, "speed" (the reel was resampled, so
the pitch moved with the tempo) and "stretch" (tempo changed, pitch kept). The best coarse hit is refined on the
onset envelope at 43 frames per second and the peak is interpolated to a fraction of a frame.

Confidence is the z-score of the best peak against every other lag at that rate, plus the margin over the best
peak found anywhere else in the track. A wrong track gives both a low score and a small margin.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, asdict
from typing import Dict, List, Optional

import numpy as np

from . import features
from .signal_io import SR

CH_HOP = 2048
CH_FPS = SR / CH_HOP
ENV_HOP = features.HOP
ENV_FPS = SR / ENV_HOP

RATES = sorted({1.0} | {round(0.75 * (1.0 + 0.0125) ** i, 4) for i in range(0, 48)})  # 0.75 to about 1.35
MIN_Z = 6.0
MIN_SCORE = 0.30
MIN_MARGIN = 0.06


@dataclass
class Match:
    matched: bool
    offset_sec: float          # where the reel's t = 0 falls in the full track
    rate: float                # track seconds that pass per reel second
    pitch_semitones: float     # how far the reel's pitch moved against the track
    score: float               # mean chroma cosine over the reel
    z: float
    margin: float
    section_start: float
    section_end: float
    reason: str = ""

    def to_json(self) -> Dict:
        return {k: (round(v, 4) if isinstance(v, float) else v) for k, v in asdict(self).items()}


def _centred(C: np.ndarray) -> np.ndarray:
    C = C - C.mean(axis=1, keepdims=True)
    n = np.linalg.norm(C, axis=1, keepdims=True)
    return (C / np.maximum(n, 1e-6)).astype(np.float32)


def _rotate_frac(C: np.ndarray, semis: float) -> np.ndarray:
    k = math.floor(semis)
    f = semis - k
    a = np.roll(C, k, axis=1)
    if f < 1e-3:
        return a
    out = (1.0 - f) * a + f * np.roll(C, k + 1, axis=1)
    return _centred(out)


def _warp(X: np.ndarray, rate: float) -> np.ndarray:
    """Resample frames so that the reel plays `rate` track-seconds per reel-second."""
    n = X.shape[0]
    m = max(2, int(n * rate))
    pos = np.arange(m) / rate
    pos = np.minimum(pos, n - 1.001)
    i0 = np.floor(pos).astype(int)
    f = (pos - i0)[:, None].astype(np.float32)
    return X[i0] * (1.0 - f) + X[i0 + 1] * f


def _xcorr(T: np.ndarray, R: np.ndarray) -> np.ndarray:
    """Mean row dot product of R against T at every lag where R fits inside T."""
    n, m = R.shape[0], T.shape[0]
    if n > m:
        return np.zeros(0, np.float32)
    N = 1 << int(np.ceil(np.log2(m + n)))
    acc = np.zeros(m - n + 1, np.float64)
    for c in range(12):
        a = np.fft.rfft(T[:, c], N)
        b = np.fft.rfft(R[::-1, c], N)
        acc += np.fft.irfft(a * b, N)[n - 1: m]
    return (acc / n).astype(np.float32)


def _parabolic(y: np.ndarray, i: int) -> float:
    if i <= 0 or i >= len(y) - 1:
        return float(i)
    a, b, c = float(y[i - 1]), float(y[i]), float(y[i + 1])
    d = a - 2 * b + c
    return float(i) if abs(d) < 1e-12 else i + 0.5 * (a - c) / d


def locate(reel: np.ndarray, track: np.ndarray, rates: Optional[List[float]] = None) -> Match:
    """Find the reel's music inside `track`. Both are mono float32 at SR."""
    reel_dur = reel.size / SR
    track_dur = track.size / SR
    Rc = _centred(features.chroma(reel, hop=CH_HOP))
    Tc = _centred(features.chroma(track, hop=CH_HOP))
    best = None  # (score, rate, pitch_mode, lag_frames, scores_at_rate)
    for rate in rates or RATES:
        if reel_dur * rate > track_dur + 1.0:
            continue
        Rw = _warp(Rc, rate)
        if Rw.shape[0] > Tc.shape[0]:
            continue
        semis = 12.0 * math.log2(rate)
        for mode, s in (("stretch", 0.0), ("speed", semis)):
            if mode == "speed" and abs(semis) < 0.15:
                continue
            # a faster reel sounds higher, so move its pitch classes back down before comparing
            Rr = Rw if s == 0.0 else _rotate_frac(Rw, -s)
            sc = _xcorr(Tc, Rr)
            if sc.size == 0:
                continue
            i = int(np.argmax(sc))
            if best is None or sc[i] > best[0]:
                best = (float(sc[i]), rate, mode, i, sc, s)
    if best is None:
        return Match(False, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, "the reel is longer than the track at every rate")
    score, rate, mode, lag, sc, semis = best
    mu, sd = float(sc.mean()), float(sc.std() + 1e-9)
    z = (score - mu) / sd
    mask = np.ones(sc.size, bool)
    mask[max(0, lag - 6): lag + 7] = False
    margin = score - float(sc[mask].max()) if mask.any() else score
    peak = _parabolic(sc, lag)
    offset = peak / CH_FPS
    # refine on the onset envelope, which is not tied to the chroma frame grid
    offset = _refine(reel, track, offset, rate, mode, reel_dur)
    ok = z >= MIN_Z and score >= MIN_SCORE and margin >= MIN_MARGIN
    why = ""
    if not ok:
        why = f"weak match (score {score:.2f}, z {z:.1f}, margin {margin:.2f})"
    return Match(
        matched=ok, offset_sec=offset, rate=rate, pitch_semitones=(semis if mode == "speed" else 0.0),
        score=score, z=z, margin=margin, section_start=offset, section_end=offset + reel_dur * rate, reason=why,
    )


def _refine(reel: np.ndarray, track: np.ndarray, coarse: float, rate: float, mode: str, reel_dur: float) -> float:
    er = features.onset_env(reel)
    et = features.onset_env(track)
    # the reel's envelope sampled at track speed
    n = int(er.size * rate)
    pos = np.minimum(np.arange(n) / rate, er.size - 1.001)
    i0 = np.floor(pos).astype(int)
    ew = er[i0] * (1 - (pos - i0)) + er[i0 + 1] * (pos - i0)
    ew = ew - ew.mean()
    lo = int(max(0.0, coarse - 0.35) * ENV_FPS)
    hi = int((coarse + 0.35) * ENV_FPS)
    best_v, best_k = -1e9, None
    vals = []
    for k in range(lo, hi + 1):
        seg = et[k: k + ew.size]
        if seg.size < ew.size * 0.9:
            vals.append(-1e9)
            continue
        e = ew[: seg.size]
        s = seg - seg.mean()
        v = float((e * s).sum() / (np.linalg.norm(e) * np.linalg.norm(s) + 1e-9))
        vals.append(v)
        if v > best_v:
            best_v, best_k = v, k
    if best_k is None or best_v < 0.1:
        return coarse
    arr = np.array(vals)
    j = best_k - lo
    return (lo + _parabolic(arr, j)) / ENV_FPS
