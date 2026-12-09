"""
synth.py: deterministic synthetic music and sound effects.

Used by the tests and by the sfx library indexer's built-in fallbacks. The music has a chord progression, a
melody, drums and a section change, so different seeds give different songs with the same loudness and tempo.
"""
from __future__ import annotations

from typing import Dict, List, Tuple

import numpy as np

from .signal_io import SR

_ROOTS = [57, 53, 48, 55, 52, 50, 45, 59]   # A3 F3 C3 G3 E3 D3 A2 B3
_MINOR = [0, 3, 7]
_MAJOR = [0, 4, 7]


def _tone(freq: float, dur: float, sr: int = SR, harmonics=(1.0, 0.5, 0.25)) -> np.ndarray:
    t = np.arange(int(dur * sr)) / sr
    y = sum(a * np.sin(2 * np.pi * freq * (i + 1) * t) for i, a in enumerate(harmonics))
    env = np.minimum(1.0, t / 0.01) * np.exp(-t * 1.6)
    return (y * env).astype(np.float32)


def music(seed: int, dur: float = 90.0, bpm: float = 120.0, sr: int = SR) -> np.ndarray:
    rng = np.random.default_rng(seed)
    n = int(dur * sr)
    out = np.zeros(n, np.float32)
    beat = 60.0 / bpm
    prog = [int(rng.integers(0, len(_ROOTS))) for _ in range(4)]
    prog_b = [int(rng.integers(0, len(_ROOTS))) for _ in range(4)]
    scale = np.array([0, 2, 3, 5, 7, 8, 10, 12]) if rng.random() < 0.5 else np.array([0, 2, 4, 5, 7, 9, 11, 12])
    drop = dur * 0.5
    bar = 0
    t = 0.0
    while t < dur - 0.1:
        section_b = t >= drop
        roots = prog_b if section_b else prog
        root = _ROOTS[roots[bar % 4]]
        chord = [root + o for o in (_MAJOR if (root + bar) % 2 else _MINOR)]
        for i, note in enumerate(chord):
            f = 440.0 * 2 ** ((note - 69) / 12.0)
            seg = _tone(f, 4 * beat, sr)
            a = int(t * sr)
            b = min(n, a + seg.size)
            out[a:b] += 0.18 * seg[: b - a]
        # melody: eight notes per bar from the scale, a fixed pattern per seed
        for k in range(8):
            degree = int(rng.integers(0, len(scale)))
            note = root + 12 + int(scale[degree])
            f = 440.0 * 2 ** ((note - 69) / 12.0)
            seg = _tone(f, beat * 0.5, sr, (1.0, 0.3, 0.1))
            a = int((t + k * beat / 2) * sr)
            b = min(n, a + seg.size)
            if a < n:
                out[a:b] += 0.22 * seg[: b - a]
        t += 4 * beat
        bar += 1
    # drums
    kt = np.arange(int(0.25 * sr)) / sr
    kick = (np.sin(2 * np.pi * (140 * np.exp(-kt * 22) + 45) * kt) * np.exp(-kt * 14)).astype(np.float32)
    ht = np.arange(int(0.05 * sr)) / sr
    hat = (rng.normal(0, 1, ht.size) * np.exp(-ht * 90)).astype(np.float32) * 0.25
    b = 0
    while b * beat < dur - 0.3:
        i = int(b * beat * sr)
        seg = kick[: max(0, min(kick.size, n - i))]
        out[i: i + seg.size] += 0.7 * seg
        j = int((b + 0.5) * beat * sr)
        seg = hat[: max(0, min(hat.size, n - j))]
        out[j: j + seg.size] += seg
        b += 1
    return np.clip(out * 0.8, -1, 1)


def _swept_noise(dur: float, f0: float, f1: float, width: float = 0.55, sr: int = SR, seed: int = 0) -> np.ndarray:
    """White noise through a band-pass whose centre moves from f0 to f1 on a log scale, like a real whoosh."""
    from scipy.signal import istft, stft

    rng = np.random.default_rng(seed)
    x = rng.normal(0, 1, int(dur * sr)).astype(np.float32)
    f, t, Z = stft(x, sr, nperseg=1024, noverlap=768)
    centre = f0 * (f1 / f0) ** np.clip(t / max(t[-1], 1e-6), 0, 1)
    lf = np.log2(np.maximum(f, 20.0))[:, None]
    g = np.exp(-0.5 * ((lf - np.log2(centre)[None, :]) / width) ** 2)
    _, y = istft(Z * g, sr, nperseg=1024, noverlap=768)
    y = y[: x.size].astype(np.float32)
    return np.pad(y, (0, max(0, x.size - y.size)))


def sfx_bank(sr: int = SR) -> Dict[str, np.ndarray]:
    """Six distinct effects: whoosh up, whoosh down, sub boom, riser, punch, glitch."""
    rng = np.random.default_rng(11)
    out: Dict[str, np.ndarray] = {}
    d = 0.45
    t = np.arange(int(d * sr)) / sr
    env = np.sin(np.pi * np.minimum(t / d, 1.0)) ** 1.5
    out["whoosh_up"] = _swept_noise(d, 250, 6000, seed=1) * env[: int(d * sr)]
    out["whoosh_down"] = _swept_noise(d, 6000, 250, seed=2) * env[: int(d * sr)]
    t = np.arange(int(0.9 * sr)) / sr
    out["sub_boom"] = (np.sin(2 * np.pi * (60 * np.exp(-t * 2.5) + 25) * t) * np.exp(-t * 3.0)).astype(np.float32)
    d = 1.4
    n = int(d * sr)
    t = np.arange(n) / sr
    out["riser"] = _swept_noise(d, 300, 7000, width=0.7, seed=3)[:n] * (0.25 + 0.75 * (t / d) ** 1.5)
    t = np.arange(int(0.2 * sr)) / sr
    out["punch"] = ((rng.normal(0, 1, t.size) * 0.6 + np.sin(2 * np.pi * 110 * t) * 0.8) * np.exp(-t * 28)).astype(np.float32)
    g = np.zeros(int(0.35 * sr), np.float32)
    for k in range(7):
        a = int(rng.uniform(0, 0.3) * sr)
        dd = int(rng.uniform(0.005, 0.03) * sr)
        from scipy.signal import butter, sosfilt

        lo = 600.0 * (1 + k)
        sos = butter(2, [lo, min(lo * 2.2, sr / 2 - 100)], btype="band", fs=sr, output="sos")
        burst = sosfilt(sos, rng.normal(0, 1, dd)).astype(np.float32)
        g[a: a + burst.size] += burst * 3.0
    out["glitch"] = g
    for k in out:
        out[k] = (out[k] / max(1e-6, float(np.abs(out[k]).max()))).astype(np.float32)
    return out


def mix_in(bed: np.ndarray, clip: np.ndarray, at_sec: float, gain_db: float, sr: int = SR) -> None:
    a = int(at_sec * sr)
    b = min(bed.size, a + clip.size)
    if a < bed.size:
        bed[a:b] += clip[: b - a] * (10 ** (gain_db / 20.0))
