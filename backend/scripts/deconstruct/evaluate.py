"""
evaluate.py: scores a measured Edit DNA against the slate's ground truth.

Matching: an effect is a hit when the type is the same and its first affected frame is within `tol_frames`
of the true one. Precision, recall and F1 count unmatched detections as false positives. Parameter error
is measured on hits only.
"""
from __future__ import annotations

import math
from typing import Any, Dict, List, Tuple

TYPES = ("zoom_punch", "shake", "flash", "rgb_split", "impact_frame", "flicker", "letterbox", "blur_in")
PARAM_TOL = {
    # (key, kind, tolerance): kind rel is a relative error, abs is an absolute error
    "shake": [("amp", "rel"), ("hz", "rel"), ("decay", "rel"), ("rot_deg", "rel")],
    "zoom_punch": [("scale", "scale"), ("decay", "rel")],
    "rgb_split": [("frac", "rel"), ("decay", "rel")],
    "flash": [("alpha", "rel"), ("dur", "rel")],
    "letterbox": [("frac", "rel"), ("in", "rel")],
    "flicker": [("hz", "rel"), ("alpha", "rel")],
    "impact_frame": [("frames", "rel")],
}


def _match(truth: List[Dict[str, Any]], found: List[Dict[str, Any]], tol: int) -> Tuple[List[Tuple[Dict, Dict]], List[Dict], List[Dict]]:
    pairs: List[Tuple[Dict, Dict]] = []
    used = set()
    for t in sorted(truth, key=lambda e: e["frame"]):
        best, bd = None, None
        for j, d in enumerate(found):
            if j in used:
                continue
            gap = abs(d["frame"] - t["frame"])
            if gap <= tol and (bd is None or gap < bd):
                best, bd = j, gap
        if best is not None:
            used.add(best)
            pairs.append((t, found[best]))
    hit_t = {id(p[0]) for p in pairs}
    missed = [t for t in truth if id(t) not in hit_t]
    extra = [d for j, d in enumerate(found) if j not in used]
    return pairs, missed, extra


def _rel(a: float, b: float) -> float:
    return abs(a - b) / max(abs(b), 1e-9)


def score(doc: Dict[str, Any], truth: Dict[str, Any], tol_frames: int = 2) -> Dict[str, Any]:
    fps = truth["fps"]
    res: Dict[str, Any] = {"fps": fps}

    # ---- cuts
    det_cuts = sorted(s["start_frame"] for s in doc["shots"] if s["start_frame"] > 0)
    true_cuts = [c for c in truth["cut_frames"] if c > 0]
    errs = []
    for c in true_cuts:
        near = min(det_cuts, key=lambda d: abs(d - c)) if det_cuts else None
        errs.append(abs(near - c) if near is not None else 999)
    res["cut"] = {
        "truth": len(true_cuts), "found": len(det_cuts), "max_err_frames": max(errs) if errs else 0,
        "extra": len([d for d in det_cuts if not any(abs(d - c) <= 1 for c in true_cuts)]),
        "missed": len([e for e in errs if e > 1]),
    }

    # ---- effects
    found_by: Dict[str, List[Dict[str, Any]]] = {k: [] for k in TYPES}
    for e in doc["events"]:
        found_by.setdefault(e["type"], []).append(e)
    true_by: Dict[str, List[Dict[str, Any]]] = {k: [] for k in TYPES}
    for e in truth["events"]:
        true_by.setdefault(e["type"], []).append(e)
    per: Dict[str, Any] = {}
    tp_all = fp_all = fn_all = 0
    for k in TYPES:
        t, d = true_by.get(k, []), found_by.get(k, [])
        if not t and not d:
            continue
        pairs, missed, extra = _match(t, d, tol_frames)
        tp, fp, fn = len(pairs), len(extra), len(missed)
        prec = tp / (tp + fp) if tp + fp else 1.0
        rec = tp / (tp + fn) if tp + fn else 1.0
        f1 = 2 * prec * rec / (prec + rec) if prec + rec else 0.0
        perr: Dict[str, List[float]] = {}
        for tt, dd in pairs:
            for key, kind in PARAM_TOL.get(k, []):
                if key not in tt["params"] or key not in dd["params"]:
                    continue
                tv, dv = float(tt["params"][key]), float(dd["params"][key])
                if kind == "scale":
                    perr.setdefault(key, []).append(_rel(dv - 1.0, tv - 1.0))
                else:
                    perr.setdefault(key, []).append(_rel(dv, tv))
        per[k] = {
            "tp": tp, "fp": fp, "fn": fn, "precision": round(prec, 3), "recall": round(rec, 3), "f1": round(f1, 3),
            "param_rel_err_mean": {kk: round(sum(v) / len(v), 3) for kk, v in perr.items()},
            "param_rel_err_max": {kk: round(max(v), 3) for kk, v in perr.items()},
            "missed": [{"frame": m["frame"], "params": m["params"]} for m in missed],
            "extra": [{"frame": x["frame"], "params": x["params"]} for x in extra],
        }
        tp_all += tp
        fp_all += fp
        fn_all += fn
    res["effects"] = per
    p = tp_all / (tp_all + fp_all) if tp_all + fp_all else 1.0
    r = tp_all / (tp_all + fn_all) if tp_all + fn_all else 1.0
    res["effects_overall_f1"] = round(2 * p * r / (p + r), 3) if p + r else 0.0
    key_types = ("flash", "zoom_punch", "rgb_split")
    tp = sum(per[k]["tp"] for k in key_types if k in per)
    fp = sum(per[k]["fp"] for k in key_types if k in per)
    fn = sum(per[k]["fn"] for k in key_types if k in per)
    pk = tp / (tp + fp) if tp + fp else 1.0
    rk = tp / (tp + fn) if tp + fn else 1.0
    res["flash_zoom_rgb_f1"] = round(2 * pk * rk / (pk + rk), 3) if pk + rk else 0.0

    # ---- shake amplitude
    sh = per.get("shake")
    res["shake_amp_rel_err_max"] = sh["param_rel_err_max"].get("amp") if sh else None

    # ---- text and branding
    want = [c["text"].lower() for c in truth.get("captions") or []]
    got = [str(l.get("text", "")).lower().replace(" ", "") for l in doc.get("text_layers", [])]
    res["captions"] = {"truth": len(want), "found_texts": [l.get("text") for l in doc.get("text_layers", [])],
                       "matched": sum(1 for w in want if any(w.replace(" ", "") == g for g in got))}
    wm = (truth.get("watermark") or {}).get("text", "").lstrip("@").lower()
    handles = [h for b in doc.get("branding", []) for h in b.get("handles", [])]
    res["watermark"] = {"truth": wm, "handles": sorted(set(handles)), "found": bool(wm) and wm in handles,
                        "overlays": len(doc.get("overlays", []))}
    return res


def passes(res: Dict[str, Any]) -> List[str]:
    """Failed acceptance criteria as readable strings. Empty when the slate test passes."""
    bad: List[str] = []
    c = res["cut"]
    if c["max_err_frames"] > 1 or c["extra"] or c["missed"]:
        bad.append(f"cut timing: {c}")
    if res["flash_zoom_rgb_f1"] < 0.90:
        bad.append(f"flash/zoom/rgb_split F1 {res['flash_zoom_rgb_f1']} < 0.90")
    a = res["shake_amp_rel_err_max"]
    if a is None or a > 0.20:
        bad.append(f"shake amplitude error {a} > 0.20")
    return bad
