"""
Slate: a synthetic reference reel with known ground truth.

The slate test renders this reel, re-encodes it with H.264 like a platform would, runs the
deconstructor and compares what it measured with what was put in. It is independent of the
renderer: every effect here is a plain numpy/cv2 implementation of the definition in
docs/edit-dna.schema.json, so a bug in the renderer cannot hide a bug in the deconstructor.

Effect definitions (t is seconds since the event start, W is output width):
    zoom_punch  scale s(t) = 1 + (peak-1) * min(t/0.025, 1) * exp(-max(0, t-0.025)/decay * 2.3)
    shake       tx = amp*W*e*cos(2*pi*hz*t), ty = 0.6*amp*W*e*sin(2*pi*hz*t), rot = rot_deg*e*sin(..)
                with e = exp(-t/decay * 2.3)
    flash       alpha(t) = alpha * (1 if t < 1/fps else exp(-(t-1/fps)/dur * 2.3)), blended toward white or black
    rgb_split   red shifts +px, blue shifts -px, px = frac*W*exp(-t/decay * 2.3)
    impact      N frames of threshold black and white, the second inverted
    flicker     every other half-cycle the frame is dimmed by alpha * (0.35 + 0.65 * t/dur)
    letterbox   top and bottom bars grow to `frac` of the height over `in` seconds and stay until `until`
    blur_in     gaussian blur of radius r*W falling to zero over `dur` seconds from the cut
"""
from __future__ import annotations

import json
import math
import os
import subprocess
from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np

import grade_ops


@dataclass
class SlateSpec:
    fps: float = 30.0
    width: int = 360
    height: int = 640
    duration_sec: float = 20.0
    cuts_sec: List[float] = field(default_factory=list)
    dissolves_sec: List[float] = field(default_factory=list)
    events: List[Dict[str, Any]] = field(default_factory=list)
    grade: Dict[str, Any] = field(default_factory=dict)
    bpm: float = 120.0
    seed: int = 7
    captions: List[Dict[str, Any]] = field(default_factory=list)     # {"text", "t0", "t1", "y"}
    watermark: Optional[Dict[str, Any]] = None                        # {"text"}


def default_spec(fps: float = 30.0) -> SlateSpec:
    """Twenty seconds, fourteen shots, every effect type at least twice, one dense drop cluster."""
    cuts = [round(c * fps) / fps for c in (0.0, 1.5, 2.8, 4.0, 5.2, 6.4, 7.6, 8.8, 10.0, 11.2, 12.4, 14.0, 15.6, 17.2)]
    ev: List[Dict[str, Any]] = []

    def add(kind: str, t: float, **p: Any) -> None:
        # editors key effects on frame boundaries, so every event starts on a frame of this reel
        ev.append({"type": kind, "t": round(t * fps) / fps, "params": p})

    # flicker in the first shot
    add("flicker", 0.30, hz=15.0, alpha=0.45, dur=0.9)
    # flashes: white on a cut, white in a shot, black dip, and the drop flash
    add("flash", 2.80, color="white", dur=0.07, alpha=0.60)
    add("flash", 7.60, color="black", dur=0.05, alpha=0.85)
    add("flash", 12.40, color="white", dur=0.07, alpha=0.60)
    add("flash", 16.30, color="white", dur=0.07, alpha=0.60)
    # zoom punches: on cuts and mid shot, small and big
    add("zoom_punch", 1.50, scale=1.11, decay=0.17)
    add("zoom_punch", 4.00, scale=1.11, decay=0.17)
    add("zoom_punch", 9.40, scale=1.14, decay=0.20)
    add("zoom_punch", 14.0, scale=1.11, decay=0.17)
    add("zoom_punch", 18.40, scale=1.16, decay=0.22)
    # rgb splits
    add("rgb_split", 1.50, frac=0.012, decay=0.14)
    add("rgb_split", 8.80, frac=0.012, decay=0.14)
    add("rgb_split", 11.20, frac=0.016, decay=0.18)
    add("rgb_split", 15.60, frac=0.012, decay=0.14)
    # shakes
    add("shake", 4.00, amp=0.020, hz=6.0, decay=0.30, rot_deg=1.2)
    add("shake", 10.00, amp=0.030, hz=7.0, decay=0.30, rot_deg=1.8)
    add("shake", 13.20, amp=0.012, hz=7.0, decay=0.18, rot_deg=0.6)
    add("shake", 17.20, amp=0.025, hz=6.0, decay=0.30, rot_deg=1.5)
    # the drop cluster at 5.2 s: flash, two impact frames, big shake, rgb split and zoom together
    add("flash", 5.20 + 2.0 / fps, color="white", dur=0.12, alpha=1.0)
    add("impact_frame", 5.20, frames=2)
    add("shake", 5.20, amp=0.040, hz=6.0, decay=0.60, rot_deg=2.2)
    add("rgb_split", 5.20, frac=0.024, decay=0.35)
    add("zoom_punch", 5.20, scale=1.24, decay=0.30)
    # a letterbox slam and blur-ins on cuts
    add("letterbox", 6.40, frac=0.11, **{"in": 0.12}, until=round(8.4 * fps) / fps)
    add("blur_in", 10.00, dur=0.22, radius=0.025)
    add("blur_in", 14.00, dur=0.22, radius=0.025)
    return SlateSpec(
        fps=fps,
        captions=[
            {"text": "NO MERCY", "t0": 2.9, "t1": 3.9, "y": 0.50},
            {"text": "HE IS BACK", "t0": 11.4, "t1": 12.3, "y": 0.50},
        ],
        watermark={"text": "@editking"},
        cuts_sec=cuts,
        dissolves_sec=[cuts[-1]],
        events=ev,
        grade={"contrast": 0.16, "crush": 0.03, "saturation": 0.8, "shadow_tint": [-0.03, 0.02, 0.045], "highlight_tint": [0.015, 0.0, -0.01]},
    )


