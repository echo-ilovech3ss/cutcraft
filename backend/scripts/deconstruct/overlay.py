"""
overlay.py: persistent overlays (watermarks, handles, logos) and timed text layers.

Persistent overlays are found from pixels, not from words. A region that stays the same across frames of
many different shots is an overlay, whatever it says. OCR, when it is installed, then reads it so the
handle can be matched against the originality guard. Text layers are the words that appear and disappear
with the edit: OCR on frames sampled a few times per second, merged into layers with a start and an end.

Nothing here copies any words into the new edit. Layers carry the style (position, size, timing). The words
are kept only so the compiler can tell branding from content and so a user who supplied the same words can
confirm them.
"""
from __future__ import annotations

import re
from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional, Sequence, Tuple

import cv2
import numpy as np

_HANDLE_RE = re.compile(r"^[@＠O0o]?[A-Za-z0-9_.]{3,24}$")
_BRAND_WORDS = ("follow", "subscribe", "credit", "tiktok", "instagram", "youtube", "insta", ".com", ".tv", "ig:", "yt:", "@")


# ----------------------------------------------------------------------------------- OCR
class Ocr:
    """Thin wrapper over RapidOCR. `Ocr.available()` is False when the package is missing; callers skip OCR then."""

    _engine = None

    @classmethod
    def available(cls) -> bool:
        try:
            import rapidocr_onnxruntime  # noqa: F401

            return True
        except Exception:
            return False

    def __init__(self) -> None:
        from rapidocr_onnxruntime import RapidOCR

        if Ocr._engine is None:
            Ocr._engine = RapidOCR()
        self.engine = Ocr._engine

    def read(self, frame_bgr: np.ndarray) -> List[Dict[str, Any]]:
        res, _ = self.engine(frame_bgr)
        out: List[Dict[str, Any]] = []
        h, w = frame_bgr.shape[:2]
        for box, text, score in res or []:
            pts = np.asarray(box, np.float32)
            x0, y0 = pts[:, 0].min(), pts[:, 1].min()
            x1, y1 = pts[:, 0].max(), pts[:, 1].max()
            out.append({"text": str(text), "conf": float(score), "box": [x0 / w, y0 / h, (x1 - x0) / w, (y1 - y0) / h]})
        return merge_lines(out)


