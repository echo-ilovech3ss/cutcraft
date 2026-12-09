"""
sfx.py: find sound effects in a reel and match them against an SFX library.

Detection works on a mel spectrogram (43 frames per second). The reel's mel spectrogram is compared with the
music it plays, when the track is known: the track's mel frames are warped to the reel's timeline and scaled per
band by the lowest ratio the reel reaches against them. What the reel has above that is not music. Without a
known track the background is a rolling median of the reel itself, which also keeps drum hits, so the result is
labelled as low confidence.

Matching compares the event's time-frequency patch, resampled to a fixed grid, with each library entry's patch
as a cosine between mean-removed log patches. Whoosh up and whoosh down have the same average spectrum, but their
patches point in opposite diagonal directions, so the cosine separates them. A duration factor and the closest
three candidates are reported so an unmatched effect still gets a near substitute.
"""
from __future__ import annotations

import json
import os
from dataclasses import dataclass
from typing import Dict, List, Optional, Tuple

import numpy as np
from scipy.ndimage import maximum_filter1d, uniform_filter1d

from . import features
from .signal_io import SR, load_mono

N_MELS = 40
FPS = SR / features.HOP
GRID_T = 24
MIN_EVENT_SEC = 0.04
MERGE_GAP_SEC = 0.15
MATCH_MIN = 0.45
MATCH_MIN_NO_TRACK = 0.7


NB = N_MELS + 1   # the mel bands plus one sub-bass band, because mel filters below 80 Hz are narrower than an FFT bin


def mel_of(y: np.ndarray) -> np.ndarray:
    S = features.stft_mag(y)
    M = features.mel(S, n_mels=N_MELS)
    sub = (S[:, 1:13] ** 2).sum(axis=1, keepdims=True) * 0.25
    return np.concatenate([sub, M], axis=1)


def _warp_frames(M: np.ndarray, rate: float, n_out: int, offset_frames: float) -> np.ndarray:
    """Track mel frames on the reel's timeline: reel frame i shows track frame offset + i * rate."""
    pos = offset_frames + np.arange(n_out) * rate
    pos = np.clip(pos, 0, M.shape[0] - 1.001)
    i0 = np.floor(pos).astype(int)
    f = (pos - i0)[:, None]
    return M[i0] * (1 - f) + M[i0 + 1] * f


def _cut_on_reel_timeline(n_samples: int, track: np.ndarray, start_sample: int, rate: float, margin: int = 0) -> np.ndarray:
    """Track audio from `start_sample - margin` for the length of the reel plus the margin on both sides, resampled
    so that it plays at the reel's speed."""
    from fractions import Fraction
    from scipy.signal import resample_poly

    m_src = int(round(margin * rate))
    a = start_sample - m_src
    need = int((n_samples + 2 * margin) * rate) + 16
    seg = track[max(0, a): max(0, a) + need]
    if a < 0:
        seg = np.pad(seg, (-a, 0))
    if abs(rate - 1.0) >= 0.003:
        fr = Fraction(1.0 / rate).limit_denominator(400)
        seg = resample_poly(seg, fr.numerator, fr.denominator).astype(np.float32)
    want = n_samples + 2 * margin
    if seg.size < want:
        seg = np.pad(seg, (0, want - seg.size))
    return seg[:want]


def refine_offset(reel: np.ndarray, track: np.ndarray, offset_sec: float, rate: float, window_sec: float = 0.08) -> float:
    """Sample-accurate offset by cross-correlating the reel with the track section around the estimate."""
    m = int(window_sec * SR)
    seg = _cut_on_reel_timeline(reel.size, track, int(round(offset_sec * SR)), rate, m)
    n = reel.size
    N = 1 << int(np.ceil(np.log2(seg.size + n)))
    xc = np.fft.irfft(np.fft.rfft(seg, N) * np.conj(np.fft.rfft(reel, N)), N)[: 2 * m + 1]
    lag = int(np.argmax(xc)) - m
    return offset_sec + lag / SR