# ----------------------------------------------------------------------------- scenes
def _scene_canvas(seed: int, cw: int, ch: int) -> np.ndarray:
    """Natural-ish canvas: coloured blobs, hard-edged shapes (corners for the tracker), fine grain."""
    rng = np.random.default_rng(seed)
    yy, xx = np.mgrid[0:ch, 0:cw].astype(np.float32)
    base = rng.uniform(0.18, 0.78, 3).astype(np.float32)
    ang = rng.uniform(0, 2 * np.pi)
    g = (np.cos(ang) * (xx / cw - 0.5) + np.sin(ang) * (yy / ch - 0.5)) * rng.uniform(0.4, 0.9)
    img = np.stack([base[c] + g * rng.uniform(-0.5, 0.5) for c in range(3)], axis=-1)
    for _ in range(int(rng.integers(8, 14))):
        cx, cy = rng.uniform(0, cw), rng.uniform(0, ch)
        r = rng.uniform(0.05, 0.22) * cw
        col = rng.uniform(0.0, 1.0, 3).astype(np.float32)
        m = np.exp(-(((xx - cx) ** 2 + (yy - cy) ** 2) / (2 * r * r)))[..., None]
        img = img * (1 - m * 0.8) + col * (m * 0.8)
    canvas = np.clip(img * 255.0, 0, 255).astype(np.uint8)
    for _ in range(int(rng.integers(40, 70))):
        col = tuple(int(c) for c in rng.integers(0, 256, 3))
        x0, y0 = int(rng.uniform(0, cw)), int(rng.uniform(0, ch))
        if rng.random() < 0.5:
            x1, y1 = x0 + int(rng.uniform(12, 60)), y0 + int(rng.uniform(12, 90))
            cv2.rectangle(canvas, (x0, y0), (x1, y1), col, -1 if rng.random() < 0.7 else 2)
        else:
            cv2.ellipse(canvas, (x0, y0), (int(rng.uniform(8, 40)), int(rng.uniform(8, 40))), float(rng.uniform(0, 180)), 0, 360, col, -1)
    noise = rng.normal(0, 5.0, canvas.shape).astype(np.float32)
    return np.clip(canvas.astype(np.float32) + noise, 0, 255).astype(np.uint8)