def merge_lines(words: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    """Joins words that sit on one line with a small gap into a single line box."""
    words = sorted(words, key=lambda d: (round(d["box"][1] + d["box"][3] / 2, 2), d["box"][0]))
    lines: List[Dict[str, Any]] = []
    for wd in words:
        x, y, w, h = wd["box"]
        placed = False
        for ln in lines:
            lx, ly, lw, lh = ln["box"]
            same_row = abs((y + h / 2) - (ly + lh / 2)) < 0.6 * max(h, lh)
            gap = x - (lx + lw)
            if same_row and -0.02 <= gap <= 1.6 * max(h, lh):
                nx0, ny0 = min(lx, x), min(ly, y)
                nx1, ny1 = max(lx + lw, x + w), max(ly + lh, y + h)
                ln["box"] = [nx0, ny0, nx1 - nx0, ny1 - ny0]
                ln["text"] = ln["text"] + " " + wd["text"]
                ln["conf"] = min(ln["conf"], wd["conf"])
                placed = True
                break
        if not placed:
            lines.append(dict(wd))
    return lines


def _norm(t: str) -> str:
    return re.sub(r"[^a-z0-9]", "", t.lower())


_AT_LOOKALIKES = "@＠OQ0Oo©®a"


def handle_candidates(text: str) -> List[str]:
    """Normalised handle spellings for the originality guard. OCR often reads the leading '@' as O, Q, 0 or a,
    so both the text as read and the text without that first character are returned (lower case, no spaces)."""
    t = re.sub(r"\s+", "", text.strip())
    if not t:
        return []
    base = t.lstrip("@＠").lower()
    out = [base]
    if t[0] in _AT_LOOKALIKES and len(base) > 3:
        out.append(base[1:])
    out = [re.sub(r"[^a-z0-9_.]", "", x) for x in out]
    seen: List[str] = []
    for x in out:
        if len(x) >= 3 and x not in seen:
            seen.append(x)
    return seen


def anchor_of(cx: float, cy: float) -> str:
    v = "top" if cy < 0.33 else "bottom" if cy > 0.67 else "middle"
    h = "left" if cx < 0.33 else "right" if cx > 0.67 else "center"
    return f"{v}_{h}" if (v, h) != ("middle", "center") else "center"


def looks_like_branding(text: str, cx: float, cy: float, persistent: bool) -> bool:
    t = text.strip()
    low = t.lower()
    if any(k in low for k in _BRAND_WORDS):
        return True
    edge = cy > 0.82 or cy < 0.10 or cx < 0.12 or cx > 0.88
    if _HANDLE_RE.match(t.replace(" ", "")) and (persistent or edge) and " " not in t.strip():
        return True
    return False


def text_layers(ocr_samples: Sequence[Dict[str, Any]], fps: float, shot_of: Optional[np.ndarray], n_frames: int, step_frames: int) -> List[Dict[str, Any]]:
    """Merges per-sample OCR lines into layers. Each sample is {"frame": int, "lines": [...]}"""
    layers: List[Dict[str, Any]] = []
    half = step_frames / 2.0
    for smp in ocr_samples:
        fr = int(smp["frame"])
        for ln in smp["lines"]:
            if ln["conf"] < 0.55 or len(_norm(ln["text"])) < 2:
                continue
            key = _norm(ln["text"])
            x, y, w, h = ln["box"]
            best = None
            for L in layers:
                if L["key"] == key or (len(key) >= 4 and (key in L["key"] or L["key"] in key)):
                    lx, ly, lw, lh = L["box"]
                    ix = max(0.0, min(x + w, lx + lw) - max(x, lx))
                    iy = max(0.0, min(y + h, ly + lh) - max(y, ly))
                    inter = ix * iy
                    union = w * h + lw * lh - inter
                    if union > 0 and inter / union > 0.2 and fr - L["last"] <= step_frames * 3:
                        best = L
                        break
            if best is None:
                layers.append({"key": key, "text": ln["text"], "box": [x, y, w, h], "first": fr, "last": fr, "count": 1, "conf": ln["conf"], "shots": set()})
                best = layers[-1]
            else:
                best["last"] = fr
                best["count"] += 1
                best["conf"] = max(best["conf"], ln["conf"])
                if len(ln["text"]) >= len(best["text"]):
                    best["text"] = ln["text"]
            if shot_of is not None and 0 <= fr < len(shot_of):
                best["shots"].add(int(shot_of[fr]))
    out: List[Dict[str, Any]] = []
    total_samples = max(1, len(ocr_samples))
    for L in layers:
        if L["count"] < 2 and (L["last"] - L["first"]) == 0:
            # one sample only: keep it only when it is confident, long words
            if L["conf"] < 0.9 or len(L["key"]) < 4:
                continue
        x, y, w, h = L["box"]
        cx, cy = x + w / 2, y + h / 2
        persistent = L["count"] >= 0.6 * total_samples or len(L["shots"]) >= 3
        start = max(0.0, (L["first"] - half) / fps)
        end = min(n_frames / fps, (L["last"] + half) / fps)
        out.append({
            "text": L["text"],
            "start_sec": round(start, 3),
            "end_sec": round(end, 3),
            "box": [round(v, 4) for v in L["box"]],
            "anchor": anchor_of(cx, cy),
            "size_frac": round(h, 4),
            "font_class": "unknown",
            "animation": "unknown",
            "persistent": bool(persistent),
            "branding": bool(looks_like_branding(L["text"], cx, cy, persistent)),
            "confidence": round(L["conf"], 3),
        })
    out.sort(key=lambda d: d["start_sec"])
    return out


# ----------------------------------------------------------------------------------- pixel overlays
@dataclass
class Overlay:
    box: List[float]
    area_frac: float
    persistence: float
    shots_covered: int
    anchor: str
    kind: str
    text: Optional[str] = None
    ocr_conf: Optional[float] = None

    def to_json(self) -> Dict[str, Any]:
        return {
            "box": [round(v, 4) for v in self.box], "area_frac": round(self.area_frac, 5), "persistence": round(self.persistence, 3),
            "shots_covered": self.shots_covered, "anchor": self.anchor, "kind": self.kind,
            "text": self.text, "ocr_conf": None if self.ocr_conf is None else round(self.ocr_conf, 3),
        }


def find_overlays(samples: np.ndarray, sample_index: np.ndarray, shot_of: np.ndarray, usable: Optional[np.ndarray] = None, ocr: Optional[Ocr] = None) -> List[Overlay]:
    """Regions that stay pixel-identical across frames of at least three different shots."""
    m, H, W, _ = samples.shape
    keep = np.ones(m, bool) if usable is None else usable[np.clip(sample_index, 0, len(usable) - 1)]
    idx = np.flatnonzero(keep)
    if idx.size < 8:
        return []
    shots = shot_of[np.clip(sample_index[idx], 0, len(shot_of) - 1)]
    if len(set(int(s) for s in shots)) < 3:
        return []
    gray = np.stack([cv2.cvtColor(samples[i], cv2.COLOR_BGR2GRAY) for i in idx]).astype(np.float32)
    med = np.median(gray, axis=0)
    mad = np.median(np.abs(gray - med), axis=0)
    gx = cv2.Sobel(med, cv2.CV_32F, 1, 0, ksize=3)
    gy = cv2.Sobel(med, cv2.CV_32F, 0, 1, ksize=3)
    edge = np.hypot(gx, gy)
    static = (mad < 6.0) & (edge > 40.0)
    static[: 2, :] = False
    static[-2:, :] = False
    mask = cv2.morphologyEx(static.astype(np.uint8) * 255, cv2.MORPH_CLOSE, cv2.getStructuringElement(cv2.MORPH_RECT, (max(5, W // 30), max(3, H // 90))))
    n, lab, stats, _ = cv2.connectedComponentsWithStats(mask, connectivity=8)
    out: List[Overlay] = []
    for k in range(1, n):
        x, y, w, h, area = (int(v) for v in stats[k])
        if w < 8 or h < 6:
            continue
        frac = (w * h) / float(W * H)
        if frac < 0.0006 or frac > 0.30:
            continue
        if w > 0.95 * W and h < 0.1 * H:        # the edge line of a letterbox bar
            continue
        region = (lab[y: y + h, x: x + w] == k) & static[y: y + h, x: x + w]
        if region.sum() < 25:
            continue
        # how often the region matches its median across the usable samples, and in how many distinct shots
        match = []
        for gi in range(gray.shape[0]):
            d = np.abs(gray[gi, y: y + h, x: x + w] - med[y: y + h, x: x + w])[region]
            match.append(float(np.mean(d < 14.0)) > 0.85)
        match = np.asarray(match)
        persistence = float(match.mean())
        covered = len(set(int(s) for s in shots[match]))
        if persistence < 0.7 or covered < 3:
            continue
        cx, cy = (x + w / 2) / W, (y + h / 2) / H
        anchor = anchor_of(cx, cy)
        small_edge = frac < 0.08 and (cy > 0.75 or cy < 0.18 or cx < 0.15 or cx > 0.85)
        kind = "watermark" if small_edge else "static_overlay"
        ov = Overlay([x / W, y / H, w / W, h / H], frac, persistence, covered, anchor, kind)
        if ocr is not None:
            ref = samples[idx[int(np.argmax(match))]]
            pad = max(4, int(0.25 * h))
            crop = ref[max(0, y - pad): y + h + pad, max(0, x - pad): x + w + pad]
            crop = cv2.resize(crop, None, fx=3.0, fy=3.0, interpolation=cv2.INTER_CUBIC)
            try:
                lines = ocr.read(crop)
            except Exception:
                lines = []
            if lines:
                best = max(lines, key=lambda d: d["conf"])
                ov.text, ov.ocr_conf = best["text"], best["conf"]
        out.append(ov)
    out.sort(key=lambda o: -o.area_frac)
    return out[:8]
