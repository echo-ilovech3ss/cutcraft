"""
footage.py: synthetic user footage for the compile, render and verify test.

Each clip is a textured scene that does not change except for a slow drift of the whole picture, so the
deconstructor can track it and the effects of the compiled edit are the only fast changes. Every clip has
its own palette, texture and set of hard-edged shapes, so a cut between two clips is unmistakable. This stands in for the user's
footage in tests. It contains nothing of any reference reel.
"""
from __future__ import annotations

import subprocess
from typing import Tuple

import cv2
import numpy as np

_MAPS = (
    cv2.COLORMAP_OCEAN, cv2.COLORMAP_SUMMER, cv2.COLORMAP_AUTUMN, cv2.COLORMAP_BONE, cv2.COLORMAP_SPRING,
    cv2.COLORMAP_WINTER, cv2.COLORMAP_HOT, cv2.COLORMAP_PINK, cv2.COLORMAP_COOL, cv2.COLORMAP_RAINBOW,
    cv2.COLORMAP_TURBO, cv2.COLORMAP_VIRIDIS, cv2.COLORMAP_PLASMA, cv2.COLORMAP_INFERNO, cv2.COLORMAP_MAGMA,
)


def _texture(rng: np.random.Generator, h: int, w: int) -> np.ndarray:
    """Multi-octave value noise in 0..1 with detail at every scale, which is what a feature tracker needs."""
    acc = np.zeros((h, w), np.float32)
    amp, total = 1.0, 0.0
    for octave in range(7):
        cells = 4 * (2 ** octave)
        small = rng.random((max(2, cells * h // w), cells)).astype(np.float32)
        acc += amp * cv2.resize(small, (w, h), interpolation=cv2.INTER_CUBIC)
        total += amp
        amp *= 0.62
    acc /= total
    return (acc - acc.min()) / (acc.max() - acc.min() + 1e-6)


def _add_shapes(gray: np.ndarray, rng: np.random.Generator) -> None:
    """Hard-edged shapes at random places, sizes and brightness. Smooth noise alone makes two unrelated clips
    look alike to a structure-based cut detector once the picture is cropped and enlarged. Edges differ from
    clip to clip, the way the content of real shots does."""
    h, w = gray.shape
    for _ in range(int(rng.integers(14, 24))):
        level = int(rng.integers(0, 256))
        cx, cy = int(rng.integers(0, w)), int(rng.integers(0, h))
        kind = int(rng.integers(0, 3))
        if kind == 0:
            cv2.rectangle(gray, (cx, cy), (cx + int(rng.integers(60, 360)), cy + int(rng.integers(40, 260))), level, -1)
        elif kind == 1:
            cv2.ellipse(gray, (cx, cy), (int(rng.integers(30, 190)), int(rng.integers(30, 190))), float(rng.integers(0, 180)), 0, 360, level, -1)
        else:
            pts = rng.integers(-170, 170, size=(int(rng.integers(3, 6)), 2)) + np.array([cx, cy])
            cv2.fillPoly(gray, [pts.astype(np.int32)], level)
    for _ in range(int(rng.integers(4, 9))):
        x0, y0 = int(rng.integers(0, w)), int(rng.integers(0, h))
        ang = float(rng.uniform(0, 3.14159))
        ln = int(rng.integers(120, 520))
        cv2.line(gray, (x0, y0), (int(x0 + ln * np.cos(ang)), int(y0 + ln * np.sin(ang))), int(rng.integers(0, 256)), int(rng.integers(3, 12)))


def write_clip(path: str, index: int, seconds: float = 8.0, fps: float = 30.0, size: Tuple[int, int] = (1280, 720)) -> None:
    w, h = size
    rng = np.random.default_rng(1000 + index)
    pad = 80
    tex = _texture(rng, h + 2 * pad, w + 2 * pad)
    tex = np.clip((tex - 0.5) * 1.5 + 0.5, 0.0, 1.0)
    gray = (tex * 255).astype(np.uint8)
    _add_shapes(gray, rng)
    colored = cv2.applyColorMap(gray, _MAPS[index % len(_MAPS)])
    # one soft blob that moves, so the scene has local motion as well as a drift
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    n = int(round(seconds * fps))
    cmd = [
        "ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgr24", "-s", f"{w}x{h}", "-r", f"{fps}", "-i", "pipe:0",
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "17", "-pix_fmt", "yuv420p", path,
    ]
    enc = subprocess.Popen(cmd, stdin=subprocess.PIPE)
    ph = rng.uniform(0, 6.28, 4)
    for k in range(n):
        t = k / fps
        dx = pad + 18.0 * np.sin(0.35 * t + ph[0])
        dy = pad + 10.0 * np.sin(0.27 * t + ph[1])
        M = np.float32([[1, 0, -dx + pad], [0, 1, -dy + pad]])
        frame = cv2.warpAffine(colored, M, (w, h), flags=cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT101)
        cx = w * (0.5 + 0.28 * np.sin(0.9 * t + ph[2]))
        cy = h * (0.5 + 0.22 * np.sin(0.7 * t + ph[3]))
        blob = np.exp(-(((xx - cx) / (w * 0.09)) ** 2 + ((yy - cy) / (h * 0.12)) ** 2))[..., None]
        frame = np.clip(frame.astype(np.float32) * (1.0 - 0.25 * blob) + 255.0 * 0.25 * blob, 0, 255).astype(np.uint8)
        assert enc.stdin is not None
        enc.stdin.write(frame.tobytes())
    assert enc.stdin is not None
    enc.stdin.close()
    if enc.wait() != 0:
        raise RuntimeError("ffmpeg failed")