class _Scene:
    def __init__(self, seed: int, W: int, H: int) -> None:
        self.W, self.H = W, H
        self.margin = 1.18
        self.cw, self.ch = int(W * self.margin * 1.9), int(H * self.margin * 1.9)
        self.canvas = _scene_canvas(seed, self.cw, self.ch)
        rng = np.random.default_rng(seed + 991)
        self.vx, self.vy = rng.uniform(-26, 26), rng.uniform(-34, 34)
        self.x0 = self.cw / 2 - W * self.margin / 2
        self.y0 = self.ch / 2 - H * self.margin / 2

    def frame(self, t: float, cam: Tuple[float, float, float, float]) -> np.ndarray:
        """Camera transform (scale, rot_deg, tx, ty) about the frame centre, then crop to W x H."""
        s, rot, tx, ty = cam
        cx = self.x0 + self.vx * t + self.W * self.margin / 2
        cy = self.y0 + self.vy * t + self.H * self.margin / 2
        # canvas point p maps to output R (p - c) + frame centre + shake offset, R = zoom * rotation.
        base = 1.0 / self.margin
        a = math.radians(rot)
        k = s * base
        R = np.array([[math.cos(a), math.sin(a)], [-math.sin(a), math.cos(a)]]) * k
        offset = np.array([self.W / 2.0 + tx, self.H / 2.0 + ty]) - R @ np.array([cx, cy])
        M = np.hstack([R, offset.reshape(2, 1)]).astype(np.float32)
        return cv2.warpAffine(self.canvas, M, (self.W, self.H), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT)


# ----------------------------------------------------------------------------- effect maths
def _env(x: float, decay: float) -> float:
    return math.exp(-x / max(0.03, decay) * 2.3) if x >= 0 else 0.0


def camera_at(events: List[Dict[str, Any]], t: float, W: int) -> Tuple[float, float, float, float]:
    s, rot, tx, ty = 1.0, 0.0, 0.0, 0.0
    for e in events:
        x = t - e["t"] + 1e-9
        if x < 0 or x > 2.5:
            continue
        p = e["params"]
        if e["type"] == "zoom_punch":
            att = min(max(x / 0.025, 0.0), 1.0)
            env = att * math.exp(-max(0.0, x - 0.025) / max(0.03, p["decay"]) * 2.3)
            s *= 1.0 + (p["scale"] - 1.0) * env
        elif e["type"] == "shake":
            env = _env(x, p["decay"])
            if env < 0.004:
                continue
            ph = 2 * math.pi * p["hz"] * x
            tx += p["amp"] * W * env * math.cos(ph)
            ty += 0.6 * p["amp"] * W * env * math.sin(ph)
            rot += p["rot_deg"] * env * math.sin(ph)
    return s, rot, tx, ty


def _impact(frame: np.ndarray, invert: bool) -> np.ndarray:
    g = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
    _, bw = cv2.threshold(g, int(g.mean()), 255, cv2.THRESH_BINARY)
    if invert:
        bw = 255 - bw
    return cv2.cvtColor(bw, cv2.COLOR_GRAY2BGR)