def aligned_music(reel: np.ndarray, track: np.ndarray, offset_sec: float, rate: float, pitch_semitones: float) -> Optional[np.ndarray]:
    """The track's audio on the reel's timeline and sample grid, or None when the tempo changed without the pitch.

    When the reel played the track at its own speed, or sped it up by resampling (pitch moved with the tempo), the
    section is cut at the sample and resampled, so every analysis frame starts on the same sample as the reel's.
    An onset near the edge of an analysis window changes a lot when the grid shifts by a few dozen samples, and
    that mismatch left a residual at every kick."""
    if abs(rate - 1.0) < 0.003 or abs(pitch_semitones) > 0.1:
        off = refine_offset(reel, track, offset_sec, rate)
        return _cut_on_reel_timeline(reel.size, track, int(round(off * SR)), rate)
    return None


def _music_mel(reel: np.ndarray, track: np.ndarray, offset_sec: float, rate: float, pitch_semitones: float, n_frames: int):
    seg = aligned_music(reel, track, offset_sec, rate, pitch_semitones)
    if seg is not None:
        W = mel_of(seg)
        if W.shape[0] < n_frames:
            W = np.pad(W, ((0, n_frames - W.shape[0]), (0, 0)))
        return W[:n_frames], seg
    return _warp_frames(mel_of(track), rate, n_frames, offset_sec * FPS), None


@dataclass
class Residual:
    mel: np.ndarray          # [frames, mels] energy the music does not explain
    env: np.ndarray          # [frames] one number per frame, how much is left over
    source: str              # "track" or "rolling_median"
    music_gain_db: Optional[float]
    audio: Optional[np.ndarray] = None   # reel minus the aligned music, in the time domain, when it can be built


def residual(reel: np.ndarray, track: Optional[np.ndarray] = None, offset_sec: float = 0.0, rate: float = 1.0,
             pitch_semitones: float = 0.0) -> Residual:
    R = mel_of(reel)
    n = R.shape[0]
    top = float(np.percentile(R, 95)) + 1e-9
    floor = top * 1e-4
    audio = None
    if track is not None:
        W0, seg = _music_mel(reel, track, offset_sec, rate, pitch_semitones, n)
        # allow the music to wobble by a frame either way against the reel's grid when subtracting. The gain is
        # fitted on the exact frames, since the widened ones would pull the fitted gain down.
        W = maximum_filter1d(W0, size=3, axis=0, mode="nearest")
        # per band gain of the music inside the reel: a low ratio the reel reaches, since effects only add
        band_top = np.percentile(W0, 95, axis=0)
        active = band_top > 1e-3 * band_top.max()
        g = np.full(NB, np.nan)
        for b in range(NB):
            if not active[b]:
                continue
            on = W0[:, b] > 0.1 * band_top[b]
            if on.sum() > 8:
                g[b] = np.quantile((R[on, b] + floor) / (W0[on, b] + floor), 0.3)
        g_all = float(np.nanmedian(g)) if np.isfinite(g).any() else 1.0
        g = np.where(np.isfinite(g), g, g_all)
        res = np.maximum(R - 1.35 * g[None, :] * W, 0.0)
        gain_db = float(10 * np.log10(max(g_all, 1e-9)))
        src = "track"
        if seg is not None:
            k = float(reel @ seg) / (float(seg @ seg) + 1e-12)
            audio = (reel - k * seg).astype(np.float32)
    else:
        bg = np.empty_like(R)
        w = max(3, int(1.0 * FPS) | 1)
        for b in range(NB):
            bg[:, b] = _running_median(R[:, b], w)
        res = np.maximum(R - 1.8 * bg, 0.0)
        gain_db = None
        src = "rolling_median"
    scale = np.maximum(np.median(R, axis=0), 0.01 * top)
    env = np.log1p(res / scale[None, :]).sum(axis=1)
    env = uniform_filter1d(env, 2)
    return Residual(res, env.astype(np.float32), src, gain_db, audio)


