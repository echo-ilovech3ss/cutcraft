"""
effects.py: fits the image-space effects to the per-frame features.

Every effect is explained by the model in docs/edit-dna.schema.json. A first affected frame is x = 0 and
events sit on the frame grid, so a fitted event replays the same frames when it is rendered at the same rate.

    flash        alpha_k = alpha * exp(-max(0, x - 1/fps) / dur * 2.3), blended toward white or black
    rgb_split    px_k = frac * W * exp(-x / decay * 2.3): red moves right, blue moves left
    impact_frame N frames of threshold black and white, the second inverted
    flicker      every other half-cycle the frame is dimmed by alpha * (0.35 + 0.65 * x / dur)
    letterbox    bars grow to `frac` of the height over `in` seconds with an ease-out cubic, until `until`
    blur_in      gaussian blur radius r * W * (1 - x / dur)^3 from the cut
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import Any, Callable, Dict, List, Optional, Tuple

import cv2
import numpy as np
from scipy.optimize import least_squares

from .cuts import impact_mask
from .features import Features


@dataclass
class FxEvent:
    type: str
    frame: int
    params: Dict[str, float]
    r2: float = 1.0
    onset_inferred: bool = False
    meta: Dict[str, Any] = field(default_factory=dict)


def _runs(mask: np.ndarray, gap: int = 0) -> List[Tuple[int, int]]:
    idx = np.flatnonzero(mask)
    if idx.size == 0:
        return []
    out: List[Tuple[int, int]] = []
    s = p = int(idx[0])
    for i in idx[1:]:
        i = int(i)
        if i - p - 1 <= gap:
            p = i
            continue
        out.append((s, p))
        s = p = i
    out.append((s, p))
    return out


def hidden_frames(f: Features) -> np.ndarray:
    """Frames whose picture cannot be measured: impact frames and frames with no structure."""
    return impact_mask(f) | f.blank


def _median(a: np.ndarray, mask: np.ndarray) -> float:
    v = a[mask]
    return float(np.median(v)) if v.size else float("nan")


# --------------------------------------------------------------------------------------- impact
def detect_impact(f: Features) -> List[FxEvent]:
    out = []
    for a, b in _runs(impact_mask(f)):
        n = b - a + 1
        if n <= 6:
            out.append(FxEvent("impact_frame", a, {"frames": float(n)}))
    return out


# --------------------------------------------------------------------------------------- flicker
def detect_flicker(f: Features, shots: List[Tuple[int, int]]) -> Tuple[List[FxEvent], np.ndarray]:
    """Alternating exposure dips. Returns the events and a mask of the flicker frames (for the flash detector).

    A flicker is a train of dim runs with bright gaps between them. Every other half cycle is dimmed, so one
    run is one cycle and `hz` is the run count over the span. The rate may be above half the frame rate, where
    the pattern aliases into runs of uneven width; counting runs still gives the rate the editor set."""
    n, fps = f.n, f.fps
    mean = f.luma_mean.astype(np.float64)
    hid = hidden_frames(f)
    depth = np.zeros(n)
    win = max(5, int(round(0.18 * fps)))
    for (s, e) in shots:
        if e - s < 8:
            continue
        for k in range(s, e):
            lo, hi = max(s, k - win), min(e, k + win + 1)
            ref = np.percentile(mean[lo:hi], 80)
            if ref > 8:
                depth[k] = 1.0 - mean[k] / ref
    dip = (depth > 0.05) & ~hid
    runs = _runs(dip)
    used = np.zeros(n, bool)
    out: List[FxEvent] = []
    gap_max = max(3, int(round(0.22 * fps)))
    i = 0
    while i < len(runs):
        j = i
        while j + 1 < len(runs) and runs[j + 1][0] - runs[j][1] - 1 <= gap_max:
            j += 1
        grp = runs[i: j + 1]
        if len(grp) >= 4:
            first, last = grp[0][0], grp[-1][1]
            span = (last - first + 1) / fps
            centers = np.array([(a + b) / 2.0 for a, b in grp])
            period = float(np.median(np.diff(centers))) / fps          # seconds between dim runs
            jitter = float(np.std(np.diff(centers))) / fps
            # regular enough: the period varies by less than a third, or the pattern is aliased (period under 3 frames)
            if period > 0 and (jitter < period / 3.0 or period * fps < 3.2):
                hz = len(grp) / (len(grp) * period)                      # = 1 / period
                xs = (np.arange(first, last + 1) - (first - 1)) / fps
                ys = np.array([depth[k] if dip[k] else np.nan for k in range(first, last + 1)])
                ok = np.isfinite(ys)
                A = np.stack([np.ones(ok.sum()), xs[ok]], axis=1)
                sol, *_ = np.linalg.lstsq(A, ys[ok], rcond=None)
                c0, c1 = float(sol[0]), float(sol[1])
                # depth(x) = alpha * (0.35 + 0.65 * x / dur): a line in x
                if c1 > 1e-4:
                    alpha = float(np.clip(c0 / 0.35, 0.1, 0.9))
                    dur = float(np.clip(0.65 * alpha / c1, 0.2, 3.0))
                else:
                    alpha = float(np.clip(np.median(ys[ok]), 0.1, 0.9))
                    dur = float(span + period / 2)
                out.append(FxEvent("flicker", max(0, first - int(round(period * fps / 2))), {"hz": 1.0 / period, "alpha": alpha, "dur": dur}, 1.0))
                used[max(0, first - 1): last + 2] = True
        i = j + 1
    return out, used


# --------------------------------------------------------------------------------------- flash
def _flash_alpha(f: Features, s: int, e: int, skip: np.ndarray, hid: np.ndarray) -> np.ndarray:
    """Per-frame flash strength in [-1, 1]: positive toward white, negative toward black, against the shot's own look."""
    ref = ~skip[s:e] & ~hid[s:e]
    p05 = f.pct[s:e, 1].astype(np.float64)
    p95 = f.pct[s:e, 3].astype(np.float64)
    mean = f.luma_mean[s:e].astype(np.float64)
    std = f.luma_std[s:e].astype(np.float64)
    lo_b, hi_b = _median(p05, ref), _median(p95, ref)
    mean_b, std_b = _median(mean, ref), _median(std, ref)
    out = np.zeros(e - s)
    if not np.isfinite(lo_b) or std_b < 4:
        return out
    for i in range(e - s):
        if skip[s + i]:
            continue
        blank = bool(f.blank[s + i])
        if hid[s + i] and not blank:
            continue                                    # impact frames carry no tone information
        aw = (p05[i] - lo_b) / max(1.0, 255.0 - lo_b)
        ab = 1.0 - p95[i] / max(1.0, hi_b)
        contrast = 1.0 - std[i] / max(1.0, std_b)
        if mean[i] > mean_b and aw > 0.08 and contrast > 0.4 * aw:
            out[i] = min(1.0, aw)
        elif mean[i] < mean_b and ab > 0.08 and contrast > 0.4 * ab:
            out[i] = -min(1.0, ab)
    return out


