#!/usr/bin/env python3
"""
CutCraft Shot-Aware Virtual Camera Tracker
==========================================
Replaces static whole-clip center/Sobel cropping with:
  1. Internal TV/film shot-cut detection (HSV Bhattacharyya + luma diff + flash guard)
  2. Real ML face (YuNet ONNX) + person (YOLOX COCO ONNX) detection with automatic
     dark-scene gamma+CLAHE lift (detection only, never rendered)
  3. Active-speaker mouth motion scoring when multiple faces are present
  4. Optical-flow moving-mass fallback, and clean full-width `fit` mode when no
     human or moving subject exists (NEVER crops onto empty walls, slats, or windows!)
  5. Per-shot critically-damped virtual camera path that hard-resets at every cut.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import subprocess
import threading
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np
from scipy.ndimage import gaussian_filter1d, median_filter

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
MODELS_DIR = os.path.join(SCRIPT_DIR, "models")
YUNET_PATH = os.path.join(MODELS_DIR, "face_detection_yunet_2023mar.onnx")
SFACE_PATH = os.path.join(MODELS_DIR, "face_recognition_sface_2021dec.onnx")
YOLOX_PATH = os.path.join(MODELS_DIR, "object_detection_yolox_2022nov.onnx")

_LOCK = threading.Lock()
_YUNET = None
_SFACE = None
_YOLOX = None
_YOLOX_GRIDS = None
_YOLOX_STRIDES = None

# COCO slop classes (tv=62, laptop=63, refrigerator=72, book=73, clock=74, chair=56, potted_plant=58)
SLOP_COCO_IDS = {62, 63, 72, 73, 74}


def _get_yunet():
    global _YUNET
    with _LOCK:
        if _YUNET is None and os.path.isfile(YUNET_PATH):
            _YUNET = cv2.FaceDetectorYN.create(YUNET_PATH, "", (320, 320), 0.52, 0.3, 20)
        return _YUNET


def _get_sface():
    global _SFACE
    with _LOCK:
        if _SFACE is None and os.path.isfile(SFACE_PATH):
            _SFACE = cv2.FaceRecognizerSF.create(SFACE_PATH, "")
        return _SFACE


def _get_yolox():
    global _YOLOX, _YOLOX_GRIDS, _YOLOX_STRIDES
    with _LOCK:
        if _YOLOX is None and os.path.isfile(YOLOX_PATH):
            _YOLOX = cv2.dnn.readNetFromONNX(YOLOX_PATH)
            grids = []
            strides = []
            for st in (8, 16, 32):
                hs = 640 // st
                ws = 640 // st
                yv, xv = np.meshgrid(np.arange(hs), np.arange(ws), indexing="ij")
                g = np.stack((xv, yv), axis=2).reshape(1, -1, 2)
                grids.append(g)
                strides.append(np.full((1, hs * ws, 1), st, dtype=np.float32))
            _YOLOX_GRIDS = np.concatenate(grids, axis=1).astype(np.float32)
            _YOLOX_STRIDES = np.concatenate(strides, axis=1).astype(np.float32)
        return _YOLOX, _YOLOX_GRIDS, _YOLOX_STRIDES


def dark_lift_for_detection(bgr: np.ndarray) -> np.ndarray:
    """Gamma 0.55 + CLAHE L-channel lift for dark scenes (detection ONLY, never rendered)."""
    mean_y = float(cv2.cvtColor(bgr, cv2.COLOR_BGR2GRAY).mean())
    if mean_y >= 72.0:
        return bgr
    lut = np.array([min(255, int(((i / 255.0) ** 0.55) * 255.0 + 0.5)) for i in range(256)], dtype=np.uint8)
    lifted = cv2.LUT(bgr, lut)
    lab = cv2.cvtColor(lifted, cv2.COLOR_BGR2LAB)
    l_ch, a_ch, b_ch = cv2.split(lab)
    clahe = cv2.createCLAHE(clipLimit=2.2, tileGridSize=(8, 8))
    l_ch = clahe.apply(l_ch)
    return cv2.cvtColor(cv2.merge([l_ch, a_ch, b_ch]), cv2.COLOR_LAB2BGR)


def detect_faces(bgr: np.ndarray, score_thresh: float = 0.52) -> np.ndarray:
    """Returns Nx15 YuNet face array [x,y,w,h, re_x,re_y, le_x,le_y, n_x,n_y, rm_x,rm_y, lm_x,lm_y, score]."""
    det = _get_yunet()
    if det is None:
        return np.zeros((0, 15), dtype=np.float32)
    img = dark_lift_for_detection(bgr)
    h, w = img.shape[:2]
    with _LOCK:
        det.setInputSize((w, h))
        det.setScoreThreshold(score_thresh)
        _, faces = det.detect(img)
    if faces is None or len(faces) == 0:
        return np.zeros((0, 15), dtype=np.float32)
    return faces.astype(np.float32)


def face_embedding(bgr: np.ndarray, face_row: np.ndarray) -> Optional[np.ndarray]:
    sf = _get_sface()
    if sf is None:
        return None
    img = dark_lift_for_detection(bgr)
    try:
        with _LOCK:
            aligned = sf.alignCrop(img, face_row)
            feat = sf.feature(aligned)
        v = feat.reshape(-1).astype(np.float32)
        n = float(np.linalg.norm(v))
        return (v / n) if n > 1e-6 else None
    except Exception:
        return None


def detect_yolox(bgr: np.ndarray, conf_thresh: float = 0.36) -> Tuple[List[Tuple[float, float, float, float, float]], List[Tuple[int, float, float, float, float, float]]]:
    """
    Runs Apache-2.0 YOLOX COCO ONNX (640x640 letterboxed) on CPU (~100ms).
    Returns:
      persons: [(x, y, w, h, score), ...] in input image pixel coordinates
      slop:    [(cls_id, x, y, w, h, score), ...] for TV/monitor/fridge/book/clock
    """
    net, grids, strides = _get_yolox()
    if net is None:
        return [], []
    img = dark_lift_for_detection(bgr)
    ih, iw = img.shape[:2]
    r = min(640.0 / ih, 640.0 / iw)
    nw, nh = int(round(iw * r)), int(round(ih * r))
    resized = cv2.resize(img, (nw, nh), interpolation=cv2.INTER_LINEAR)
    padded = np.full((640, 640, 3), 114, dtype=np.uint8)
    padded[:nh, :nw] = resized
    blob = padded.transpose(2, 0, 1)[None, :, :, :].astype(np.float32)

    with _LOCK:
        net.setInput(blob)
        out = net.forward()

    # Decode YOLOX output (1, 8400, 85)
    preds = out.copy()
    preds[..., :2] = (preds[..., :2] + grids) * strides
    preds[..., 2:4] = np.exp(preds[..., 2:4]) * strides
    preds = preds[0]

    obj_conf = preds[:, 4]
    cls_probs = preds[:, 5:]
    cls_ids = np.argmax(cls_probs, axis=1)
    cls_scores = cls_probs[np.arange(len(preds)), cls_ids]
    scores = obj_conf * cls_scores

    mask = scores >= conf_thresh
    if not np.any(mask):
        return [], []
    preds = preds[mask]
    scores = scores[mask]
    cls_ids = cls_ids[mask]

    cx, cy, bw, bh = preds[:, 0] / r, preds[:, 1] / r, preds[:, 2] / r, preds[:, 3] / r
    x0 = np.clip(cx - bw * 0.5, 0, iw)
    y0 = np.clip(cy - bh * 0.5, 0, ih)
    bw = np.clip(bw, 1, iw)
    bh = np.clip(bh, 1, ih)

    boxes_list = [[float(x0[i]), float(y0[i]), float(bw[i]), float(bh[i])] for i in range(len(scores))]
    keep = cv2.dnn.NMSBoxes(boxes_list, scores.tolist(), conf_thresh, 0.45)
    persons: List[Tuple[float, float, float, float, float]] = []
    slop: List[Tuple[int, float, float, float, float, float]] = []
    if len(keep) > 0:
        for idx in np.array(keep).reshape(-1):
            cid = int(cls_ids[idx])
            sc = float(scores[idx])
            bx, by, w_, h_ = boxes_list[idx]
            if cid == 0:
                persons.append((bx, by, w_, h_, sc))
            elif cid in SLOP_COCO_IDS:
                slop.append((cid, bx, by, w_, h_, sc))
    persons.sort(key=lambda p: p[2] * p[3] * p[4], reverse=True)
    return persons, slop


def has_screen_moire(bgr: np.ndarray, box: Tuple[float, float, float, float]) -> bool:
    """FFT check inside face box: rejects zoomed-in in-show TV pixel grids."""
    ih, iw = bgr.shape[:2]
    x, y, w, h = [int(round(v)) for v in box]
    x0, y0 = max(0, x), max(0, y)
    x1, y1 = min(iw, x + w), min(ih, y + h)
    if x1 - x0 < 36 or y1 - y0 < 36:
        return False
    roi = cv2.cvtColor(bgr[y0:y1, x0:x1], cv2.COLOR_BGR2GRAY).astype(np.float32)
    roi = cv2.resize(roi, (64, 64), interpolation=cv2.INTER_AREA)
    roi -= roi.mean()
    win = np.outer(np.hanning(64), np.hanning(64)).astype(np.float32)
    mag = np.abs(np.fft.fftshift(np.fft.fft2(roi * win)))
    cy, cx = 32, 32
    yy, xx = np.ogrid[:64, :64]
    dist = np.sqrt((yy - cy) ** 2 + (xx - cx) ** 2)
    ring = mag[(dist >= 8) & (dist <= 28)]
    if ring.size == 0:
        return False
    med = float(np.median(ring)) + 1e-6
    peak = float(np.max(ring))
    return (peak / med) > 9.0


def box_sharpness(bgr: np.ndarray, box: Tuple[float, float, float, float]) -> float:
    ih, iw = bgr.shape[:2]
    x, y, w, h = [int(round(v)) for v in box]
    x0, y0 = max(0, x), max(0, y)
    x1, y1 = min(iw, x + w), min(ih, y + h)
    if x1 - x0 < 16 or y1 - y0 < 16:
        return 0.0
    g = cv2.cvtColor(bgr[y0:y1, x0:x1], cv2.COLOR_BGR2GRAY)
    return float(cv2.Laplacian(g, cv2.CV_64F).var())


def compute_dhash64(bgr: np.ndarray) -> int:
    g = cv2.cvtColor(bgr, cv2.COLOR_BGR2GRAY)
    small = cv2.resize(g, (9, 8), interpolation=cv2.INTER_AREA)
    diff = small[:, 1:] > small[:, :-1]
    val = 0
    for bit in diff.flatten():
        val = (val << 1) | int(bit)
    return val


def hamming64(a: int, b: int) -> int:
    return (a ^ b).bit_count()


def _hsv_hist(bgr: np.ndarray) -> np.ndarray:
    hsv = cv2.cvtColor(bgr, cv2.COLOR_BGR2HSV)
    hist = cv2.calcHist([hsv], [0, 1, 2], None, [16, 4, 4], [0, 180, 0, 256, 0, 256])
    cv2.normalize(hist, hist, alpha=1.0, norm_type=cv2.NORM_L1)
    return hist.astype(np.float32)


def _detect_internal_cuts(frames: List[np.ndarray], fps: float) -> List[int]:
    """HSV Bhattacharyya + luma diff internal TV cut detector with flash guard."""
    n = len(frames)
    if n < 4:
        return [0, n]
    hists = [_hsv_hist(cv2.resize(f, (160, 90), interpolation=cv2.INTER_AREA)) for f in frames]
    lumas = [float(cv2.cvtColor(cv2.resize(f, (160, 90)), cv2.COLOR_BGR2GRAY).mean()) for f in frames]
    ds = np.zeros(n, dtype=np.float32)
    for i in range(1, n):
        bh = cv2.compareHist(hists[i - 1], hists[i], cv2.HISTCMP_BHATTACHARYYA)
        dy = abs(lumas[i] - lumas[i - 1]) / 255.0
        ds[i] = 0.65 * float(bh) + 0.35 * float(dy)
    med = float(np.median(ds[1:]))
    mad = float(np.median(np.abs(ds[1:] - med))) + 1e-4
    thr = max(0.30, med + 5.5 * mad)
    min_gap = max(2, int(round(0.35 * fps)))
    cuts = [0]
    for i in range(1, n - 1):
        if ds[i] > thr and ds[i] >= ds[i - 1] and ds[i] >= ds[i + 1]:
            if i - cuts[-1] < min_gap:
                continue
            # Flash guard: if t+2 matches t-1 closely, it's a strobe/flash, not a cut
            if i >= 1 and i + 2 < n:
                bh_flash = cv2.compareHist(hists[i - 1], hists[i + 2], cv2.HISTCMP_BHATTACHARYYA)
                if bh_flash < 0.14:
                    continue
            cuts.append(i)
    cuts.append(n)
    return cuts


def _mouth_motion_score(prev_gray: np.ndarray, cur_gray: np.ndarray, face: np.ndarray) -> float:
    ih, iw = cur_gray.shape[:2]
    fx, fy, fw, fh = face[0], face[1], face[2], face[3]
    nx, ny = face[8], face[9]
    rmx, rmy = face[10], face[11]
    lmx, lmy = face[12], face[13]
    mx0 = int(max(0, min(rmx, lmx) - 0.18 * abs(lmx - rmx) - 3))
    mx1 = int(min(iw, max(rmx, lmx) + 0.18 * abs(lmx - rmx) + 3))
    my0 = int(max(0, ny))
    my1 = int(min(ih, max(rmy, lmy) + 0.45 * max(4.0, max(rmy, lmy) - ny)))
    fx0, fy0 = int(max(0, fx)), int(max(0, fy))
    fx1, fy1 = int(min(iw, fx + fw)), int(min(ih, fy + fh))
    if mx1 <= mx0 + 2 or my1 <= my0 + 2 or fx1 <= fx0 + 4 or fy1 <= fy0 + 4:
        return 0.0
    m_diff = float(np.abs(cur_gray[my0:my1, mx0:mx1].astype(np.float32) - prev_gray[my0:my1, mx0:mx1].astype(np.float32)).mean())
    f_diff = float(np.abs(cur_gray[fy0:fy1, fx0:fx1].astype(np.float32) - prev_gray[fy0:fy1, fx0:fx1].astype(np.float32)).mean()) + 1.0
    return m_diff / f_diff


def _interp_nan(arr: np.ndarray) -> np.ndarray:
    idx = np.arange(len(arr))
    good = np.isfinite(arr)
    if not np.any(good):
        return np.full_like(arr, 0.5)
    return np.interp(idx, idx[good], arr[good])


def _smooth_camera_path(series: np.ndarray, crop_w: float, src_w: float, fps: float) -> Tuple[np.ndarray, str]:
    """Critically damped virtual camera operator (locked-off when static, smooth pan when moving)."""
    s = _interp_nan(series)
    if len(s) >= 5:
        s = median_filter(s, size=min(5, len(s) | 1))
    lo = crop_w * 0.5
    hi = max(lo, src_w - crop_w * 0.5)
    if len(s) <= 2 or float(np.ptp(s)) < 0.06 * src_w:
        med = float(np.clip(np.median(s), lo, hi))
        return np.full_like(s, med), "static"
    p = [float(s[0])]
    max_step = (0.28 * crop_w) / max(1.0, fps)
    dead = 0.035 * crop_w
    for xi in s[1:]:
        err = float(xi) - p[-1]
        if abs(err) < dead:
            err = 0.0
        p.append(p[-1] + float(np.clip(err * 0.38, -max_step, max_step)))
    path = gaussian_filter1d(np.array(p, dtype=np.float32), sigma=max(0.8, 0.35 * fps))
    return np.clip(path, lo, hi), "track"


def track_clip_window(
    path: str,
    active_rect: Tuple[int, int, int, int],
    src_lo: float,
    src_hi: float,
    canvas_ar: float,
    cache_dir: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Analyzes [src_lo..src_hi] of `path` and produces per-internal-shot camera paths in
    normalized active-area coordinates (cx in [0,1], cy in [0,1], zoom >= 1.0, mode).
    """
    ax, ay, aw, ah = active_rect
    dur = max(0.15, src_hi - src_lo)
    cache_path = None
    if cache_dir:
        os.makedirs(cache_dir, exist_ok=True)
        try:
            mtime = int(os.path.getmtime(path))
        except Exception:
            mtime = 0
        key_str = f"{os.path.abspath(path)}|{mtime}|{ax},{ay},{aw},{ah}|{src_lo:.3f}|{src_hi:.3f}|{canvas_ar:.4f}|v2"
        cache_path = os.path.join(cache_dir, hashlib.md5(key_str.encode()).hexdigest() + ".json")
        if os.path.isfile(cache_path):
            try:
                with open(cache_path, "r", encoding="utf-8") as f:
                    return json.load(f)
            except Exception:
                pass

    sample_fps = 6.0 if dur > 12.0 else 8.0
    dw = 480
    dh = max(2, int(round(dw * ah / max(1, aw))) & ~1)
    cmd = [
        "ffmpeg", "-v", "error", "-ss", f"{max(0.0, src_lo):.3f}", "-i", path,
        "-t", f"{dur:.3f}", "-an", "-sn",
        "-vf", f"crop={aw}:{ah}:{ax}:{ay},fps={sample_fps:.3f},scale={dw}:{dh}",
        "-f", "rawvideo", "-pix_fmt", "bgr24", "-",
    ]
    try:
        raw = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=45).stdout
    except Exception:
        raw = b""
    fsz = dw * dh * 3
    n = len(raw) // fsz if fsz > 0 else 0
    if n == 0:
        return {"shots": [{"t0": src_lo, "t1": src_hi, "mode": "static", "subject": "none", "path": [[src_lo, 0.5, 0.5, 1.0]], "face_h_frac": 0.0, "face_y": None}]}

    frames = [np.frombuffer(raw[i * fsz:(i + 1) * fsz], np.uint8).reshape(dh, dw, 3) for i in range(n)]
    grays = [cv2.cvtColor(f, cv2.COLOR_BGR2GRAY) for f in frames]
    cuts = _detect_internal_cuts(frames, sample_fps)

    # Legal crop width inside dw x dh at zoom=1.0
    crop_w_px = min(float(dw), float(dh) * canvas_ar)
    shots_out: List[Dict[str, Any]] = []

    for s_idx in range(len(cuts) - 1):
        i0, i1 = cuts[s_idx], cuts[s_idx + 1]
        if i1 <= i0:
            continue
        shot_n = i1 - i0
        t0 = src_lo + i0 / sample_fps
        t1 = src_lo + i1 / sample_fps

        xs = np.full(shot_n, np.nan, dtype=np.float32)
        ys = np.full(shot_n, np.nan, dtype=np.float32)
        fhs: List[float] = []
        face_ys: List[float] = []
        face_hits = 0
        person_hits = 0

        # Pass A: YuNet faces across shot
        step_f = 1 if shot_n <= 24 else 2
        for k in range(0, shot_n, step_f):
            fi = i0 + k
            faces = detect_faces(frames[fi], score_thresh=0.45)
            if len(faces) == 0:
                continue
            face_hits += 1
            areas = faces[:, 2] * faces[:, 3]
            max_a = float(areas.max())
            major = [r for r, a in zip(faces, areas) if a >= 0.25 * max_a]
            # Check if group fits comfortably in 0.85 * crop_w
            min_x = min(float(r[0]) for r in major)
            max_x = max(float(r[0] + r[2]) for r in major)
            if len(major) >= 2 and (max_x - min_x) <= 0.84 * crop_w_px:
                chosen_x = 0.5 * (min_x + max_x)
                eye_y = float(np.mean([0.5 * (r[5] + r[7]) for r in major]))
                fh_best = float(max(r[3] for r in major)) / dh
                box_best = major[0][:4]
            else:
                # Pick active speaker when multiple faces exist, else largest * confidence
                best_r = major[0]
                if len(major) >= 2 and fi > i0:
                    best_sc = -1.0
                    for r in major:
                        ms = _mouth_motion_score(grays[fi - 1], grays[fi], r)
                        sc = ms * 1.4 + (float(r[2] * r[3]) / max(1.0, max_a)) * float(r[14])
                        if sc > best_sc:
                            best_sc = sc
                            best_r = r
                else:
                    best_r = max(major, key=lambda r: float(r[2] * r[3]) * float(r[14]))
                chosen_x = float(best_r[0] + best_r[2] * 0.5)
                eye_y = float(0.5 * (best_r[5] + best_r[7]))
                fh_best = float(best_r[3]) / dh
                box_best = best_r[:4]

            xs[k] = chosen_x
            ys[k] = eye_y
            fhs.append(fh_best)
            bx0, by0 = max(0, int(box_best[0])), max(0, int(box_best[1]))
            bx1, by1 = min(dw, int(box_best[0] + box_best[2])), min(dh, int(box_best[1] + box_best[3]))
            if bx1 > bx0 + 4 and by1 > by0 + 4:
                face_ys.append(float(np.median(grays[fi][by0:by1, bx0:bx1])) / 255.0)

        subject = "none"
        if face_hits > 0:
            subject = "face"
        else:
            # Pass B: YOLOX Person detection (silhouettes, dark fights, backs of heads)
            p_step = max(1, shot_n // 6)
            for k in range(0, shot_n, p_step):
                fi = i0 + k
                persons, _ = detect_yolox(frames[fi], conf_thresh=0.35)
                if not persons:
                    continue
                person_hits += 1
                # Rank persons by upper-half focus sharpness * sqrt(area) so sharp speakers
                # beat huge out-of-focus foreground over-the-shoulder backs-of-heads.
                def _person_focus_score(p):
                    px, py, pw, ph, psc = p
                    sh = box_sharpness(frames[fi], (px, py, pw, max(16.0, ph * 0.55)))
                    return (sh + 12.0) * math.sqrt(max(1.0, pw * ph)) * psc
                persons.sort(key=_person_focus_score, reverse=True)
                # If two fighters/speakers fit inside 0.88 * crop_w, frame the pair centroid
                if len(persons) >= 2:
                    p0, p1 = persons[0], persons[1]
                    mnx = min(p0[0], p1[0])
                    mxx = max(p0[0] + p0[2], p1[0] + p1[2])
                    if (mxx - mnx) <= 0.88 * crop_w_px:
                        xs[k] = 0.5 * (mnx + mxx)
                        ys[k] = 0.5 * ((p0[1] + 0.22 * p0[3]) + (p1[1] + 0.22 * p1[3]))
                        continue
                p0 = persons[0]
                xs[k] = p0[0] + p0[2] * 0.5
                ys[k] = p0[1] + 0.20 * p0[3]
                bx0, by0 = max(0, int(p0[0])), max(0, int(p0[1]))
                bx1, by1 = min(dw, int(p0[0] + p0[2])), min(dh, int(p0[1] + p0[3]))
                if bx1 > bx0 + 4 and by1 > by0 + 4:
                    face_ys.append(float(np.median(grays[fi][by0:by1, bx0:bx1])) / 255.0)
            if person_hits > 0:
                subject = "person"
            elif shot_n >= 3:
                # Pass C: Compensated optical flow moving-mass centroid (NEVER Sobel on static walls/windows!)
                flow_xs = []
                for k in range(1, shot_n, max(1, shot_n // 5)):
                    g0 = cv2.resize(grays[i0 + k - 1], (160, 90))
                    g1 = cv2.resize(grays[i0 + k], (160, 90))
                    fl = cv2.calcOpticalFlowFarneback(g0, g1, None, 0.5, 2, 11, 2, 5, 1.1, 0)
                    fl[..., 0] -= np.median(fl[..., 0])
                    fl[..., 1] -= np.median(fl[..., 1])
                    mag = np.sqrt(fl[..., 0] ** 2 + fl[..., 1] ** 2)
                    p90 = float(np.percentile(mag, 90))
                    if p90 > 1.2:
                        mask = mag >= max(1.2, p90)
                        if mask.mean() > 0.02:
                            cols = np.where(mask)[1]
                            flow_xs.append(float(np.median(cols)) / 160.0 * dw)
                            xs[k] = flow_xs[-1]
                if flow_xs:
                    subject = "motion"

        if subject == "none":
            # Establishing shot / empty room: show full active width cleanly instead of cropping a wall!
            shots_out.append({
                "t0": round(t0, 4),
                "t1": round(t1, 4),
                "mode": "fit",
                "subject": "none",
                "path": [[round(t0, 4), 0.5, 0.5, 1.0]],
                "face_h_frac": 0.0,
                "face_y": None,
            })
            continue

        med_fh = float(np.median(fhs)) if fhs else 0.0
        # Subtle close-up punch only if face is small and resolution allows (<= 1.22x)
        zoom = 1.16 if (subject == "face" and 0.05 < med_fh < 0.13) else 1.0
        eff_crop_w = crop_w_px / zoom
        path_x, mode = _smooth_camera_path(xs, eff_crop_w, float(dw), sample_fps)
        # Vertical anchor: eye line near 0.38 * H when zoomed > 1.0, else centered 0.5
        if zoom > 1.01 and np.any(np.isfinite(ys)):
            y_med = float(np.median(_interp_nan(ys)))
            eff_crop_h = float(dh) / zoom
            # Shift cy so eye_y lands near 0.38 of crop height
            target_cy = y_med + (0.50 - 0.38) * eff_crop_h
            cy_norm = float(np.clip(target_cy, eff_crop_h * 0.5, dh - eff_crop_h * 0.5)) / float(dh)
        else:
            cy_norm = 0.5

        path_pts = []
        for k in range(shot_n):
            tk = src_lo + (i0 + k) / sample_fps
            path_pts.append([round(tk, 4), round(float(path_x[k]) / dw, 4), round(cy_norm, 4), round(zoom, 3)])

        shots_out.append({
            "t0": round(t0, 4),
            "t1": round(t1, 4),
            "mode": mode,
            "subject": subject,
            "path": path_pts,
            "face_h_frac": round(med_fh, 4),
            "face_y": round(float(np.median(face_ys)), 4) if face_ys else None,
        })

    result = {"shots": shots_out, "src_lo": round(src_lo, 4), "src_hi": round(src_hi, 4)}
    if cache_path:
        try:
            with open(cache_path, "w", encoding="utf-8") as f:
                json.dump(result, f)
        except Exception:
            pass
    return result


def sample_reframe(track_data: Dict[str, Any], src_t: float) -> Tuple[float, float, float, str, Optional[float]]:
    """Returns (cx_norm, cy_norm, zoom, mode, face_y) for source timestamp `src_t`."""
    shots = track_data.get("shots") or []
    if not shots:
        return 0.5, 0.5, 1.0, "static", None
    chosen = shots[-1]
    for sh in shots:
        if src_t <= sh["t1"] + 1e-4:
            chosen = sh
            break
    mode = str(chosen.get("mode") or "static")
    face_y = chosen.get("face_y")
    pts = chosen.get("path") or []
    if not pts:
        return 0.5, 0.5, 1.0, mode, face_y
    if len(pts) == 1 or mode in ("static", "fit"):
        p0 = pts[0]
        return float(p0[1]), float(p0[2]), float(p0[3]), mode, face_y
    if src_t <= pts[0][0]:
        return float(pts[0][1]), float(pts[0][2]), float(pts[0][3]), mode, face_y
    if src_t >= pts[-1][0]:
        return float(pts[-1][1]), float(pts[-1][2]), float(pts[-1][3]), mode, face_y
    for i in range(len(pts) - 1):
        a, b = pts[i], pts[i + 1]
        if a[0] <= src_t <= b[0]:
            span = max(1e-5, b[0] - a[0])
            u = (src_t - a[0]) / span
            return (
                float(a[1] + (b[1] - a[1]) * u),
                float(a[2] + (b[2] - a[2]) * u),
                float(a[3] + (b[3] - a[3]) * u),
                mode,
                face_y,
            )
    p = pts[-1]
    return float(p[1]), float(p[2]), float(p[3]), mode, face_y