def _running_median(x: np.ndarray, w: int) -> np.ndarray:
    from scipy.ndimage import median_filter

    return median_filter(x, size=w, mode="nearest")


def events_from(res: Residual) -> List[Dict]:
    """Contiguous regions where the residual envelope stays above a noise floor."""
    env = res.env
    med = float(np.median(env))
    mad = float(np.median(np.abs(env - med))) + 1e-6
    hi = med + max(6.0 * 1.4826 * mad, 0.12 * float(env.max()), 4.0)
    lo = med + max(2.5 * 1.4826 * mad, 0.03 * float(env.max()), 1.5)
    n = len(env)
    regions: List[List[int]] = []
    i = 0
    while i < n:
        if env[i] > hi:
            a = i
            while a > 0 and env[a - 1] > lo:
                a -= 1
            b = i
            while b + 1 < n and env[b + 1] > lo:
                b += 1
            regions.append([a, b])
            i = b + 1
        else:
            i += 1
    merged: List[List[int]] = []
    gap = int(MERGE_GAP_SEC * FPS)
    for a, b in regions:
        if merged and a - merged[-1][1] <= gap:
            merged[-1][1] = b
        else:
            merged.append([a, b])
    out = []
    for a, b in merged:
        dur = (b - a + 1) / FPS
        if dur < MIN_EVENT_SEC:
            continue
        seg = env[a: b + 1]
        pk = float(seg.max())
        s, e = a, b
        out.append({"t": s / FPS, "end": (e + 1) / FPS, "frames": (s, e), "peak": pk,
                    "strength": float(np.log10(1.0 + pk))})
    return out


# ---------------------------------------------------------------------------------------------------------------
# library
# ---------------------------------------------------------------------------------------------------------------
POWER = 0.3


def compress(M: np.ndarray) -> np.ndarray:
    """Power-law compression relative to the patch peak. Zeros stay zero, so clipped residual bins match silence."""
    return (M / (M.max() + 1e-12)) ** POWER


def stretch(M: np.ndarray, scale: float) -> np.ndarray:
    """Resample a [frames, bands] patch in time so it lasts `scale` times as long."""
    n = M.shape[0]
    m = max(2, int(round(n * scale)))
    pos = np.linspace(0, n - 1, m)
    i0 = np.minimum(np.floor(pos).astype(int), max(n - 2, 0))
    i1 = np.minimum(i0 + 1, n - 1)
    f = (pos - i0)[:, None]
    return M[i0] * (1 - f) + M[i1] * f


def _zn(M: np.ndarray) -> np.ndarray:
    Z = M - M.mean()
    return Z / (np.linalg.norm(Z) + 1e-9)


def trim_bounds(y: np.ndarray, db: float = -38.0) -> Tuple[int, int]:
    a = np.abs(y)
    k = a.max() if a.size else 0.0
    if k <= 0:
        return 0, y.size
    idx = np.flatnonzero(a > k * 10 ** (db / 20))
    return (int(idx[0]), int(idx[-1]) + 1) if idx.size else (0, y.size)


def trim(y: np.ndarray, db: float = -38.0) -> np.ndarray:
    a, b = trim_bounds(y, db)
    return y[a:b]


@dataclass
class LibItem:
    id: str
    kind: str
    path: str
    duration: float
    mel: np.ndarray           # compressed mel of the trimmed template [frames, bands]
    rms_db: float
    audio: Optional[np.ndarray] = None
    lead_sec: float = 0.0     # silence the trim removed from the start of the file


def descriptor(y: np.ndarray) -> Tuple[np.ndarray, float, float]:
    y = trim(y)
    M = mel_of(y)
    rms = float(20 * np.log10(np.sqrt(np.mean(y ** 2)) + 1e-9))
    return compress(M), y.size / SR, rms