def render_frame(spec: SlateSpec, scene: _Scene, shot_t: float, t: float, fi: int, cuts_frames: List[int]) -> np.ndarray:
    W, H, fps = spec.width, spec.height, spec.fps
    cam = camera_at(spec.events, t, W)
    frame = scene.frame(shot_t, cam)
    for c in spec.captions:
        if c["t0"] <= t < c["t1"]:
            _draw_caption(frame, c["text"], c.get("y", 0.5))
    if spec.grade:
        frame = grade_ops.apply_grade(frame, spec.grade)
    for e in spec.events:
        x = t - e["t"] + 1e-9
        p = e["params"]
        k = e["type"]
        if k == "blur_in" and 0 <= x < p["dur"]:
            r = p["radius"] * W * (1.0 - x / p["dur"]) ** 3
            if r > 0.6:
                frame = cv2.GaussianBlur(frame, (0, 0), r)
    px = 0.0
    for e in spec.events:
        if e["type"] == "rgb_split" and 0 <= t - e["t"] + 1e-9 < 1.2:
            px = max(px, e["params"]["frac"] * W * _env(t - e["t"] + 1e-9, e["params"]["decay"]))
    if px >= 0.4:
        b, g, r = cv2.split(frame)
        h, w = frame.shape[:2]
        r = cv2.warpAffine(r, np.float32([[1, 0, px], [0, 1, 0]]), (w, h), borderMode=cv2.BORDER_REFLECT)
        b = cv2.warpAffine(b, np.float32([[1, 0, -px], [0, 1, 0]]), (w, h), borderMode=cv2.BORDER_REFLECT)
        frame = cv2.merge([b, g, r])
    for e in spec.events:
        x = t - e["t"] + 1e-9
        p = e["params"]
        if e["type"] == "flicker" and 0 <= x < p["dur"]:
            if int(x * p["hz"] * 2.0 + 1e-6) % 2 == 1:
                a = p["alpha"] * (0.35 + 0.65 * (x / p["dur"]))
                frame = cv2.convertScaleAbs(frame, alpha=1.0 - a)
        elif e["type"] == "impact_frame":
            idx = fi - int(round(e["t"] * fps))
            if 0 <= idx < p["frames"]:
                frame = _impact(frame, invert=idx % 2 == 1)
        elif e["type"] == "letterbox" and e["t"] <= t + 1e-9 < p["until"] - 1e-9:
            bh = int(H * p["frac"] * min(1.0, 1.0 - (1.0 - min(x / max(0.02, p["in"]), 1.0)) ** 3))
            if bh > 0:
                frame[:bh] = 0
                frame[H - bh:] = 0
    white, black = 0.0, 0.0
    for e in spec.events:
        if e["type"] != "flash":
            continue
        x = t - e["t"] + 1e-9
        if x < -1e-6 or x > 1.0:
            continue
        p = e["params"]
        d = max(0.02, p["dur"])
        env = 1.0 if x < 1.0 / fps - 1e-6 else math.exp(-(x - 1.0 / fps) / d * 2.3)
        a = p["alpha"] * env
        if p["color"] == "black":
            black = max(black, a)
        else:
            white = max(white, a)
    if white > 0.01:
        f = frame.astype(np.float32)
        frame = np.clip(f + (255.0 - f) * white, 0, 255).astype(np.uint8)
    if black > 0.01:
        frame = cv2.convertScaleAbs(frame, alpha=1.0 - black)
    if spec.watermark:
        _draw_watermark(frame, spec.watermark["text"])
    return frame