def _fit_flash(obs: np.ndarray, fps: float) -> Tuple[float, float, float, float]:
    """obs[i] is the measured strength at frame f0 + i. The event may start up to one frame before f0, and the
    first frame of a flash is held at full strength, so the sub-frame offset tau decides how many frames are held.
    Returns (alpha, dur, tau, r2)."""
    k = np.arange(obs.size)

    def model(p: np.ndarray) -> np.ndarray:
        a, d, tau = p
        x = k / fps + tau
        return a * np.exp(-np.maximum(0.0, x - 1.0 / fps) / max(0.02, d) * 2.3)

    best = None
    for d0 in (0.04, 0.08, 0.15, 0.3):
        for t0 in (0.0, 0.5 / fps, 0.95 / fps):
            r = least_squares(
                lambda p: model(p) - obs, x0=[float(max(obs.max(), 0.1)), d0, t0],
                bounds=([0.05, 0.02, 0.0], [1.0, 0.8, 1.0 / fps]), x_scale=[0.1, 0.05, 0.01],
            )
            if best is None or r.cost < best.cost:
                best = r
    assert best is not None
    a, d, tau = (float(v) for v in best.x)
    res = float(np.sum((model(best.x) - obs) ** 2))
    tot = float(np.sum((obs - obs.mean()) ** 2)) + 1e-9
    return a, d, tau, 1.0 - res / tot


