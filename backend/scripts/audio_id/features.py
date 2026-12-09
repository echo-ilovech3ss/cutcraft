"""
features.py: STFT, chroma, onset envelope, mel spectrogram and harmonic/percussive split in numpy and scipy.

No librosa. Every function takes mono float32 audio at SR and returns arrays with time on axis 0.
"""
from __future__ import annotations

from functools import lru_cache
from typing import Tuple

import numpy as np
from scipy.ndimage import median_filter

from .signal_io import SR

N_FFT = 2048
HOP = 512


def stft_mag(y: np.ndarray, n_fft: int = N_FFT, hop: int = HOP) -> np.ndarray:
    """Magnitude spectrogram [frames, bins]."""
    if y.size < n_fft:
        y = np.pad(y, (0, n_fft - y.size))
    win = np.hanning(n_fft).astype(np.float32)
    n = 1 + (y.size - n_fft) // hop
    idx = np.arange(n_fft)[None, :] + hop * np.arange(n)[:, None]
    return np.abs(np.fft.rfft(y[idx] * win, axis=1)).astype(np.float32)


@lru_cache(maxsize=8)
def _chroma_map(n_fft: int, sr: int, tuning_bins: int = 12) -> np.ndarray:
    """[bins, 12] soft assignment of FFT bins (65 Hz to 2 kHz) to pitch classes."""
    freqs = np.fft.rfftfreq(n_fft, 1.0 / sr)
    m = np.zeros((freqs.size, 12), np.float32)
    ok = (freqs >= 65.0) & (freqs <= 2000.0)
    midi = 69.0 + 12.0 * np.log2(np.maximum(freqs, 1e-6) / 440.0)
    pc = np.mod(midi, 12.0)
    for k in np.flatnonzero(ok):
        lo = int(np.floor(pc[k])) % 12
        hi = (lo + 1) % 12
        frac = pc[k] - np.floor(pc[k])
        w = 1.0 / (1.0 + 0.0 * midi[k])
        m[k, lo] += (1.0 - frac) * w
        m[k, hi] += frac * w
    return m


def chroma(y: np.ndarray, sr: int = SR, hop: int = 2048, n_fft: int = 4096) -> np.ndarray:
    """L2-normalised chroma [frames, 12] with log compression, at sr / hop frames per second."""
    S = stft_mag(y, n_fft, hop) ** 2
    C = S @ _chroma_map(n_fft, sr)
    C = np.log1p(30.0 * C / (C.max() + 1e-9))
    # smooth over three frames so a note's onset does not decide the frame
    C = (np.roll(C, 1, axis=0) * 0.25 + C * 0.5 + np.roll(C, -1, axis=0) * 0.25)
    n = np.linalg.norm(C, axis=1, keepdims=True)
    return (C / np.maximum(n, 1e-6)).astype(np.float32)


def onset_env(y: np.ndarray, hop: int = HOP) -> np.ndarray:
    """Spectral flux of the log magnitude spectrogram, one value per hop."""
    S = np.log1p(30.0 * stft_mag(y, hop=hop))
    d = np.maximum(S[1:] - S[:-1], 0.0).sum(axis=1)
    d = np.concatenate([[0.0], d])
    return (d / (d.max() + 1e-9)).astype(np.float32)


@lru_cache(maxsize=8)
def _mel_fb(n_fft: int, sr: int, n_mels: int) -> np.ndarray:
    def hz2mel(h):
        return 2595.0 * np.log10(1.0 + h / 700.0)

    def mel2hz(m):
        return 700.0 * (10 ** (m / 2595.0) - 1.0)

    freqs = np.fft.rfftfreq(n_fft, 1.0 / sr)
    pts = mel2hz(np.linspace(hz2mel(40.0), hz2mel(sr / 2 - 100), n_mels + 2))
    fb = np.zeros((n_mels, freqs.size), np.float32)
    for i in range(n_mels):
        l, c, r = pts[i], pts[i + 1], pts[i + 2]
        up = (freqs - l) / max(c - l, 1e-6)
        down = (r - freqs) / max(r - c, 1e-6)
        fb[i] = np.maximum(0.0, np.minimum(up, down))
    fb /= np.maximum(fb.sum(axis=1, keepdims=True), 1e-9)
    return fb


def mel(S_mag: np.ndarray, sr: int = SR, n_fft: int = N_FFT, n_mels: int = 40) -> np.ndarray:
    """Mel power spectrogram [frames, n_mels] from a magnitude spectrogram."""
    return (S_mag ** 2) @ _mel_fb(n_fft, sr, n_mels).T


def hpss(S_mag: np.ndarray, k: int = 17) -> Tuple[np.ndarray, np.ndarray]:
    """Median-filter split of a magnitude spectrogram into harmonic (smooth in time) and percussive (smooth in
    frequency) parts, with soft masks."""
    H = median_filter(S_mag, size=(k, 1), mode="nearest")
    P = median_filter(S_mag, size=(1, k), mode="nearest")
    eps = 1e-9
    mh = H ** 2 / (H ** 2 + P ** 2 + eps)
    return S_mag * mh, S_mag * (1.0 - mh)


def frames_per_sec(sr: int = SR, hop: int = HOP) -> float:
    return sr / hop
