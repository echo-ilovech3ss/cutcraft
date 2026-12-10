"""
dna.py: assembles Edit DNA v1 (docs/edit-dna.schema.json) from a reference reel.

The numbers come from the measurement modules in this package. Nothing in the document is read off a
frame by a language model: shot labels stay "unknown" until the Director fills them from the keyframes,
and the compiler treats unknown as "no preference".
"""
from __future__ import annotations

import json
import math
import os
import subprocess
import time
from typing import Any, Callable, Dict, List, Optional, Tuple

import cv2
import numpy as np

from . import breakdown, camera, cuts, effects, features, grade, overlay, video_io

DNA_VERSION = "1"
GENERATOR = {"name": "cutcraft-deconstruct", "version": "1.0.0"}


def _r(v: float, n: int = 4) -> float:
    return float(round(float(v), n))


def plain(o: Any) -> Any:
    """Recursively converts numpy scalars and arrays to plain Python values so the document is JSON safe."""
    if isinstance(o, dict):
        return {str(k): plain(v) for k, v in o.items()}
    if isinstance(o, (list, tuple)):
        return [plain(v) for v in o]
    if isinstance(o, np.ndarray):
        return plain(o.tolist())
    if isinstance(o, np.bool_):
        return bool(o)
    if isinstance(o, np.integer):
        return int(o)
    if isinstance(o, np.floating):
        return float(o)
    return o


def _frame_reader(path: str, size: Tuple[int, int], fps: float) -> Callable[[int], np.ndarray]:
    w, h = size

    def read(k: int) -> np.ndarray:
        cmd = ["ffmpeg", "-v", "error", "-nostdin", "-ss", f"{max(0.0, k / fps):.4f}", "-i", path, "-frames:v", "1",
               "-vf", f"scale={w}:{h}:flags=area", "-pix_fmt", "bgr24", "-f", "rawvideo", "-"]
        buf = subprocess.run(cmd, check=True, capture_output=True, timeout=60).stdout
        if len(buf) < w * h * 3:
            raise RuntimeError("frame not available")
        return np.frombuffer(buf, np.uint8)[: w * h * 3].reshape(h, w, 3).copy()

    return read


def _shot_index(shots: List[Tuple[int, int]], n: int) -> np.ndarray:
    out = np.zeros(n, np.int32)
    for i, (s, e) in enumerate(shots):
        out[s:e] = i
    return out


# Parameter ranges of docs/edit-dna.schema.json. A fit outside them is a measurement on footage the effect
# models do not explain (a clip with its own camera motion, say). The value is clamped and listed in
# analysis.clamped, so one wild number does not make the whole document invalid.
_RANGES: Dict[str, Dict[str, Tuple[float, float]]] = {
    "zoom_punch": {"scale": (1.0, 2.0), "decay": (0.03, 2.0)},
    "shake": {"amp": (0.002, 0.12), "hz": (1.0, 40.0), "decay": (0.03, 2.0), "rot_deg": (0.0, 8.0)},
    "flash": {"dur": (0.01, 1.0), "alpha": (0.03, 1.0)},
    "rgb_split": {"frac": (0.002, 0.08), "decay": (0.02, 1.5)},
    "impact_frame": {"frames": (1.0, 6.0)},
    "flicker": {"hz": (2.0, 60.0), "alpha": (0.05, 0.95), "dur": (0.1, 5.0)},
    "letterbox": {"frac": (0.01, 0.45), "in": (0.02, 1.0), "until": (0.0, 1.0e6)},
    "blur_in": {"dur": (0.05, 1.0), "radius": (0.002, 0.1)},
    "glow": {"amount": (0.05, 1.5), "decay": (0.05, 2.0)},
    "film_burn": {"dur": (0.1, 3.0), "alpha": (0.05, 1.0)},
}


def clamp_params(kind: str, params: Dict[str, Any]) -> Tuple[Dict[str, Any], List[Dict[str, Any]]]:
    """Params limited to the schema ranges, and a record of each value that had to move."""
    rng = _RANGES.get(kind, {})
    out: Dict[str, Any] = {}
    moved: List[Dict[str, Any]] = []
    for k, v in params.items():
        if k in rng and not isinstance(v, str):
            lo, hi = rng[k]
            c = min(hi, max(lo, float(v)))
            if c != float(v):
                moved.append({"param": k, "measured": float(v), "used": c})
            out[k] = c
        else:
            out[k] = v
    return out, moved