# A screen hit decays in well under half a second. The fit is bounded at 0.8 s, so a result near the bound is a
# slow exposure change in the footage (a sunset, a lamp), which the effect model must not claim.
MAX_FLASH_SEC = 0.6


def detect_flash(f: Features, shots: List[Tuple[int, int]], skip: np.ndarray) -> List[FxEvent]:
    hid = hidden_frames(f)
    out: List[FxEvent] = []
    fps = f.fps
    for (s, e) in shots:
        if e - s < 3:
            continue
        a = _flash_alpha(f, s, e, skip, hid)
        for sign, color in ((1.0, "white"), (-1.0, "black")):
            v = np.where(sign * a > 0.04, sign * a, 0.0)
            for r0, r1 in _runs(v > 0):
                if v[r0: r1 + 1].max() < 0.12:
                    continue
                # a flash that began inside the previous frames of the run's left edge is cut by the shot start
                f0 = s + r0
                end = min(e, s + r1 + 1 + 3)
                obs = np.array([v[i] if (s + i) < e else 0.0 for i in range(r0, min(len(v), r1 + 1 + 3))])
                # full-white or full-black frames are exact, the rest come from the percentile estimate
                alpha, dur, tau, r2 = _fit_flash(obs, fps)
                if dur > MAX_FLASH_SEC:
                    continue                            # a decay this slow is the picture changing, not a flash
                out.append(FxEvent("flash", f0, {"color": color, "dur": dur, "alpha": alpha}, r2, False, {"peak": float(v[r0: r1 + 1].max()), "tau": tau}))
    return out


# --------------------------------------------------------------------------------------- rgb split
def detect_rgb_split(f: Features, shots: List[Tuple[int, int]], extra_hidden: Optional[np.ndarray] = None) -> List[FxEvent]:
    hid = hidden_frames(f)
    if extra_hidden is not None:
        hid = hid | extra_hidden
    fps, W = f.fps, float(f.width)
    px = f.rgb_dx.astype(np.float64)
    out: List[FxEvent] = []
    thr = max(1.5, 0.004 * W)
    for (s, e) in shots:
        if e - s < 3:
            continue
        seg = np.where(hid[s:e], np.nan, px[s:e])
        hot = np.where(np.isfinite(seg) & (seg > thr), True, False)
        runs = _runs(hot, gap=1)
        # drop runs that are not decaying: a steady offset is a lens fringe, not an effect
        for r0, r1 in runs:
            k1 = s + r0
            # the effect began with the shot when every frame before the first measurable one is hidden
            # (impact frames, blank frames, a strong flash) and that frame is near the start of the shot
            vis = np.flatnonzero(~hid[s:e])
            first_vis = s + int(vis[0]) if vis.size else s
            hidden_before = r0 > 0 and k1 == first_vis and bool(np.all(hid[s: k1])) and k1 - s <= max(6, int(round(0.25 * fps)))
            f0 = s if (r0 == 0 or hidden_before) else k1
            inferred = f0 == s and k1 != s
            horizon = min(e, f0 + int(round(0.9 * fps)) + 1)
            ks = np.arange(f0, horizon)
            ys = np.array([px[k] if not hid[k] else np.nan for k in ks])
            ok = np.isfinite(ys)
            if ok.sum() < 3:
                continue

            def model(p: np.ndarray) -> np.ndarray:
                a, d, b = p
                return b + a * np.exp(-(ks[ok] - f0) / fps / max(0.03, d) * 2.3)

            best = None
            for d0 in (0.08, 0.16, 0.3):
                r = least_squares(lambda p: model(p) - ys[ok], x0=[float(np.nanmax(ys)), d0, 0.2], bounds=([thr * 0.7, 0.03, 0.0], [0.08 * W, 1.0, 1.5]), x_scale=[1.0, 0.05, 0.2])
                if best is None or r.cost < best.cost:
                    best = r
            assert best is not None
            a, d, b = (float(v) for v in best.x)
            res = float(np.sum((model(best.x) - ys[ok]) ** 2))
            tot = float(np.sum((ys[ok] - np.mean(ys[ok])) ** 2)) + 1e-9
            out.append(FxEvent("rgb_split", f0, {"frac": a / W, "decay": d}, 1.0 - res / tot, inferred, {"floor_px": b}))
    return out


