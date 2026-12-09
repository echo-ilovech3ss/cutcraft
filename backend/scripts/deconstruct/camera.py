"""
camera.py: fits the camera-space effects (zoom punch, shake) to the measured per-frame pose steps.

The deconstructor never reads an effect off a single frame. It explains the measured motion with the
effect models defined in docs/edit-dna.schema.json and keeps the parameters that reproduce the motion.

The fit is done on pose *steps* (frame-to-frame motion), not on a chained pose. A step that could not be
measured (a cut, an impact frame, a blurred frame) is simply a missing sample, so an effect whose first
frames are hidden is still fitted from the frames that remain, and no chaining error builds up.

Models (x = seconds since the event, E(x) = exp(-x / decay * 2.3), so `decay` is the 90 % settle time):
    zoom_punch  log-scale g(x) = log(1 + (scale - 1) * min(x / 0.025, 1) * E(max(0, x - 0.025)))
    shake       for each of tx, ty, rot:  A_c * E(x) * cos(2 pi hz x + phi_c)   (tx, ty in fractions of width)
`amp` is the larger of the tx and ty amplitudes and `rot_deg` is the rotation amplitude.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple

import numpy as np
from scipy.optimize import least_squares

from .features import Features

ATTACK_SEC = 0.025
REF_FPS = 30.0                  # the per-frame thresholds below are stated at this rate and scale as 1/fps
MIN_SCALE_STEP = 0.012          # log scale per frame that counts as a zoom hit
MIN_SHAKE_STEP = 0.0042         # fraction of width per frame that counts as a shake hit
MIN_SHAKE_AMP = 0.004           # fraction of width


def _E(x: np.ndarray, decay: float) -> np.ndarray:
    return np.where(x >= 0, np.exp(-np.maximum(x, 0.0) / max(0.02, decay) * 2.3), 0.0)


def zoom_g(x: np.ndarray, peak: float, decay: float) -> np.ndarray:
    att = np.clip(x / ATTACK_SEC, 0.0, 1.0)
    env = att * np.exp(-np.maximum(0.0, x - ATTACK_SEC) / max(0.02, decay) * 2.3)
    return np.where(x >= 0, np.log1p((peak - 1.0) * env), 0.0)


def _robust_sigma(v: np.ndarray) -> float:
    v = v[np.isfinite(v)]
    if v.size < 4:
        return 0.0
    return float(1.4826 * np.median(np.abs(v - np.median(v))))


@dataclass
class CameraEvent:
    type: str                   # "zoom_punch" or "shake"
    frame: int                  # first affected frame
    params: Dict[str, float]
    r2: float                   # fraction of the step energy the model explains
    onset_inferred: bool = False
    window: Tuple[int, int] = (0, 0)


# ---------------------------------------------------------------------------------- zoom
def fit_zoom(steps: np.ndarray, ks: np.ndarray, f0: int, fps: float) -> Optional[Dict[str, float]]:
    """Fit a zoom punch whose first affected frame is f0 to the log-scale steps `steps` at frames `ks`.
    The first affected frame is x = 0: events are placed on the frame grid, which is what the picture shows."""
    ok = np.isfinite(steps)
    if ok.sum() < 4:
        return None
    ks, st = ks[ok], steps[ok]

    def model(p: np.ndarray) -> np.ndarray:
        peak, decay, v = p
        xk = (ks - f0) / fps
        xkm = (ks - 1 - f0) / fps
        return zoom_g(xk, peak, decay) - zoom_g(xkm, peak, decay) + v

    best = None
    for peak0 in (1.06, 1.15, 1.3):
        for decay0 in (0.12, 0.25, 0.5):
            r = least_squares(
                lambda p: model(p) - st,
                x0=[peak0, decay0, float(np.median(st))],
                bounds=([1.004, 0.04, -0.02], [1.8, 1.5, 0.02]),
                x_scale=[0.1, 0.1, 0.005],
            )
            if best is None or r.cost < best.cost:
                best = r
    assert best is not None
    peak, decay, v = best.x
    resid = float(np.sum((model(best.x) - st) ** 2))
    tot = float(np.sum((st - np.median(st)) ** 2)) + 1e-12
    return {"scale": float(peak), "decay": float(decay), "v": float(v), "r2": 1.0 - resid / tot, "n": int(ok.sum())}


# ---------------------------------------------------------------------------------- shake
def _shake_basis(ks: np.ndarray, f0: int, fps: float, hz: float, decay: float) -> Tuple[np.ndarray, np.ndarray]:
    """Step basis of E(x) cos(wx) and E(x) sin(wx): g(k) - g(k-1)."""
    w = 2 * math.pi * hz

    def g(frames: np.ndarray) -> Tuple[np.ndarray, np.ndarray]:
        x = (frames - f0) / fps
        e = _E(x, decay)
        return e * np.cos(w * x), e * np.sin(w * x)

    c1, s1 = g(ks)
    c0, s0 = g(ks - 1)
    return c1 - c0, s1 - s0


def fit_shake(
    steps: np.ndarray, ks: np.ndarray, f0: int, fps: float, width: float, rot_scale: float = 1.0
) -> Optional[Dict[str, float]]:
    """steps: [m, 3] (tx, ty, rot_deg). tx and ty are divided by `width`. Returns the best shared (hz, decay, tau)."""
    ok = np.all(np.isfinite(steps), axis=1)
    if ok.sum() < 6:
        return None
    ks, st = ks[ok], steps[ok].astype(np.float64).copy()
    st[:, 0] /= width
    st[:, 1] /= width
    st[:, 2] *= rot_scale
    chan_w = np.array([1.0, 1.0, 1.0])
    # rotation is in degrees: bring it to the scale of the width fractions so one channel does not dominate
    sd = np.maximum(np.std(st, axis=0), 1e-9)
    chan_w = 1.0 / sd

    hz_grid = np.arange(2.0, min(30.0, 0.46 * fps) + 1e-6, 0.5)
    decay_grid = np.array([0.08, 0.12, 0.17, 0.24, 0.32, 0.42, 0.55, 0.7, 0.9, 1.2])
    best = None
    for hz in hz_grid:
        for decay in decay_grid:
            bc, bs = _shake_basis(ks, f0, fps, float(hz), float(decay))
            X = np.stack([np.ones_like(bc), bc, bs], axis=1)
            tot = 0.0
            for c in range(3):
                sol, *_ = np.linalg.lstsq(X, st[:, c], rcond=None)
                r = X @ sol - st[:, c]
                tot += float(np.sum((r * chan_w[c]) ** 2))
            if best is None or tot < best[0]:
                best = (tot, float(hz), float(decay))
    assert best is not None
    # local refinement of (hz, decay, tau) with the linear parts solved inside
    def resid_fn(p: np.ndarray) -> np.ndarray:
        hz, decay = p
        bc, bs = _shake_basis(ks, f0, fps, float(hz), float(decay))
        X = np.stack([np.ones_like(bc), bc, bs], axis=1)
        out = []
        for c in range(3):
            sol, *_ = np.linalg.lstsq(X, st[:, c], rcond=None)
            out.append((X @ sol - st[:, c]) * chan_w[c])
        return np.concatenate(out)

    r = least_squares(
        resid_fn, x0=[best[1], best[2]], bounds=([1.5, 0.05], [min(32.0, 0.48 * fps), 1.5]), x_scale=[0.5, 0.05],
    )
    hz, decay = (float(v) for v in r.x)
    bc, bs = _shake_basis(ks, f0, fps, hz, decay)
    X = np.stack([np.ones_like(bc), bc, bs], axis=1)
    amps, res_e, tot_e = [], 0.0, 0.0
    for c in range(3):
        sol, *_ = np.linalg.lstsq(X, st[:, c], rcond=None)
        amps.append(float(math.hypot(sol[1], sol[2])))
        res_e += float(np.sum((X @ sol - st[:, c]) ** 2) * chan_w[c] ** 2)
        tot_e += float(np.sum((st[:, c] - np.median(st[:, c])) ** 2) * chan_w[c] ** 2)
    return {
        "cost": res_e,
        "amp": max(amps[0], amps[1]),
        "rot_deg": amps[2] / rot_scale,
        "hz": hz, "decay": decay,
        "r2": 1.0 - res_e / max(tot_e, 1e-12), "n": int(ok.sum()),
        "amps": amps,
    }


# ---------------------------------------------------------------------------------- detection
def _runs(mask: np.ndarray, min_len: int = 1, gap: int = 0) -> List[Tuple[int, int]]:
    """Runs of True as inclusive (start, end), merging runs separated by <= gap False samples."""
    idx = np.flatnonzero(mask)
    if idx.size == 0:
        return []
    out = []
    s = p = int(idx[0])
    for i in idx[1:]:
        i = int(i)
        if i - p - 1 <= gap:
            p = i
            continue
        out.append((s, p))
        s = p = i
    out.append((s, p))
    return [(a, b) for a, b in out if b - a + 1 >= min_len]


def detect(f: Features, shots: List[Tuple[int, int]], unmatched: Optional[List[Dict[str, Any]]] = None) -> List[CameraEvent]:
    """Camera events for every shot. Pose steps that touch a cut, an impact frame or a blank frame are
    already NaN in `f.step`, so they are missing samples here."""
    fps = f.fps
    W = float(f.width)
    min_sep = max(3, int(round(0.12 * fps)))
    k_fps = REF_FPS / fps
    min_scale_step, min_shake_step = MIN_SCALE_STEP * k_fps, MIN_SHAKE_STEP * k_fps
    events: List[CameraEvent] = []
    step = f.step.astype(np.float64)
    sharp = f.sharp.astype(np.float64) / np.maximum(f.luma_std.astype(np.float64) ** 2, 1.0)
    for (s, e) in shots:
        if e - s < 4:
            continue
        ks_all = np.arange(s + 1, e)                      # step[k] is the motion k-1 -> k, never across the cut
        remaining = step[s + 1: e].copy()                  # channels: dlogs, drot, dtx, dty
        # A scale step that touches a strongly defocused frame (a blur-in) cannot be tracked reliably: the tracker
        # returns confident but wrong values. Treat those steps as missing; the zoom fit infers the onset.
        late = np.arange(min(e - 1, s + int(round(0.4 * fps))), e)
        if late.size >= 4:
            settled = float(np.median(sharp[late]))
            if settled > 0:
                soft = (sharp[s:e] / settled) < 0.55
                soft_step = soft[1:] | soft[:-1]
                # Translation and rotation survive a defocus, the scale estimate does not.
                remaining[soft_step, 0] = np.nan
        valid_z = np.isfinite(remaining[:, 0])
        valid_t = np.isfinite(remaining[:, 2]) & np.isfinite(remaining[:, 3]) & np.isfinite(remaining[:, 1])
        if valid_t.sum() < 6:
            continue
        first_z = int(ks_all[valid_z][0]) if valid_z.any() else e
        first_t = int(ks_all[valid_t][0])
        lead_gap_z = first_z > s + 1
        lead_gap_t = first_t > s + 1
        found: List[CameraEvent] = []
        for _round in range(6):
            progressed = False
            # ---------------------------------------------------------------- zoom punch
            dz = remaining[:, 0]
            base_z = float(np.nanmedian(dz))
            thr_z = max(min_scale_step, 5.0 * _robust_sigma(dz))
            hot = np.flatnonzero(np.isfinite(dz) & (dz - base_z > thr_z))
            cand = None
            if hot.size:
                cand = (int(ks_all[hot[0]]) - 1, False)
            elif lead_gap_z and not any(x.type == "zoom_punch" and x.onset_inferred for x in found) and _decay_only(dz, ks_all, first_z, min_scale_step, base_z):
                cand = (s, True)
            if cand is not None:
                f0, inferred = cand
                end = min(e, f0 + int(round(1.6 * fps)) + 1)
                sel = (ks_all >= f0 - 2) & (ks_all < end)
                fz = fit_zoom(dz[sel], ks_all[sel], f0, fps)
                dup = any(x.type == "zoom_punch" and abs(x.frame - f0) < min_sep for x in found)
                strict = inferred          # an inferred onset must be explained very well: nothing shows its peak
                if fz and fz["r2"] > (0.9 if strict else 0.6) and fz["scale"] - 1.0 > (0.03 if strict else 0.01) and not dup:
                    found.append(CameraEvent("zoom_punch", f0, {"scale": fz["scale"], "decay": fz["decay"]}, fz["r2"], inferred, (f0, end)))
                    pred = zoom_g((ks_all - f0) / fps, fz["scale"], fz["decay"]) - zoom_g((ks_all - 1 - f0) / fps, fz["scale"], fz["decay"])
                    remaining[:, 0] = remaining[:, 0] - pred
                    progressed = True
                elif hot.size:
                    # not a zoom punch (a dolly, a ramp): leave those steps alone, and say so
                    if unmatched is not None:
                        unmatched.append({"kind": "camera_zoom", "frame": int(ks_all[hot[0]]), "strength": float(dz[hot[0]] - base_z), "reason": "scale change is not a punch with an exponential settle"})
                    remaining[hot, 0] = base_z
                    progressed = True
            # ---------------------------------------------------------------- shake
            tx, ty = remaining[:, 2] / W, remaining[:, 3] / W
            vx, vy = float(np.nanmedian(tx)), float(np.nanmedian(ty))
            sp = np.hypot(tx - vx, ty - vy)
            sig_s = _robust_sigma(np.concatenate([tx[np.isfinite(tx)] - vx, ty[np.isfinite(ty)] - vy]))
            thr_s = max(min_shake_step, 6.0 * sig_s)
            hot = np.flatnonzero(np.isfinite(sp) & (sp > thr_s))
            if hot.size:
                h = int(ks_all[hot[0]])
                # The first hot step is the motion into the first affected frame, or one or two frames later
                # when the oscillation starts near a zero crossing. Pick the onset that explains the data best.
                end = min(e, h + int(round(1.5 * fps)) + 1)
                sel = (ks_all >= max(s + 1, h - 3)) & (ks_all < end)
                data = np.stack([remaining[sel, 2], remaining[sel, 3], remaining[sel, 1]], axis=1)
                fs, f0 = None, h
                hidden_onset = lead_gap_t and h == first_t       # the steps before it could not be measured
                for cf in ((s,) if hidden_onset else (h, h - 1, h - 2)):
                    if cf < s:
                        continue
                    cand_fit = fit_shake(data, ks_all[sel], cf, fps, W)
                    if cand_fit and (fs is None or cand_fit["cost"] < fs["cost"] * 0.9):
                        fs, f0 = cand_fit, cf
                inferred = (f0 == s and (lead_gap_t or h == first_t))
                dup = any(x.type == "shake" and abs(x.frame - f0) < min_sep for x in found)
                if fs and fs["r2"] > 0.55 and fs["amp"] >= MIN_SHAKE_AMP and not dup:
                    found.append(CameraEvent(
                        "shake", f0,
                        {"amp": fs["amp"], "hz": fs["hz"], "decay": fs["decay"], "rot_deg": fs["rot_deg"]},
                        fs["r2"], inferred, (f0, end),
                    ))
                    _subtract_shake(remaining, ks_all, f0, fps, W, fs, data, sel)
                    progressed = True
                else:
                    # not an oscillation (a pan, a whip): leave those steps alone, and say so
                    if unmatched is not None:
                        unmatched.append({"kind": "camera_motion", "frame": int(ks_all[hot[0]]), "strength": float(sp[hot[0]]), "reason": "translation is not a decaying oscillation"})
                    remaining[hot, 2] = vx * W
                    remaining[hot, 3] = vy * W
                    progressed = True
            if not progressed:
                break
        events.extend(found)
    return events


def _decay_only(dz: np.ndarray, ks: np.ndarray, first_valid: int, min_step: float, base: float) -> bool:
    """Pre-check for a zoom punch whose peak was hidden (by an impact frame, a flash or a blur): the first
    measured steps are below the baseline and relax toward it. The fit decides; this only skips shots where
    nothing like that is visible."""
    sel = np.where(ks >= first_valid)[0][:7]
    v = dz[sel] - base
    v = v[np.isfinite(v)]
    if v.size < 4:
        return False
    return bool(np.mean(v[:3]) < -0.25 * min_step and v[3] > v[0] and v[0] < -0.4 * min_step)


def _subtract_shake(remaining: np.ndarray, ks: np.ndarray, f0: int, fps: float, W: float, fs: Dict[str, float], data: np.ndarray, sel: np.ndarray) -> None:
    """Removes the fitted oscillation from the step record (in place), channel by channel."""
    ok = np.all(np.isfinite(data), axis=1)
    bc, bs = _shake_basis(ks[sel], f0, fps, fs["hz"], fs["decay"])
    X = np.stack([bc, bs], axis=1)
    idx_sel = np.flatnonzero(sel)
    for ch, col in ((0, 2), (1, 3), (2, 1)):
        scale = W if ch < 2 else 1.0
        y = data[:, ch] / scale
        v = float(np.nanmedian(y[ok])) if ok.any() else 0.0
        sol, *_ = np.linalg.lstsq(X[ok], y[ok] - v, rcond=None)
        remaining[idx_sel, col] = remaining[idx_sel, col] - (X @ sol) * scale