def _confidence(residual: float) -> str:
    return "high" if residual < 1.0 else "medium" if residual < 2.0 else "low"


def build(
    path: str,
    out_dir: Optional[str] = None,
    use_ocr: bool = True,
    width: int = 360,
    progress: Optional[Callable[[str], None]] = None,
    feats: Optional[features.Features] = None,
    probe: Optional[video_io.Probe] = None,
) -> Dict[str, Any]:
    t_start = time.time()
    say = progress or (lambda m: None)
    ocr = overlay.Ocr() if (use_ocr and overlay.Ocr.available()) else None
    if feats is None or probe is None:
        say("features")
        feats, probe = features.extract(path, width=width, ocr=ocr, pose=False)
        two_phase = True
    else:
        two_phase = False
    f = feats
    fps, n = f.fps, f.n

    say("cuts")
    S = cuts.Similarity(f)
    boundaries = cuts.detect(f, S)
    shots = cuts.shots_from(boundaries, n)
    shot_of = _shot_index(shots, n)
    dissolve_frames = np.zeros(n, bool)
    for b in boundaries:
        if b.kind == "dissolve" and b.end_frame is not None:
            dissolve_frames[max(0, b.frame - 1): min(n, b.end_frame + 2)] = True

    hid = effects.hidden_frames(f)
    flicker_events, flicker_frames = effects.detect_flicker(f, shots)
    # overlays first: their regions are masked out of the camera tracker
    say("overlays")
    usable = ~(hid | dissolve_frames | flicker_frames)
    overlays = overlay.find_overlays(f.extra["sample_frames"], f.extra["sample_index"], shot_of, usable, ocr)
    layers = overlay.text_layers(f.ocr_samples, fps, shot_of, n, f.ocr_step) if f.ocr_samples else []
    boxes = [o.box for o in overlays] + [L["box"] for L in layers if L["persistent"] or L["branding"]]
    if two_phase:
        say("camera")
        features.pose_pass(f, probe, features.overlay_mask((f.height, f.width), boxes))
    else:
        say("camera")
    unmatched: List[Dict[str, Any]] = []
    cam_events = camera.detect(f, shots, unmatched)

    say("effects")
    flash_skip = flicker_frames | dissolve_frames
    flash_events = effects.detect_flash(f, shots, flash_skip)
    under_flash = effects.flash_cover(f, flash_events)
    fx_events = (
        effects.detect_impact(f)
        + flicker_events
        + flash_events
        + effects.detect_rgb_split(f, shots, under_flash | hid)
    )
    lb_events, static_lb = effects.detect_letterbox(f)
    fx_events += lb_events
    reader = _frame_reader(path, (f.width, f.height), fps)
    # frames whose sharpness another effect lowers: an RGB split or a flash blurs the opening of a shot as well
    img_skip = np.zeros(n, bool)
    for ev in fx_events:
        if ev.type == "rgb_split":
            img_skip[ev.frame: min(n, ev.frame + int(math.ceil(3.0 * ev.params["decay"] * fps)) + 3)] = True
        elif ev.type == "flash":
            img_skip[ev.frame: min(n, ev.frame + int(math.ceil(3.0 * ev.params["dur"] * fps)) + 3)] = True
        elif ev.type == "impact_frame":
            img_skip[ev.frame: min(n, ev.frame + 6)] = True
    fx_events += effects.detect_blur_in(f, shots, reader, img_skip)

    events: List[Dict[str, Any]] = []
    cut_frames = {b.frame for b in boundaries}
    for e in cam_events:
        events.append({"type": e.type, "frame": int(e.frame), "params": e.params, "fit": {"r2": e.r2, "onset_inferred": e.onset_inferred}})
    for e in fx_events:
        tau = float(e.meta.get("tau", 0.0))
        events.append({"type": e.type, "frame": int(e.frame), "params": e.params, "fit": {"r2": e.r2, "onset_inferred": e.onset_inferred},
                       **({"tau": _r(tau, 5)} if tau else {})})
    events.sort(key=lambda d: (d["frame"], d["type"]))
    out_events: List[Dict[str, Any]] = []
    clamped: List[Dict[str, Any]] = []
    for i, e in enumerate(events):
        fr = e["frame"]
        t = fr / fps - float(e.pop("tau", 0.0))
        params = {k: (v if isinstance(v, str) else _r(v, 5)) for k, v in e["params"].items()}
        params, moved = clamp_params(e["type"], params)
        clamped += [{"event": f"e{i}", "type": e["type"], "frame": fr, **m} for m in moved]
        out_events.append({
            "id": f"e{i}", "type": e["type"], "frame": fr, "t": _r(max(0.0, t), 5), "shot": int(shot_of[min(fr, n - 1)]),
            "on_cut": bool(any(abs(fr - c) <= 1 for c in cut_frames)), "params": params,
            "fit": {"r2": _r(e["fit"]["r2"], 3), "onset_inferred": bool(e["fit"]["onset_inferred"])},
        })

    # ------------------------------------------------------------------ shots
    step = f.step
    shot_rows: List[Dict[str, Any]] = []
    starts = {b.frame: b for b in boundaries}
    energies = []
    for i, (s, e) in enumerate(shots):
        seg = step[s + 1: e]
        ok = np.all(np.isfinite(seg), axis=1) if len(seg) else np.zeros(0, bool)
        if ok.sum() >= 3:
            drift_x = float(np.median(seg[ok, 2])) / f.width * fps
            drift_y = float(np.median(seg[ok, 3])) / f.width * fps
            zoom = float(np.median(seg[ok, 0])) * fps
            energy = float(np.mean(np.hypot(seg[ok, 2], seg[ok, 3])) / f.width)
        else:
            drift_x = drift_y = zoom = energy = 0.0
        energies.append(energy)
        b = starts.get(s)
        shot_rows.append({
            "index": i, "start_frame": int(s), "end_frame": int(e), "start_sec": _r(s / fps), "end_sec": _r(e / fps),
            "duration_sec": _r((e - s) / fps),
            "transition_in": "start" if i == 0 else (b.kind if b else "cut"),
            "dissolve_frames": int(b.end_frame - b.frame) if (b and b.kind == "dissolve" and b.end_frame) else None,
            "motion": {"drift_x_per_sec": _r(drift_x), "drift_y_per_sec": _r(drift_y), "zoom_per_sec": _r(zoom), "energy": 0.0},
            "speed": {"mean": 1.0},
            "labels": {"size": "unknown", "subject": "unknown", "action": "unknown", "emotion": "unknown"},
            "reject": False,
        })
    mx = max(energies) if energies and max(energies) > 0 else 1.0
    for row, en in zip(shot_rows, energies):
        row["motion"]["energy"] = _r(en / mx, 3)
    lens = np.array([(e - s) / fps for s, e in shots])
    cut_stats = {
        "shot_count": len(shots),
        "cuts_per_sec": _r((len(shots) - 1) / max(1e-6, n / fps), 3),
        "mean_shot_sec": _r(lens.mean(), 3), "median_shot_sec": _r(float(np.median(lens)), 3),
        "shortest_shot_sec": _r(lens.min(), 3), "longest_shot_sec": _r(lens.max(), 3),
    }

    branding: List[Dict[str, Any]] = []
    seen_brand: Dict[Tuple[str, str], Dict[str, Any]] = {}

    def add_brand(source: str, box: List[float], anchor: str, text: Optional[str], persistence: float) -> None:
        handles = overlay.handle_candidates(text) if text else []
        key = (anchor, handles[-1] if handles else f"{source}:{round(box[0], 2)}:{round(box[1], 2)}")
        if key in seen_brand:
            seen_brand[key]["persistence"] = max(seen_brand[key]["persistence"], _r(persistence, 3))
            if source == "overlay":
                seen_brand[key]["source"] = "overlay"
            return
        item = {"source": source, "box": [_r(v) for v in box], "anchor": anchor, "text": text, "handles": handles, "persistence": _r(persistence, 3)}
        seen_brand[key] = item
        branding.append(item)

    for o in overlays:
        add_brand("overlay", o.box, o.anchor, o.text, o.persistence)
    content_layers: List[Dict[str, Any]] = []
    for L in layers:
        if L["branding"] or L["persistent"]:
            add_brand("text", L["box"], L["anchor"], L["text"], 1.0 if L["persistent"] else 0.5)
        else:
            content_layers.append(L)

    # ------------------------------------------------------------------ grade
    say("grade")
    skip = hid | dissolve_frames | flicker_frames
    for ev in out_events:
        if ev["type"] == "flash":
            skip[ev["frame"]: min(n, ev["frame"] + 8)] = True
    sel = [i for i, k in enumerate(f.color_index) if not skip[k]]
    if len(sel) < 4:
        sel = list(range(len(f.color_index)))
    bar_frac = (static_lb or {}).get("frac", 0.0)
    stats = grade.reference_stats([f.color_thumbs[i] for i in sel], bar_frac=bar_frac)
    fit = grade.fit_grade(stats)
    grade_doc: Dict[str, Any] = {
        "graded": bool(grade.is_graded(fit)),
        "params": {k: (v if not isinstance(v, list) else [_r(x) for x in v]) if not isinstance(v, float) else _r(v) for k, v in fit["params"].items()},
        "fit": {"residual": _r(fit["residual"], 3), "neutral": fit["neutral"], "confidence": _confidence(fit["residual"]), "frames_used": len(sel)},
        "stats": {k: ([_r(x) for x in v] if isinstance(v, list) else _r(v)) for k, v in stats.items()},
        "lut": None,
    }
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)
        cube = os.path.join(out_dir, "grade.cube")
        grade.write_cube(cube, grade.bake_cube(fit["params"], 33), title="cutcraft reference grade")
        grade_doc["lut"] = {"file": "grade.cube", "size": 33, "baked_from": "params"}

    doc: Dict[str, Any] = {
        "dna_version": DNA_VERSION,
        "generator": GENERATOR,
        "source": {
            "fps": _r(fps, 3), "width": probe.width, "height": probe.height, "analysis_width": f.width,
            "aspect": probe.aspect, "duration_sec": _r(probe.duration_sec, 3), "frame_count": n,
            "vfr": bool(probe.vfr), "has_audio": bool(probe.has_audio),
        },
        "cut_stats": cut_stats,
        "shots": shot_rows,
        "events": out_events,
        "text_layers": content_layers,
        "overlays": [o.to_json() for o in overlays],
        "branding": branding,
        "grade": grade_doc,
        "letterbox": {"static": ({"frac": _r(static_lb["frac"], 4)} if static_lb else None)},
        "audio": {"present": bool(probe.has_audio)},
        "unmatched": [{**u, "t": _r(u["frame"] / fps), "strength": _r(u.get("strength", 0.0), 4)} for u in unmatched],
        "analysis": {"seconds": _r(time.time() - t_start, 2), "ocr": bool(ocr is not None), "clamped": clamped},
    }
    return plain(doc)


def write(doc: Dict[str, Any], path: str) -> None:
    os.makedirs(os.path.dirname(os.path.abspath(path)) or ".", exist_ok=True)
    with open(path, "w") as fh:
        json.dump(doc, fh, indent=1)


def schema_path() -> str:
    return os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", "..", "docs", "edit-dna.schema.json"))


def validate(doc: Dict[str, Any]) -> List[str]:
    """Schema errors as readable strings (empty when the document is valid)."""
    import jsonschema

    with open(schema_path()) as fh:
        schema = json.load(fh)
    v = jsonschema.Draft202012Validator(schema)
    errs = [f"{'/'.join(str(p) for p in e.absolute_path)}: {e.message}" for e in sorted(v.iter_errors(doc), key=lambda e: list(e.absolute_path))]
    fps = (doc.get("source") or {}).get("fps")
    for s in doc.get("shots") or []:
        if isinstance(s, dict) and s.get("layer_breakdown") is not None:
            errs.extend(breakdown.validate_shot_breakdown(s["layer_breakdown"], fps=fps))
    return errs