# --------------------------------------------------------------------------------------- letterbox
def detect_letterbox(f: Features) -> Tuple[List[FxEvent], Optional[Dict[str, float]]]:
    """Returns slam events and, when bars are present from the first frame to the last, a static letterbox."""
    n, fps, H = f.n, f.fps, float(f.height)
    hid = hidden_frames(f)
    dark = (f.pct[:, 3] < 30)       # a black dip makes every row dark; bars cannot be told apart then
    top, bot = f.bar_top.astype(np.float64), f.bar_bot.astype(np.float64)
    # Bars are symmetric. A watermark or caption drawn on one bar cuts the measured height of that side, so take
    # the larger side when the smaller one is at least a third of it. A black band on one side only stays 0.
    lo, hi = np.minimum(top, bot), np.maximum(top, bot)
    bars = np.where(lo >= 0.34 * hi, hi, lo)
    bars[hid | dark] = np.nan
    present = np.where(np.isfinite(bars), bars > 0.02 * H, False)
    runs = _runs(present | (~np.isfinite(bars) & _fill(present, bars)), gap=1)
    events: List[FxEvent] = []
    static = None
    for a, b in runs:
        if b - a + 1 < 4:
            continue
        seg = bars[a: b + 1]
        plateau = float(np.nanmedian(seg[len(seg) // 2:])) if len(seg) > 4 else float(np.nanmedian(seg))
        frac = plateau / H
        if a == 0 and b >= n - 2:
            static = {"frac": frac}
            continue
        # The bars have height 0 at the first affected frame (ease-out cubic), so that frame is one before the first visible bar.
        f0 = max(0, a - 1)
        # time to reach 90 % of the plateau: 1 - (1 - p)^3 = 0.9 -> p = 0.536
        t90 = None
        for i, v in enumerate(seg):
            if np.isfinite(v) and v >= 0.9 * plateau:
                t90 = (i + (a - f0)) / fps
                break
        t_in = max(0.04, t90 / 0.536) if t90 else 0.12
        until = (b + 1) / fps
        events.append(FxEvent("letterbox", f0, {"frac": frac, "in": float(min(t_in, 0.6)), "until": float(until)}))
    return events, static


def _fill(present: np.ndarray, bars: np.ndarray) -> np.ndarray:
    """Frames whose bar height is unknown take the state of the nearest known frame, so a flash in the middle of a bar does not split it."""
    n = present.size
    known = np.isfinite(bars)
    out = np.zeros(n, bool)
    last = False
    for i in range(n):
        if known[i]:
            last = bool(present[i])
        else:
            out[i] = last
    nxt = False
    for i in range(n - 1, -1, -1):
        if known[i]:
            nxt = bool(present[i])
        else:
            out[i] = out[i] and nxt
    return out


# --------------------------------------------------------------------------------------- blur in
def detect_blur_in(f: Features, shots: List[Tuple[int, int]], frame_reader: Optional[Callable[[int], np.ndarray]], skip: Optional[np.ndarray] = None) -> List[FxEvent]:
    """Defocus at the start of a shot that sharpens over a few frames. Needs one decoded frame per candidate
    to turn sharpness into a blur radius."""
    if frame_reader is None:
        return []
    out: List[FxEvent] = []
    hid = hidden_frames(f)
    if skip is not None:
        hid = hid | skip
    fps, W = f.fps, float(f.width)
    std2 = np.maximum(f.luma_std.astype(np.float64) ** 2, 1.0)
    sharp = f.sharp.astype(np.float64) / std2
    for (s, e) in shots:
        if e - s < int(0.5 * fps):
            continue
        late = np.arange(s + int(round(0.35 * fps)), e)
        late = late[~hid[late]]
        if late.size < 3:
            continue
        S_b = float(np.median(sharp[late]))
        if S_b <= 0:
            continue
        first = [k for k in range(s, min(e, s + int(round(0.7 * fps)))) if not hid[k]]
        if not first:
            continue
        r = np.array([sharp[k] / S_b for k in first])
        if r[0] > 0.55:
            continue
        # sharpness must recover within the opening of the shot
        if not (r.max() > 0.85):
            continue
        ref_k = int(late[len(late) // 2])
        try:
            ref = frame_reader(ref_k)
        except Exception:
            continue
        gray = cv2.cvtColor(ref, cv2.COLOR_BGR2GRAY)
        H = gray.shape[0]
        c0, c1 = int(H * 0.12), int(H * 0.88)
        sig_grid = np.concatenate([[0.0], np.arange(0.4, 24.0, 0.4)])
        curve = []
        for sg in sig_grid:
            g = gray if sg == 0 else cv2.GaussianBlur(gray, (0, 0), sg)
            curve.append(float(cv2.Laplacian(g[c0:c1], cv2.CV_32F).var()) / max(1.0, float(g[c0:c1].std()) ** 2))
        curve = np.maximum.accumulate(np.array(curve)[::-1])[::-1]        # non-increasing in sigma
        curve = curve / max(curve[0], 1e-9)                               # forward model: sharpness ratio at sigma
        ks = np.array(first)
        xs = (ks - s) / fps
        obs = np.log(np.clip(r, 0.02, 1.5))
        best = None
        # The blur is applied before the codec, so block noise puts a floor under the measured sharpness.
        for floor in (0.0, 0.06, 0.12, 0.18, 0.24, 0.3):
            for dur in np.arange(0.06, 0.62, 0.02):
                shape = np.clip(1.0 - xs / dur, 0.0, 1.0) ** 3
                for R in np.arange(0.006, 0.085, 0.002) * W:
                    pr_ = floor + (1.0 - floor) * np.interp(R * shape, sig_grid, curve)
                    pred = np.log(np.clip(pr_, 0.02, 1.5))
                    cost = float(np.sum((pred - obs) ** 2)) + 0.4 * floor
                    if best is None or cost < best[0]:
                        best = (cost, float(dur), float(R))
        if best is None:
            continue
        cost, dur, R = best
        if R < 0.008 * W:
            continue                  # a blur this small is the softness of the codec, not an effect
        tot = float(np.sum((obs - obs.mean()) ** 2)) + 1e-9
        r2 = 1.0 - cost / tot
        if r2 < 0.6:
            continue
        out.append(FxEvent("blur_in", s, {"dur": dur, "radius": min(0.1, R / W)}, r2))
    return out


def flash_cover(f: Features, flashes: List[FxEvent], min_alpha: float = 0.35) -> np.ndarray:
    """Frames on which a fitted flash is still at least `min_alpha` strong: their edges are washed out, so
    fine measurements (channel offset, sharpness) on them are not reliable."""
    n, fps = f.n, f.fps
    out = np.zeros(n, bool)
    for e in flashes:
        a, d = float(e.params["alpha"]), max(0.02, float(e.params["dur"]))
        tau = float(e.meta.get("tau", 0.0))
        for k in range(e.frame, min(n, e.frame + int(fps * 2))):
            x = (k - e.frame) / fps + tau
            al = a * (1.0 if x < 1.0 / fps - 1e-6 else math.exp(-(x - 1.0 / fps) / d * 2.3))
            if al >= min_alpha:
                out[k] = True
            elif k > e.frame + 1:
                break
    return out
