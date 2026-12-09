"""
features.py: the per-frame feature pass.

One streaming pass over the reel at its native frame rate. For every frame it records the
signals the cut, camera and effect fitters need. Nothing here decides anything; the fitters
read these arrays and explain them with the effect models in docs/edit-dna.schema.json.

Camera pose steps use the convention "content motion from frame i-1 to frame i":
    dlogs  log of the content scale ratio (positive = the picture grows, a zoom in)
    drot   content rotation in degrees (image axes, y down, positive = clockwise)
    dtx,dty content translation of the frame centre in analysis pixels
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Dict, Optional, Tuple

import math

import cv2
import numpy as np

from . import video_io

THUMB_W = 64
COLOR_THUMB_W = 48
COLOR_STRIDE = 2


@dataclass
class Features:
    fps: float
    width: int
    height: int
    n: int
    thumbs: np.ndarray            # uint8 [n, th, tw] gray, blurred slightly
    color_thumbs: np.ndarray      # uint8 [m, ch, cw, 3], every COLOR_STRIDE-th frame
    color_index: np.ndarray       # int32 [m] frame index of each colour thumb
    luma_mean: np.ndarray         # float32 [n], 0..255
    luma_std: np.ndarray
    pct: np.ndarray               # float32 [n, 5] luma p01 p05 p50 p95 p99
    dark_frac: np.ndarray         # fraction of pixels with luma < 24
    bright_frac: np.ndarray       # fraction of pixels with luma > 231
    chroma: np.ndarray            # mean (max - min over channels) / 255
    sharp: np.ndarray             # Laplacian variance of the central rows
    bar_top: np.ndarray           # int16 rows of near-black bar at the top
    bar_bot: np.ndarray
    rgb_dx: np.ndarray            # float32 px, (R shift - B shift) / 2, positive = R right of B
    rgb_conf: np.ndarray
    step: np.ndarray              # float32 [n, 4] dlogs drot dtx dty from frame i-1 to i; NaN = unknown
    step_inl: np.ndarray          # int16 inlier count of each step
    dhash: np.ndarray             # uint64 [n]
    extra: Dict[str, np.ndarray] = field(default_factory=dict)
    ocr_samples: list = field(default_factory=list)   # [{"frame": int, "lines": [...]}]
    ocr_step: int = 0

    @property
    def blank(self) -> np.ndarray:
        """Frames with almost no structure: full white, full black."""
        return self.luma_std < 3.0


_HANN_CACHE: Dict[Tuple[int, int], np.ndarray] = {}


def _hann(h: int, w: int) -> np.ndarray:
    k = (h, w)
    if k not in _HANN_CACHE:
        _HANN_CACHE[k] = cv2.createHanningWindow((w, h), cv2.CV_32F)
    return _HANN_CACHE[k]


def _hist_percentiles(hist: np.ndarray, total: float, qs=(0.01, 0.05, 0.5, 0.95, 0.99)) -> np.ndarray:
    c = np.cumsum(hist) / max(1.0, total)
    return np.array([float(np.searchsorted(c, q)) for q in qs], np.float32)


def _dhash(gray: np.ndarray) -> int:
    s = cv2.resize(gray, (9, 8), interpolation=cv2.INTER_AREA)
    bits = (s[:, 1:] > s[:, :-1]).flatten()
    v = 0
    for b in bits:
        v = (v << 1) | int(b)
    return v


def _bars(gray: np.ndarray) -> Tuple[int, int]:
    """Rows of near-black bar at the top and bottom of the frame."""
    rows = gray.mean(axis=1)
    mx = gray.max(axis=1)
    h = gray.shape[0]
    limit = int(h * 0.30)
    top = 0
    while top < limit and rows[top] < 4.0 and mx[top] < 24:
        top += 1
    bot = 0
    while bot < limit and rows[h - 1 - bot] < 4.0 and mx[h - 1 - bot] < 24:
        bot += 1
    return top, bot


def _norm_gray(g: np.ndarray) -> np.ndarray:
    """Contrast-normalised gray so a flash or a dip does not look like a change of scene to the tracker."""
    m, s = cv2.meanStdDev(g)
    s = float(s[0][0])
    if s < 3.0:
        return g
    return cv2.convertScaleAbs(g, alpha=42.0 / s, beta=128.0 - 42.0 * float(m[0][0]) / s)


RGB_MAX_SHIFT = 16


def _edge_mag(c: np.ndarray) -> np.ndarray:
    """Horizontal edge magnitude of one channel. Sign-free so channels of different contrast still correlate."""
    c = cv2.GaussianBlur(c.astype(np.float32), (0, 0), 1.0)
    return np.abs(cv2.Sobel(c, cv2.CV_32F, 1, 0, ksize=3))


def _best_shift(a: np.ndarray, c: np.ndarray, rmax: int = RGB_MAX_SHIFT) -> Tuple[float, float]:
    """Horizontal shift s that makes c[x] match a[x - s] best, with parabolic sub-pixel refinement.
    Returns (s, normalised correlation at the peak)."""
    sc = np.empty(2 * rmax + 1, np.float64)
    for j, s in enumerate(range(-rmax, rmax + 1)):
        if s >= 0:
            x, y = a[:, s:], c[:, : c.shape[1] - s]
        else:
            x, y = a[:, : s], c[:, -s:]
        x = x - x.mean()
        y = y - y.mean()
        sc[j] = float((x * y).sum() / (np.sqrt((x * x).sum() * (y * y).sum()) + 1e-9))
    i = int(sc.argmax())
    off = 0.0
    if 0 < i < sc.size - 1:
        d = sc[i - 1] - 2 * sc[i] + sc[i + 1]
        if abs(d) > 1e-9:
            off = 0.5 * (sc[i - 1] - sc[i + 1]) / d
    return -(i - rmax + off), float(sc[i])


def _pose_step(prev_n: np.ndarray, cur_n: np.ndarray, mask: Optional[np.ndarray]) -> Tuple[Optional[np.ndarray], int]:
    pts = cv2.goodFeaturesToTrack(prev_n, maxCorners=420, qualityLevel=0.012, minDistance=7, blockSize=5, mask=mask)
    if pts is None or len(pts) < 14:
        return None, 0
    nxt, st, _err = cv2.calcOpticalFlowPyrLK(
        prev_n, cur_n, pts, None, winSize=(25, 25), maxLevel=4,
        criteria=(cv2.TERM_CRITERIA_EPS | cv2.TERM_CRITERIA_COUNT, 30, 0.01),
    )
    ok = st.reshape(-1) == 1
    if ok.sum() < 14:
        return None, 0
    p0, p1 = pts.reshape(-1, 2)[ok], nxt.reshape(-1, 2)[ok]
    M, inl = cv2.estimateAffinePartial2D(p0, p1, method=cv2.RANSAC, ransacReprojThreshold=1.6, maxIters=800, confidence=0.995)
    if M is None or inl is None:
        return None, 0
    ni = int(inl.sum())
    if ni < 12 or ni < 0.35 * ok.sum():
        return None, ni
    return M.astype(np.float64), ni


def extract(path: str, width: int = 360, max_frames: Optional[int] = None, progress=None, ocr=None, pose: bool = True) -> Tuple[Features, video_io.Probe]:
    """One streaming pass. `pose=False` skips the camera tracker so overlays can be found first and masked
    out of a later `pose_pass`; a static watermark otherwise pulls the tracker toward zero motion."""
    pr = video_io.probe(path)
    W, H = video_io.analysis_size(pr, width)
    th = max(8, int(round(THUMB_W * H / W)))
    ch = max(8, int(round(COLOR_THUMB_W * H / W)))
    y0, y1 = int(H * 0.2), int(H * 0.2) + int(H * 0.6)
    cy0, cy1 = int(H * 0.12), int(H * 0.88)

    sample_every = max(1, int(round(pr.frame_count / 80.0)))
    ocr_step = max(1, int(round(pr.fps / 3.0)))
    ocr_step = max(ocr_step, int(math.ceil(pr.frame_count / 110.0)))   # at most about 110 OCR passes
    ocr_samples: list = []
    samples, sample_index = [], []
    thumbs, color_thumbs, color_index = [], [], []
    lm, ls, pct, dfr, bfr, chroma, sharp = [], [], [], [], [], [], []
    btop, bbot, rdx, rconf, steps, step_inl, dh = [], [], [], [], [], [], []
    prev_n: Optional[np.ndarray] = None
    prev_ok = False
    prev_bars = (0, 0)
    cx, cy = W / 2.0, H / 2.0
    n = 0
    for frame in video_io.iter_frames(pr, (W, H), max_frames=max_frames):
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        # tone statistics use the central band so letterbox bars that slam in or out never look like a flash
        band = gray[cy0:cy1]
        mean, std = cv2.meanStdDev(band)
        mean, std = float(mean[0][0]), float(std[0][0])
        hist = cv2.calcHist([band], [0], None, [256], [0, 256]).reshape(-1)
        total = float(band.size)
        pct.append(_hist_percentiles(hist, total))
        dfr.append(float(hist[:24].sum() / total))
        bfr.append(float(hist[232:].sum() / total))
        lm.append(mean)
        ls.append(std)
        fb = frame[cy0:cy1]
        chroma.append(float((fb.max(axis=2).astype(np.int16) - fb.min(axis=2)).mean() / 255.0))
        sharp.append(float(cv2.Laplacian(gray[cy0:cy1], cv2.CV_32F).var()))
        t, b = _bars(gray)
        btop.append(t)
        bbot.append(b)
        thumbs.append(cv2.GaussianBlur(cv2.resize(gray, (THUMB_W, th), interpolation=cv2.INTER_AREA), (3, 3), 0))
        if n % COLOR_STRIDE == 0:
            color_thumbs.append(cv2.resize(frame, (COLOR_THUMB_W, ch), interpolation=cv2.INTER_AREA))
            color_index.append(n)
        dh.append(_dhash(gray))
        if ocr is not None and n % ocr_step == 0:
            try:
                ocr_samples.append({"frame": n, "lines": ocr.read(frame)})
            except Exception:
                pass
        if n % sample_every == 0:
            samples.append(frame.copy())
            sample_index.append(n)

        flat = std < 3.0
        # channel misregistration (RGB split)
        if flat:
            rdx.append(0.0)
            rconf.append(0.0)
        else:
            bl, gr, rd = (_edge_mag(frame[y0:y1, :, k]) for k in range(3))
            dxrg, r1 = _best_shift(gr, rd)
            dxbg, r2 = _best_shift(gr, bl)
            # red moved right by +px and blue left by -px: (dxrg - dxbg) / 2 is +px
            rdx.append((dxrg - dxbg) / 2.0)
            rconf.append(min(r1, r2))

        # camera pose step from the previous frame
        gn = _norm_gray(gray)
        step = np.full(4, np.nan, np.float32)
        inl = 0
        if pose and prev_n is not None and prev_ok and not flat:
            mask = np.full(gray.shape, 255, np.uint8)
            mt, mb = max(t, prev_bars[0]), max(b, prev_bars[1])
            if mt > 0 or mb > 0:
                mask[: mt + 3] = 0
                mask[H - mb - 3:] = 0
            M, inl = _pose_step(prev_n, gn, mask)
            if M is not None:
                a, bb = M[0, 0], M[1, 0]
                s = float(np.hypot(a, bb))
                if s > 1e-3:
                    th_ = float(np.arctan2(bb, a))
                    # content translation of the frame centre: t = t0 + sR c - c
                    cxn = M[0, 0] * cx + M[0, 1] * cy + M[0, 2] - cx
                    cyn = M[1, 0] * cx + M[1, 1] * cy + M[1, 2] - cy
                    step[:] = (np.log(s), np.degrees(th_), cxn, cyn)
        steps.append(step)
        step_inl.append(inl)
        prev_n, prev_ok, prev_bars = gn, not flat, (t, b)
        n += 1
        if progress and n % 120 == 0:
            progress(n, pr.frame_count)

    if n == 0:
        raise RuntimeError(f"no frames decoded from {path}")
    feats = Features(
        fps=pr.fps, width=W, height=H, n=n,
        thumbs=np.stack(thumbs),
        color_thumbs=np.stack(color_thumbs),
        color_index=np.asarray(color_index, np.int32),
        luma_mean=np.asarray(lm, np.float32),
        luma_std=np.asarray(ls, np.float32),
        pct=np.stack(pct),
        dark_frac=np.asarray(dfr, np.float32),
        bright_frac=np.asarray(bfr, np.float32),
        chroma=np.asarray(chroma, np.float32),
        sharp=np.asarray(sharp, np.float32),
        bar_top=np.asarray(btop, np.int16),
        bar_bot=np.asarray(bbot, np.int16),
        rgb_dx=np.asarray(rdx, np.float32),
        rgb_conf=np.asarray(rconf, np.float32),
        step=np.stack(steps),
        step_inl=np.asarray(step_inl, np.int16),
        dhash=np.asarray(dh, np.uint64),
        extra={"sample_frames": np.stack(samples), "sample_index": np.asarray(sample_index, np.int32)},
        ocr_samples=ocr_samples, ocr_step=ocr_step,
    )
    return feats, pr


def save(feats: Features, path: str) -> None:
    d = {k: v for k, v in feats.__dict__.items() if isinstance(v, np.ndarray)}
    np.savez_compressed(path, fps=feats.fps, width=feats.width, height=feats.height, n=feats.n, **d)


def load(path: str) -> Features:
    z = np.load(path)
    kw = {k: z[k] for k in z.files if k not in ("fps", "width", "height", "n")}
    return Features(fps=float(z["fps"]), width=int(z["width"]), height=int(z["height"]), n=int(z["n"]), **kw)


def pose_pass(feats: Features, probe: video_io.Probe, static_mask: Optional[np.ndarray] = None, max_frames: Optional[int] = None) -> None:
    """Fills `feats.step` and `feats.step_inl` by tracking the camera pose frame to frame. `static_mask` is a
    uint8 image the size of the analysis frame, 255 where tracking may use pixels and 0 where it must not
    (watermarks, logos, burned-in handles). Letterbox bars are masked automatically."""
    W, H = feats.width, feats.height
    cx, cy = W / 2.0, H / 2.0
    steps = np.full((feats.n, 4), np.nan, np.float32)
    inl_all = np.zeros(feats.n, np.int16)
    prev_n: Optional[np.ndarray] = None
    prev_ok = False
    prev_bars = (0, 0)
    n = 0
    for frame in video_io.iter_frames(probe, (W, H), max_frames=max_frames or feats.n):
        if n >= feats.n:
            break
        gray = cv2.cvtColor(frame, cv2.COLOR_BGR2GRAY)
        flat = bool(feats.luma_std[n] < 3.0)
        gn = _norm_gray(gray)
        t, b = int(feats.bar_top[n]), int(feats.bar_bot[n])
        if prev_n is not None and prev_ok and not flat:
            mask = np.full(gray.shape, 255, np.uint8) if static_mask is None else static_mask.copy()
            mt, mb = max(t, prev_bars[0]), max(b, prev_bars[1])
            if mt > 0 or mb > 0:
                mask[: mt + 3] = 0
                mask[H - mb - 3:] = 0
            M, inl = _pose_step(prev_n, gn, mask)
            inl_all[n] = inl
            if M is not None:
                a, bb = M[0, 0], M[1, 0]
                sc = float(np.hypot(a, bb))
                if sc > 1e-3:
                    cxn = M[0, 0] * cx + M[0, 1] * cy + M[0, 2] - cx
                    cyn = M[1, 0] * cx + M[1, 1] * cy + M[1, 2] - cy
                    steps[n] = (np.log(sc), np.degrees(np.arctan2(bb, a)), cxn, cyn)
        prev_n, prev_ok, prev_bars = gn, not flat, (t, b)
        n += 1
    feats.step = steps
    feats.step_inl = inl_all


def overlay_mask(shape: Tuple[int, int], boxes: list, pad: float = 0.25) -> Optional[np.ndarray]:
    """255 everywhere except inside the padded boxes ([x, y, w, h] fractions of the frame), or None if no boxes."""
    if not boxes:
        return None
    H, W = shape
    m = np.full((H, W), 255, np.uint8)
    for x, y, w, h in boxes:
        px, py = w * pad + 0.01, h * pad + 0.01
        x0, y0 = int(max(0.0, x - px) * W), int(max(0.0, y - py) * H)
        x1, y1 = int(min(1.0, x + w + px) * W), int(min(1.0, y + h + py) * H)
        m[y0:y1, x0:x1] = 0
    return m
