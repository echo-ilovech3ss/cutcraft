"""
grade.py: fit the colour grade of a reference reel, and read, write and apply .cube LUTs.

The grade is fitted by analysis-by-synthesis with the same functions the renderer uses (grade_ops):
the search keeps the parameters that, applied to a neutral image set, reproduce the colour statistics
measured on the reference's clean frames. Frames under a flash, a dip, a flicker dip, an impact frame or
a dissolve are left out of the measurement.

A grade fitted this way is relative to the neutral set. It describes the reference's look against typical
footage. For an exact match on the user's own footage, call `fit_grade(target, neutral=user_frames)`:
the same search then reproduces the reference look on those frames.

The `.cube` file is the fitted grade baked into a 3D LUT (default 33 points), so it also works in
Resolve, Premiere, CapCut and ffmpeg's `lut3d` filter. `read_cube` and `apply_cube` let a user-supplied
LUT replace the parametric grade.
"""
from __future__ import annotations

import os
from typing import Any, Dict, List, Optional, Sequence, Tuple

import cv2
import numpy as np
from scipy.optimize import least_squares
from scipy.ndimage import map_coordinates

import grade_ops

NEUTRAL_ID = "canonical_neutral_v2"

# search bounds, the same ranges grade_ops documents
_LO = np.array([-0.45, 0.0, 0.0, 0.25, -0.15, -0.15, -0.15, -0.15, -0.15, -0.15])
_HI = np.array([0.45, 0.2, 0.2, 1.6, 0.15, 0.15, 0.15, 0.15, 0.15, 0.15])

# scale of each entry of the statistics vector: luma percentiles and std, saturation, then (a, b) of shadows, mids, highs
_SCALE = np.array([0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.04] + [0.012] * 6)


def _params_to_grade(p: np.ndarray) -> Dict[str, Any]:
    return {
        "contrast": float(p[0]), "crush": float(p[1]), "lift": float(p[2]), "saturation": float(p[3]),
        "shadow_tint": [float(p[4]), float(p[5]), float(p[6])],
        "highlight_tint": [float(p[7]), float(p[8]), float(p[9])],
    }


def _grade_to_params(g: Dict[str, Any]) -> np.ndarray:
    sh = g.get("shadow_tint") or [0, 0, 0]
    hi = g.get("highlight_tint") or [0, 0, 0]
    return np.array([
        g.get("contrast", 0.0), g.get("crush", 0.0), g.get("lift", 0.0), g.get("saturation", 1.0), *sh, *hi,
    ], np.float64)


def _to_float(imgs: Sequence[np.ndarray]) -> List[np.ndarray]:
    out = []
    for f in imgs:
        a = cv2.resize(f, (64, 36), interpolation=cv2.INTER_AREA) if f.dtype == np.uint8 else f
        out.append(a.astype(np.float32) / 255.0 if a.dtype == np.uint8 else a.astype(np.float32))
    return out


def synth_vector(p: np.ndarray, neutral: Sequence[np.ndarray]) -> np.ndarray:
    """Statistics vector of the neutral set after the grade `p`. `neutral` is a list of float32 0..1 BGR images
    (use `_to_float`). Float maths, so the objective is smooth in the parameters."""
    g = _params_to_grade(p)
    frames = [grade_ops.apply_grade_float(f, g) for f in neutral]
    return grade_ops.stats_vector(grade_ops.colour_stats_float(frames))


def reference_stats(thumbs_bgr: Sequence[np.ndarray], bar_frac: float = 0.0) -> Dict[str, Any]:
    """Colour statistics of clean reference frames. The outer rows are dropped so letterbox bars, whether they
    slam in during the reel or stay for all of it, never count as black pixels of the grade."""
    crop = max(0.12, bar_frac + 0.02)
    out = []
    for t in thumbs_bgr:
        h = t.shape[0]
        out.append(t[int(h * crop): int(h * (1.0 - crop))])
    return grade_ops.colour_stats(out)