def load_library(library_json: str) -> List[LibItem]:
    base = os.path.dirname(os.path.abspath(library_json))
    items = []
    for e in json.load(open(library_json)).get("items", []):
        path = e["file"] if os.path.isabs(e["file"]) else os.path.join(base, e["file"])
        if not os.path.exists(path):
            continue
        y = load_mono(path)
        p, d, rms = descriptor(y)
        items.append(LibItem(e["id"], e.get("kind", "other"), path, d, p, rms, trim(y), trim_bounds(y)[0] / SR))
    return items


def library_from_signals(bank: Dict[str, np.ndarray]) -> List[LibItem]:
    out = []
    for k, y in bank.items():
        p, d, rms = descriptor(y)
        out.append(LibItem(k, k.split("_")[0], f"synth:{k}", d, p, rms, trim(y), trim_bounds(y)[0] / SR))
    return out


def index_directory(directory: str, out_json: str, default_kind: str = "other") -> int:
    """Write a library.json that lists every wav, flac, mp3 or ogg in `directory` (not recursive)."""
    items = []
    for name in sorted(os.listdir(directory)):
        stem, ext = os.path.splitext(name)
        if ext.lower() not in (".wav", ".flac", ".mp3", ".ogg", ".m4a"):
            continue
        kind = next((k for k in ("whoosh", "boom", "drop", "riser", "sting", "hit", "impact", "glitch", "click", "swoosh")
                     if k in stem.lower()), default_kind)
        items.append({"id": stem, "file": name, "kind": kind})
    json.dump({"schema": "cutcraft.sfx-library/1", "items": items}, open(out_json, "w"), indent=2)
    return len(items)


# ---------------------------------------------------------------------------------------------------------------
# matching
# ---------------------------------------------------------------------------------------------------------------
SCALES = (0.8, 0.9, 1.0, 1.12, 1.25)


def _best_alignment(res_mel: np.ndarray, start: int, region: int, it: LibItem) -> Tuple[float, int, float]:
    """Slide the template over the residual around `start`. Returns (cosine, start frame, time scale).

    The window is as long as the longer of the template and the detected region, and the template is padded with
    silence to that length. A short template therefore cannot match one onset inside a long, different effect."""
    best = (-1.0, start, 1.0)
    for sc in SCALES:
        T = it.mel if sc == 1.0 else stretch(it.mel, sc)
        n = T.shape[0]
        L = max(n, region)
        Tp = np.zeros((L, T.shape[1]), T.dtype)
        Tp[:n] = T
        Tz = _zn(Tp)
        for lag in range(-int(min(0.5 * n, 0.9 * FPS)) - 4, 9):
            a = start + lag
            if a < 0 or a + L > res_mel.shape[0]:
                continue
            W = compress(res_mel[a: a + L])
            v = float((_zn(W) * Tz).sum())
            if v > best[0]:
                best = (v, a, sc)
    return best


def _score(cos: float, ev_dur: float, it: LibItem, sc: float) -> float:
    ratio = max(ev_dur, 0.05) / max(it.duration * sc, 0.05)
    dur = float(np.exp(-1.0 * abs(np.log(ratio))))
    return max(0.0, cos) * (0.6 + 0.4 * dur)


def match_events(res: Residual, events: List[Dict], library: List[LibItem], min_score: float = MATCH_MIN) -> List[Dict]:
    out = []
    for ev in events:
        a, b = ev["frames"]
        dur = ev["end"] - ev["t"]
        ranked = []
        for it in library:
            cos, at, sc = _best_alignment(res.mel, a, b - a + 3, it)
            ranked.append((_score(cos, dur, it, sc), it, at, sc))
        ranked.sort(key=lambda r: -r[0])
        closest = [{"id": it.id, "kind": it.kind, "score": round(s, 3), "file": it.path} for s, it, _, _ in ranked[:3]]
        rec = {"t": round(ev["t"], 3), "end": round(ev["end"], 3), "strength": round(ev["strength"], 3), "match": None,
               "closest": closest}
        if ranked and ranked[0][0] >= min_score:
            s, it, at, sc = ranked[0]
            rec["t"] = round(at / FPS, 3)
            rec["end"] = round(at / FPS + it.duration * sc, 3)
            rec["match"] = {"id": it.id, "kind": it.kind, "score": round(s, 3), "file": it.path, "time_scale": sc}
        out.append(rec)
    return out


