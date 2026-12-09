"""
signal_io.py: decode audio to mono float32 with ffmpeg, and measure integrated loudness.
"""
from __future__ import annotations

import json
import re
import subprocess
from typing import Optional, Tuple

import numpy as np

SR = 22050


def load_mono(path: str, sr: int = SR, start: Optional[float] = None, dur: Optional[float] = None) -> np.ndarray:
    cmd = ["ffmpeg", "-v", "error", "-nostdin"]
    if start:
        cmd += ["-ss", f"{start:.3f}"]
    cmd += ["-i", path]
    if dur:
        cmd += ["-t", f"{dur:.3f}"]
    cmd += ["-vn", "-ac", "1", "-ar", str(sr), "-f", "f32le", "-"]
    buf = subprocess.run(cmd, check=True, capture_output=True, timeout=600).stdout
    return np.frombuffer(buf, np.float32).copy()


def duration_sec(path: str) -> float:
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", path],
        check=True, capture_output=True, text=True, timeout=60,
    ).stdout.strip()
    return float(out or 0.0)


def has_audio(path: str) -> bool:
    out = subprocess.run(
        ["ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_type", "-of", "csv=p=0", path],
        capture_output=True, text=True, timeout=60,
    ).stdout
    return "audio" in out


def loudness(path: str, start: Optional[float] = None, dur: Optional[float] = None) -> Optional[dict]:
    """Integrated loudness (LUFS), true peak (dBTP) and range (LU) through ffmpeg's loudnorm analysis pass."""
    cmd = ["ffmpeg", "-nostdin", "-hide_banner"]
    if start:
        cmd += ["-ss", f"{start:.3f}"]
    cmd += ["-i", path]
    if dur:
        cmd += ["-t", f"{dur:.3f}"]
    cmd += ["-vn", "-af", "loudnorm=I=-14:TP=-1:LRA=11:print_format=json", "-f", "null", "-"]
    try:
        err = subprocess.run(cmd, capture_output=True, text=True, timeout=300).stderr
    except Exception:
        return None
    m = re.search(r"\{[^{}]*\"input_i\"[^{}]*\}", err, re.S)
    if not m:
        return None
    try:
        j = json.loads(m.group(0))
        lufs = float(j["input_i"])
        if lufs < -70:
            return None
        return {"lufs": lufs, "true_peak_db": float(j["input_tp"]), "range_lu": float(j["input_lra"])}
    except Exception:
        return None


def write_wav(path: str, y: np.ndarray, sr: int = SR) -> None:
    import soundfile as sf

    sf.write(path, np.clip(y, -1.0, 1.0), sr, subtype="PCM_16")