_LUMA = slice(0, 8)       # luma percentiles and std in the statistics vector
_SAT = slice(8, 9)
_CHROMA = slice(9, 15)    # (a, b) of the shadow, mid and highlight thirds
# weak pull toward the neutral grade, so a value that the statistics cannot separate stays small
_PRIOR = np.array([1.0, 1.2, 1.2, 0.8] + [1.6] * 6)


def fit_grade(
    target_stats: Dict[str, Any],
    neutral: Optional[Sequence[np.ndarray]] = None,
    starts: Optional[Sequence[Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    """Returns {"params": grade dict, "residual": rms in scaled units, "neutral": id, ...}.

    Three stages keep the search well posed: the tone curve (contrast, crush, lift) is fitted to the luma
    statistics, saturation to the mean saturation, and the tints to the chroma of shadows, mids and highlights.
    A joint polish then refines all ten parameters together."""
    neutral_imgs = _to_float(list(neutral) if neutral is not None else grade_ops.neutral_images())
    target = grade_ops.stats_vector(target_stats)
    ident = np.array([0, 0, 0, 1.0, 0, 0, 0, 0, 0, 0], np.float64)

    def full_resid(p: np.ndarray) -> np.ndarray:
        r = (synth_vector(p, neutral_imgs) - target) / _SCALE
        return np.concatenate([r, (p - ident) * _PRIOR * 0.5])

    # stage A: tone curve, coarse grid then refinement
    cands = []
    for c in np.linspace(-0.3, 0.4, 15):
        for cr in (0.0, 0.01, 0.02, 0.04, 0.07, 0.11, 0.16):
            for li in (0.0, 0.01, 0.02, 0.04, 0.07, 0.11):
                p = ident.copy()
                p[:3] = (c, cr, li)
                v = synth_vector(p, neutral_imgs)
                cands.append((float(np.sum(((v - target)[_LUMA] / _SCALE[_LUMA]) ** 2)), p))
    cands.sort(key=lambda t: t[0])
    best_p, best_c = ident, np.inf
    for _, p0 in cands[:4]:
        def ra(q: np.ndarray, p0=p0) -> np.ndarray:
            p = p0.copy()
            p[:3] = q
            return (synth_vector(p, neutral_imgs) - target)[_LUMA] / _SCALE[_LUMA]
        r = least_squares(ra, p0[:3], bounds=(_LO[:3], _HI[:3]), diff_step=1e-3, x_scale=[0.1, 0.03, 0.03])
        if r.cost < best_c:
            best_c = r.cost
            best_p = p0.copy()
            best_p[:3] = r.x
    # stage B: saturation
    sats = np.linspace(0.25, 1.6, 28)
    costs = []
    for sv in sats:
        p = best_p.copy()
        p[3] = sv
        costs.append(float(np.sum(((synth_vector(p, neutral_imgs) - target)[_SAT] / _SCALE[_SAT]) ** 2)))
    best_p = best_p.copy()
    best_p[3] = float(sats[int(np.argmin(costs))])
    # stage C: tints against the chroma statistics (plus saturation, which the tints also move)
    def rc(q: np.ndarray) -> np.ndarray:
        p = best_p.copy()
        p[4:] = q
        v = (synth_vector(p, neutral_imgs) - target) / _SCALE
        return np.concatenate([v[_CHROMA], v[_SAT], q * 0.3])
    r = least_squares(rc, np.zeros(6), bounds=(_LO[4:], _HI[4:]), diff_step=1e-3, x_scale=0.03)
    best_p[4:] = r.x
    inits = [best_p] + [_grade_to_params(st) for st in (starts or [])]
    best = None
    for x0 in inits:
        x0 = np.clip(x0, _LO + 1e-4, _HI - 1e-4)
        rr = least_squares(full_resid, x0, bounds=(_LO, _HI), x_scale=np.array([0.1, 0.03, 0.03, 0.2] + [0.03] * 6), diff_step=1e-3, max_nfev=100)
        if best is None or rr.cost < best.cost:
            best = rr
    assert best is not None
    grade = _params_to_grade(best.x)
    fitted = synth_vector(best.x, neutral_imgs)
    rms = float(np.sqrt(np.mean(((fitted - target) / _SCALE) ** 2)))
    return {
        "params": grade,
        "residual": rms,
        "neutral": NEUTRAL_ID if neutral is None else "user_frames",
        "target_vector": [float(x) for x in target],
        "fitted_vector": [float(x) for x in fitted],
    }


def is_graded(fit: Dict[str, Any]) -> bool:
    return not grade_ops.is_neutral(fit["params"])


# ----------------------------------------------------------------------------------------- .cube
def bake_cube(grade: Dict[str, Any], size: int = 33) -> np.ndarray:
    """LUT array [b, g, r, 3] of RGB floats in 0..1."""
    idx = np.arange(size)
    B, G, R = np.meshgrid(idx, idx, idx, indexing="ij")
    bgr = (np.stack([B, G, R], axis=-1) * (255.0 / (size - 1)) + 0.5).astype(np.uint8).reshape(size * size, size, 3)
    out = grade_ops.apply_grade(bgr, grade).reshape(size, size, size, 3).astype(np.float32) / 255.0
    return out[..., ::-1].copy()


def write_cube(path: str, lut_rgb: np.ndarray, title: str = "cutcraft grade") -> None:
    n = lut_rgb.shape[0]
    os.makedirs(os.path.dirname(os.path.abspath(path)) or ".", exist_ok=True)
    with open(path, "w") as fh:
        fh.write(f'TITLE "{title}"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n')
        for row in lut_rgb.reshape(-1, 3):
            fh.write(f"{row[0]:.6f} {row[1]:.6f} {row[2]:.6f}\n")


def read_cube(path: str) -> np.ndarray:
    size = 0
    dmin, dmax = np.zeros(3), np.ones(3)
    vals: List[List[float]] = []
    with open(path) as fh:
        for line in fh:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            head = line.split()[0].upper()
            if head == "LUT_3D_SIZE":
                size = int(line.split()[1])
            elif head == "DOMAIN_MIN":
                dmin = np.array([float(x) for x in line.split()[1:4]])
            elif head == "DOMAIN_MAX":
                dmax = np.array([float(x) for x in line.split()[1:4]])
            elif head in ("TITLE", "LUT_1D_SIZE", "LUT_1D_INPUT_RANGE", "LUT_3D_INPUT_RANGE"):
                if head == "LUT_1D_SIZE":
                    raise ValueError("1D .cube LUTs are not supported")
                continue
            else:
                parts = line.split()
                if len(parts) == 3:
                    vals.append([float(x) for x in parts])
    if size < 2 or len(vals) != size ** 3:
        raise ValueError(f"bad .cube file: size {size}, {len(vals)} rows")
    lut = np.asarray(vals, np.float32).reshape(size, size, size, 3)
    lut = (lut - 0.0) * 1.0
    if not (np.allclose(dmin, 0) and np.allclose(dmax, 1)):
        lut = (lut - dmin) / np.maximum(dmax - dmin, 1e-6)
    return lut


def apply_cube(frame_bgr: np.ndarray, lut_rgb: np.ndarray) -> np.ndarray:
    """Trilinear lookup of a BGR uint8 frame in an RGB cube [b, g, r, 3]."""
    n = lut_rgb.shape[0]
    h, w = frame_bgr.shape[:2]
    c = frame_bgr.reshape(-1, 3).astype(np.float32) * ((n - 1) / 255.0)
    coords = [c[:, 0], c[:, 1], c[:, 2]]                      # indices in [b, g, r] order
    out_rgb = np.empty((c.shape[0], 3), np.float32)
    for ch in range(3):
        out_rgb[:, ch] = map_coordinates(lut_rgb[..., ch], coords, order=1, mode="nearest")
    out_bgr = np.clip(out_rgb[:, ::-1] * 255.0 + 0.5, 0, 255).astype(np.uint8)
    return out_bgr.reshape(h, w, 3)