def _refine_with_audio(rec: Dict, it: LibItem, res_audio: np.ndarray, span: float = 0.07) -> None:
    """Move a matched effect to the sample where the library audio best fits the music-free reel audio, and
    measure how loud the reel plays it relative to the library file."""
    tpl = it.audio
    if tpl is None or tpl.size < 64:
        return
    lo = max(0, int((rec["t"] - span) * SR))
    hi = min(res_audio.size, int((rec["t"] + span) * SR) + tpl.size)
    seg = res_audio[lo:hi]
    if seg.size < tpl.size:
        return
    N = 1 << int(np.ceil(np.log2(seg.size + tpl.size)))
    xc = np.fft.irfft(np.fft.rfft(seg, N) * np.conj(np.fft.rfft(tpl, N)), N)[: seg.size - tpl.size + 1]
    csum = np.concatenate([[0.0], np.cumsum(seg.astype(np.float64) ** 2)])
    energy = csum[tpl.size:] - csum[: len(csum) - tpl.size]
    ncc = xc / (np.sqrt(energy[: xc.size] * float(tpl @ tpl)) + 1e-9)
    k = int(np.argmax(ncc))
    if ncc[k] < 0.3:
        return
    rec["t"] = round((lo + k) / SR, 4)
    rec["end"] = round((lo + k + tpl.size) / SR, 4)
    g = float(xc[k]) / (float(tpl @ tpl) + 1e-12)
    rec["gain_db"] = round(20 * float(np.log10(abs(g) + 1e-9)), 2)
    rec["sample_fit"] = round(float(ncc[k]), 3)
    # where the whole library file would start so that its audible part lands on the same sample
    rec["file_t"] = round((lo + k) / SR - it.lead_sec, 4)


def analyze(reel: np.ndarray, library: List[LibItem], track: Optional[np.ndarray] = None, offset_sec: float = 0.0,
            rate: float = 1.0, pitch_semitones: float = 0.0, out_dir: Optional[str] = None) -> Dict:
    """Detect and match the sound effects in `reel`.

    With `out_dir`, an effect that matched nothing in the library is cut out of the music-free audio and saved as a
    wav, so the edit can reuse the exact sound the reference used."""
    from .signal_io import write_wav

    res = residual(reel, track, offset_sec, rate, pitch_semitones)
    ev = events_from(res)
    # Without a known track the residual still holds drum hits and other repeating sounds, so a match has to be
    # a clear one.
    recs = match_events(res, ev, library, min_score=MATCH_MIN if res.source == "track" else MATCH_MIN_NO_TRACK)
    by_id = {it.id: it for it in library}
    for i, rec in enumerate(recs):
        if rec["match"] and res.audio is not None:
            _refine_with_audio(rec, by_id[rec["match"]["id"]], res.audio)
        elif rec["match"] is None and res.audio is not None and out_dir:
            os.makedirs(out_dir, exist_ok=True)
            a = max(0, int((rec["t"] - 0.02) * SR))
            b = min(res.audio.size, int((rec["end"] + 0.1) * SR))
            path = os.path.join(out_dir, f"event_{i:02d}.wav")
            write_wav(path, res.audio[a:b])
            rec["clip"] = path
            rec["clip_start"] = round(a / SR, 4)
    return {"source": res.source, "music_gain_db": None if res.music_gain_db is None else round(res.music_gain_db, 2),
            "isolated_audio": res.audio is not None, "events": recs}