def _draw_caption(frame: np.ndarray, text: str, y_frac: float) -> None:
    h, w = frame.shape[:2]
    scale = w / 360.0 * 1.45
    (tw, th), _ = cv2.getTextSize(text, cv2.FONT_HERSHEY_DUPLEX, scale, 3)
    org = ((w - tw) // 2, int(h * y_frac) + th // 2)
    cv2.putText(frame, text, org, cv2.FONT_HERSHEY_DUPLEX, scale, (0, 0, 0), 6, cv2.LINE_AA)
    cv2.putText(frame, text, org, cv2.FONT_HERSHEY_DUPLEX, scale, (255, 255, 255), 3, cv2.LINE_AA)


def _draw_watermark(frame: np.ndarray, text: str) -> None:
    h, w = frame.shape[:2]
    scale = w / 360.0 * 0.62
    (tw, th), _ = cv2.getTextSize(text, cv2.FONT_HERSHEY_SIMPLEX, scale, 2)
    org = (w - tw - int(w * 0.04), int(h * 0.945))
    cv2.putText(frame, text, org, cv2.FONT_HERSHEY_SIMPLEX, scale, (0, 0, 0), 4, cv2.LINE_AA)
    cv2.putText(frame, text, org, cv2.FONT_HERSHEY_SIMPLEX, scale, (255, 255, 255), 2, cv2.LINE_AA)


def render_audio(spec: SlateSpec, sr: int = 44100) -> np.ndarray:
    """Click track: kick on every beat, hat on every off-beat, a bass drop at the drop cluster."""
    n = int(spec.duration_sec * sr)
    out = np.zeros(n, np.float32)
    beat = 60.0 / spec.bpm
    rng = np.random.default_rng(spec.seed)
    t = np.arange(int(0.25 * sr)) / sr
    kick = (np.sin(2 * np.pi * (140 * np.exp(-t * 22) + 45) * t) * np.exp(-t * 14)).astype(np.float32)
    hat_t = np.arange(int(0.05 * sr)) / sr
    hat = (rng.normal(0, 1, hat_t.size) * np.exp(-hat_t * 90)).astype(np.float32) * 0.25
    b = 0
    while b * beat < spec.duration_sec - 0.3:
        i = int(b * beat * sr)
        seg = kick[: max(0, min(kick.size, n - i))]
        out[i : i + seg.size] += seg
        j = int((b + 0.5) * beat * sr)
        seg = hat[: max(0, min(hat.size, n - j))]
        out[j : j + seg.size] += seg
        b += 1
    return np.clip(out * 0.8, -1, 1)


# ----------------------------------------------------------------------------- writer
def ground_truth(spec: SlateSpec) -> Dict[str, Any]:
    fps = spec.fps
    cut_frames = [int(round(c * fps)) for c in spec.cuts_sec]
    events = []
    for e in spec.events:
        # events sit on the frame grid, so the first frame an event touches is its own frame
        events.append({"type": e["type"], "t": e["t"], "frame": int(round(e["t"] * fps)), "params": e["params"]})
    return {
        "fps": fps,
        "width": spec.width,
        "height": spec.height,
        "duration_sec": spec.duration_sec,
        "cut_frames": cut_frames,
        "dissolves_sec": spec.dissolves_sec,
        "events": events,
        "grade": spec.grade,
        "bpm": spec.bpm,
        "captions": spec.captions,
        "watermark": spec.watermark,
    }


def write_slate(spec: SlateSpec, out_path: str, crf: int = 18, with_audio: bool = True) -> Dict[str, Any]:
    """Renders the slate to an H.264 file and returns the ground truth."""
    W, H, fps = spec.width, spec.height, spec.fps
    n = int(round(spec.duration_sec * fps))
    cut_frames = [int(round(c * fps)) for c in spec.cuts_sec] + [n + 1]
    scenes = [_Scene(spec.seed * 100 + i, W, H) for i in range(len(spec.cuts_sec))]
    dissolve_frames = {int(round(d * fps)) for d in spec.dissolves_sec}
    dissolve_len = max(3, int(round(0.2 * fps)))

    cmd = [
        "ffmpeg", "-y", "-v", "error",
        "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", f"{W}x{H}", "-r", f"{fps}", "-i", "-",
    ]
    wav_path = None
    if with_audio:
        import soundfile as sf

        wav_path = out_path + ".tmp.wav"
        sf.write(wav_path, render_audio(spec), 44100)
        cmd += ["-i", wav_path]
    cmd += ["-c:v", "libx264", "-preset", "veryfast", "-crf", str(crf), "-pix_fmt", "yuv420p", "-g", "60"]
    if with_audio:
        cmd += ["-c:a", "aac", "-b:a", "160k", "-shortest"]
    cmd += [out_path]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    assert proc.stdin is not None
    si = 0
    for fi in range(n):
        while si + 1 < len(spec.cuts_sec) and fi >= cut_frames[si + 1]:
            si += 1
        t = fi / fps
        shot_t = (fi - cut_frames[si]) / fps
        frame = render_frame(spec, scenes[si], shot_t, t, fi, cut_frames)
        # a dissolve cross-fades from the previous shot over the first frames of this one
        if cut_frames[si] in dissolve_frames and si > 0 and fi - cut_frames[si] < dissolve_len:
            prev_t = (fi - cut_frames[si - 1]) / fps
            prev = render_frame(spec, scenes[si - 1], prev_t, t, fi, cut_frames)
            a = (fi - cut_frames[si] + 1) / (dissolve_len + 1)
            frame = cv2.addWeighted(frame, a, prev, 1.0 - a, 0)
        proc.stdin.write(np.ascontiguousarray(frame).tobytes())
    proc.stdin.close()
    if proc.wait() != 0:
        raise RuntimeError("ffmpeg failed while writing the slate")
    if wav_path and os.path.exists(wav_path):
        os.remove(wav_path)
    return ground_truth(spec)


def reencode(src: str, dst: str, crf: int = 28, scale_w: Optional[int] = None) -> None:
    """A platform-style re-encode: lower quality and optionally smaller, audio re-encoded too."""
    vf = f"scale={scale_w}:-2" if scale_w else "null"
    subprocess.run(
        ["ffmpeg", "-y", "-v", "error", "-i", src, "-vf", vf, "-c:v", "libx264", "-preset", "veryfast", "-crf", str(crf),
         "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k", dst],
        check=True,
    )


if __name__ == "__main__":
    import sys

    out = sys.argv[1] if len(sys.argv) > 1 else "slate.mp4"
    fps = float(sys.argv[2]) if len(sys.argv) > 2 else 30.0
    gt = write_slate(default_spec(fps), out)
    with open(out + ".truth.json", "w") as f:
        json.dump(gt, f, indent=1)
    print("wrote", out)
