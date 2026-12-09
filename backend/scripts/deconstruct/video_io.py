"""
video_io.py: probe a reference reel and stream its frames at the native frame rate.

Frames are never resampled to a fixed analysis rate. A 24 fps reel is read at 24 fps, a 60 fps reel
at 60 fps. A variable-frame-rate file is first converted to constant frame rate at its dominant
rate, because every timing in the Edit DNA is `frame / fps`.
"""
from __future__ import annotations

import json
import subprocess
from dataclasses import dataclass
from typing import Iterator, Optional, Tuple

import numpy as np

# Rates that real files report. A measured rate within 0.6 % of one of these snaps to it.
_COMMON_FPS = (23.976, 24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0, 90.0, 120.0)


@dataclass
class Probe:
    path: str
    width: int
    height: int
    fps: float
    duration_sec: float
    frame_count: int
    vfr: bool
    has_audio: bool
    rotation: int = 0

    @property
    def aspect(self) -> str:
        w, h = self.width, self.height
        r = w / max(1, h)
        for name, val in (("9:16", 9 / 16), ("4:5", 4 / 5), ("1:1", 1.0), ("16:9", 16 / 9), ("3:4", 3 / 4), ("4:3", 4 / 3)):
            if abs(r - val) < 0.02:
                return name
        return f"{w}:{h}"


def _run(cmd, timeout: int = 120) -> str:
    return subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=timeout).stdout


def _snap_fps(fps: float) -> float:
    """Nearest common rate when the measured one is within 0.25 %, else the measured rate."""
    best = min(_COMMON_FPS, key=lambda c: abs(fps - c) / c)
    if abs(fps - best) / best < 0.0025:
        return best
    return round(fps, 3)


def probe(path: str) -> Probe:
    info = json.loads(
        _run(["ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", path])
    )
    v = next((s for s in info["streams"] if s.get("codec_type") == "video"), None)
    if v is None:
        raise ValueError(f"no video stream in {path}")
    has_audio = any(s.get("codec_type") == "audio" for s in info["streams"])
    w, h = int(v["width"]), int(v["height"])
    rotation = 0
    for sd in v.get("side_data_list") or []:
        if "rotation" in sd:
            rotation = int(round(float(sd["rotation"]))) % 360
    rotation = rotation or int(round(float((v.get("tags") or {}).get("rotate", 0) or 0))) % 360
    if rotation in (90, 270):
        w, h = h, w

    # Frame timestamps decide the rate and whether the file is variable-frame-rate.
    pts = _run(
        ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time,best_effort_timestamp_time",
         "-of", "csv=p=0", path],
        timeout=300,
    )
    times = []
    for line in pts.splitlines():
        first = line.split(",")[0].strip()
        try:
            times.append(float(first))
        except ValueError:
            continue
    times_arr = np.sort(np.asarray(times, np.float64))
    dur = float(info.get("format", {}).get("duration") or 0.0)
    if times_arr.size >= 3:
        dt = np.diff(times_arr)
        dt = dt[dt > 1e-6]
        med = float(np.median(dt)) if dt.size else 1 / 30.0
        fps = _snap_fps(1.0 / med)
        vfr = bool(dt.size and (np.percentile(dt, 95) > 1.5 * med or np.percentile(dt, 5) < 0.6 * med))
        n = int(times_arr.size)
        if dur <= 0:
            dur = float(times_arr[-1] - times_arr[0] + med)
    else:
        num, _, den = str(v.get("avg_frame_rate", "30/1")).partition("/")
        fps = _snap_fps(float(num) / max(1.0, float(den or 1)))
        vfr = False
        n = int(v.get("nb_frames") or round(dur * fps))
    if vfr:
        n = int(round(dur * fps))
    return Probe(path, w, h, float(fps), dur if dur > 0 else n / fps, n, vfr, has_audio, rotation)


def analysis_size(p: Probe, width: int = 360) -> Tuple[int, int]:
    """Analysis frame size, even numbers, never larger than the source."""
    w = min(width, p.width)
    w -= w % 2
    h = int(round(w * p.height / max(1, p.width)))
    h -= h % 2
    return w, max(2, h)


def iter_frames(p: Probe, size: Tuple[int, int], start_sec: float = 0.0, max_frames: Optional[int] = None) -> Iterator[np.ndarray]:
    """Yields BGR uint8 frames at the native rate (constant-frame-rate converted for VFR files)."""
    w, h = size
    vf = [f"scale={w}:{h}:flags=area"]
    cmd = ["ffmpeg", "-v", "error", "-nostdin"]
    if start_sec > 0:
        cmd += ["-ss", f"{start_sec:.4f}"]
    cmd += ["-i", p.path]
    if p.vfr:
        cmd += ["-fps_mode", "cfr", "-r", f"{p.fps}"]
    else:
        cmd += ["-fps_mode", "passthrough"]
    cmd += ["-an", "-sn", "-vf", ",".join(vf), "-pix_fmt", "bgr24", "-f", "rawvideo", "-"]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    assert proc.stdout is not None
    size_bytes = w * h * 3
    count = 0
    try:
        while True:
            buf = proc.stdout.read(size_bytes)
            if len(buf) < size_bytes:
                break
            yield np.frombuffer(buf, np.uint8).reshape(h, w, 3)
            count += 1
            if max_frames is not None and count >= max_frames:
                break
    finally:
        proc.stdout.close()
        if proc.poll() is None:
            proc.kill()
        proc.wait()
