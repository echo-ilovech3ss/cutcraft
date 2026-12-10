"""
breakdown.py: mandatory Layer-by-Layer / Shot-by-Shot Effect Breakdown parser, validator,
and mapper into Edit DNA v1 (`docs/edit-dna.schema.json`).

Enforces that every shot/beat is broken down into an ordered, numbered effect stack (1..N)
covering all six compositing and timing categories:
  1. background_compositing
  2. color_grade
  3. camera_motion
  4. typography_strokes
  5. overlays_bursts_tracking
  6. transitions_beat_sfx

Vague generic summaries (e.g. "fast-paced edit with zoom") are rejected, and every named
visual technique must map into typed `fx`, `layers`, or `unmatched`.
"""
from __future__ import annotations

import json
import re
from typing import Any, Dict, List, Optional, Tuple

LAYER_CATEGORIES: Tuple[str, ...] = (
    "background_compositing",
    "color_grade",
    "camera_motion",
    "typography_strokes",
    "overlays_bursts_tracking",
    "transitions_beat_sfx",
)

ALL_FX_TYPES: Tuple[str, ...] = (
    "zoom_punch",
    "shake",
    "flash",
    "rgb_split",
    "impact_frame",
    "flicker",
    "letterbox",
    "blur_in",
    "glow",
    "film_burn",
    "shape_layer_burst",
    "text_behind_subject",
    "subtitle_captions",
    "shatter_particle_burst",
    "flash_zoom_blur",
    "duotone_grade",
    "text_3d_extruded",
    "graffiti_sticker_overlay",
    "directional_blur_whip",
    "camera_3d_flythrough",
    "light_streak_flare",
    "zoom_blur_push",
    "neon_write_on_stroke",
    "masked_text_glow_stroke",
    "motion_tracked_doodle",
    "luma_matte_flash",
    "rotoscope_cutout",
    "text_3d_plane_burst",
)

TECHNIQUE_SYNONYMS: Tuple[Tuple[Tuple[str, ...], str], ...] = (
    (("shape_layer_burst", "shape layer burst", "geometric radial burst", "shape burst"), "shape_layer_burst"),
    (("text_behind_subject", "text behind subject", "behind subject text", "behind-subject text"), "text_behind_subject"),
    (("subtitle_captions", "subtitle captions", "subtitle caption", "bottom captions", "lyric captions"), "subtitle_captions"),
    (("shatter_particle_burst", "shatter particle burst", "shatter burst", "particle shatter", "geometric shards"), "shatter_particle_burst"),
    (("flash_zoom_blur", "flash zoom blur", "flash-zoom-blur"), "flash_zoom_blur"),
    (("duotone_grade", "duotone grade", "duotone palette", "duotone", "two-color grade", "two-tone grade"), "duotone_grade"),
    (("text_3d_extruded", "3d extruded text", "3d beveled text", "extruded text"), "text_3d_extruded"),
    (("graffiti_sticker_overlay", "graffiti sticker overlay", "graffiti sticker", "sticker overlay", "graffiti tag"), "graffiti_sticker_overlay"),
    (("directional_blur_whip", "directional blur whip", "directional whip", "whip blur"), "directional_blur_whip"),
    (("camera_3d_flythrough", "3d camera fly-through", "3d camera flythrough", "camera fly-through", "camera flythrough"), "camera_3d_flythrough"),
    (("light_streak_flare", "light streak flare", "anamorphic light streak", "light streak"), "light_streak_flare"),
    (("zoom_blur_push", "zoom blur push", "radial zoom blur push", "zoom-blur push"), "zoom_blur_push"),
    (("neon_write_on_stroke", "neon write-on stroke", "neon write on stroke", "write-on stroke", "neon stroke"), "neon_write_on_stroke"),
    (("masked_text_glow_stroke", "masked text glow stroke", "masked glow stroke", "hollow glow text"), "masked_text_glow_stroke"),
    (("motion_tracked_doodle", "motion tracked doodle", "motion-tracked doodle", "tracked doodle", "eye glow", "eye_glow"), "motion_tracked_doodle"),
    (("luma_matte_flash", "luma matte flash", "luma-matte flash", "luma matte"), "luma_matte_flash"),
    (("rotoscope_cutout", "rotoscope cut-out", "rotoscope cutout", "rotoscope"), "rotoscope_cutout"),
    (("text_3d_plane_burst", "3d text plane light burst", "3d text plane", "text 3d plane burst", "text plane burst"), "text_3d_plane_burst"),
    (("zoom_punch", "zoom punch"), "zoom_punch"),
    (("rgb_split", "rgb split", "chromatic aberration"), "rgb_split"),
    (("impact_frame", "impact frame"), "impact_frame"),
    (("film_burn", "film burn", "light leak"), "film_burn"),
    (("blur_in", "blur in", "blur-in"), "blur_in"),
    (("letterbox",), "letterbox"),
    (("flicker",), "flicker"),
    (("shake",), "shake"),
    (("glow", "bloom"), "glow"),
    (("flash",), "flash"),
)

VAGUE_PHRASES: Tuple[str, ...] = (
    "fast-paced edit",
    "fast paced edit",
    "fast-paced montage",
    "fast paced montage",
    "quick cuts",
    "dynamic cuts",
    "cool transitions",
    "smooth transitions",
    "cinematic look",
    "high-energy edit",
    "high energy edit",
    "high-energy montage",
    "high energy montage",
    "various effects",
    "lots of effects",
    "multiple effects",
    "aesthetic edit",
    "viral style",
    "nice color grade",
    "good pacing",
    "energetic edit",
    "stylized edit",
)

BARE_GENERIC_TOKENS = frozenset({
    "zoom", "edit", "effect", "effects", "transition", "transitions", "blur",
    "text", "color", "grade", "filter", "overlay", "motion", "cut", "cuts",
    "vfx", "fx", "unknown", "n/a", "tbd",
})


def _normalize_label(raw: str) -> str:
    cleaned = re.sub(r"[^a-z0-9_\- ]+", " ", raw.lower())
    return " ".join(cleaned.split())


def canonical_fx_for_technique(technique: str) -> Optional[str]:
    norm = _normalize_label(technique)
    if not norm:
        return None
    for patterns, fx in TECHNIQUE_SYNONYMS:
        for pat in patterns:
            if pat in norm:
                return fx
    return None


def detect_vague_summary(text: str) -> Optional[str]:
    norm = _normalize_label(text)
    if not norm:
        return "empty"
    if norm in BARE_GENERIC_TOKENS:
        return f"bare generic term '{norm}'"
    for phrase in VAGUE_PHRASES:
        if phrase in norm and canonical_fx_for_technique(norm) is None:
            return f"vague generic summary '{phrase}'"
    return None


def _default_fx_params(fx_type: str, p: Dict[str, Any]) -> Dict[str, Any]:
    def fl(k: str, d: float, lo: float, hi: float) -> float:
        try:
            v = float(p.get(k, d))
        except (TypeError, ValueError):
            v = d
        return max(lo, min(hi, v))

    def it(k: str, d: int, lo: int, hi: int) -> int:
        try:
            v = int(p.get(k, d))
        except (TypeError, ValueError):
            v = d
        return max(lo, min(hi, v))

    def st(k: str, d: str) -> str:
        val = str(p.get(k) or "").strip()
        return val if val else d

    def bl(k: str, d: bool) -> bool:
        return bool(p.get(k, d))

    table = {
        "zoom_punch": lambda: {"scale": fl("scale", 1.15, 1.0, 2.0), "decay": fl("decay", 0.18, 0.03, 2.0)},
        "shake": lambda: {"amp": fl("amp", 0.025, 0.002, 0.12), "hz": fl("hz", 12.0, 1.0, 40.0), "decay": fl("decay", 0.25, 0.03, 2.0), "rot_deg": fl("rot_deg", 1.2, 0.0, 8.0)},
        "flash": lambda: {"color": "black" if st("color", "white").lower() == "black" else "white", "dur": fl("dur", 0.10, 0.01, 1.0), "alpha": fl("alpha", 0.80, 0.03, 1.0)},
        "rgb_split": lambda: {"frac": fl("frac", 0.014, 0.002, 0.08), "decay": fl("decay", 0.15, 0.02, 1.5)},
        "impact_frame": lambda: {"frames": fl("frames", 2.0, 1.0, 6.0)},
        "flicker": lambda: {"hz": fl("hz", 15.0, 2.0, 60.0), "alpha": fl("alpha", 0.45, 0.05, 0.95), "dur": fl("dur", 0.8, 0.1, 5.0)},
        "letterbox": lambda: {"frac": fl("frac", 0.11, 0.01, 0.45), "in": fl("in", 0.12, 0.02, 1.0), "until": fl("until", 4.0, 0.0, 1.0e6)},
        "blur_in": lambda: {"dur": fl("dur", 0.22, 0.05, 1.0), "radius": fl("radius", 0.025, 0.002, 0.1)},
        "glow": lambda: {"amount": fl("amount", 0.55, 0.05, 1.5), "decay": fl("decay", 0.35, 0.05, 2.0)},
        "film_burn": lambda: {"dur": fl("dur", 0.55, 0.1, 3.0), "alpha": fl("alpha", 0.70, 0.05, 1.0)},
        "shape_layer_burst": lambda: {"dur": fl("dur", 0.4, 0.05, 2.0), "count": it("count", 12, 3, 64), "color": st("color", "#ff2a6d"), "alpha": fl("alpha", 0.85, 0.05, 1.0)},
        "text_behind_subject": lambda: {"text": st("text", "DROP"), "dur": fl("dur", 1.2, 0.1, 10.0), "color": st("color", "#ffffff"), "size_frac": fl("size_frac", 0.16, 0.04, 0.35), "y_frac": fl("y_frac", 0.42, 0.05, 0.95)},
        "subtitle_captions": lambda: {"text": st("text", "caption"), "dur": fl("dur", 1.5, 0.1, 10.0), "color": st("color", "#ffffff"), "bg_alpha": fl("bg_alpha", 0.55, 0.0, 1.0), "y_frac": fl("y_frac", 0.86, 0.5, 0.96)},
        "shatter_particle_burst": lambda: {"dur": fl("dur", 0.6, 0.05, 2.5), "count": it("count", 24, 4, 120), "color": st("color", "#00f0ff"), "alpha": fl("alpha", 0.9, 0.05, 1.0)},
        "flash_zoom_blur": lambda: {"dur": fl("dur", 0.35, 0.05, 1.5), "strength": fl("strength", 0.6, 0.05, 1.0), "flash_alpha": fl("flash_alpha", 0.75, 0.05, 1.0)},
        "duotone_grade": lambda: {"dur": fl("dur", 2.0, 0.05, 30.0), "shadow_color": st("shadow_color", "#09040a"), "highlight_color": st("highlight_color", "#ff1e6e"), "mix": fl("mix", 0.85, 0.05, 1.0)},
        "text_3d_extruded": lambda: {"text": st("text", "LEVEL UP"), "dur": fl("dur", 1.4, 0.1, 10.0), "color": st("color", "#ffffff"), "extrude_color": st("extrude_color", "#ff1e6e"), "depth": fl("depth", 0.025, 0.005, 0.08), "behind_subject": bl("behind_subject", True)},
        "graffiti_sticker_overlay": lambda: {"text": st("text", "RAW"), "dur": fl("dur", 1.0, 0.1, 10.0), "color": st("color", "#ffe600"), "x_frac": fl("x_frac", 0.22, 0.0, 1.0), "y_frac": fl("y_frac", 0.25, 0.0, 1.0), "rot_deg": fl("rot_deg", -12.0, -45.0, 45.0)},
        "directional_blur_whip": lambda: {"dur": fl("dur", 0.25, 0.05, 1.5), "angle_deg": fl("angle_deg", 0.0, -180.0, 180.0), "strength": fl("strength", 0.06, 0.01, 0.15)},
        "camera_3d_flythrough": lambda: {"text": st("text", "ENTER"), "dur": fl("dur", 1.2, 0.1, 5.0), "tilt_deg": fl("tilt_deg", 18.0, -45.0, 45.0), "zoom_end": fl("zoom_end", 2.0, 1.05, 3.5), "color": st("color", "#ffffff")},
        "light_streak_flare": lambda: {"dur": fl("dur", 0.5, 0.05, 2.5), "color": st("color", "#00e5ff"), "angle_deg": fl("angle_deg", -15.0, -90.0, 90.0), "alpha": fl("alpha", 0.85, 0.05, 1.0)},
        "zoom_blur_push": lambda: {"dur": fl("dur", 0.3, 0.05, 1.5), "strength": fl("strength", 0.7, 0.05, 1.0), "flash_alpha": fl("flash_alpha", 0.65, 0.0, 1.0)},
        "neon_write_on_stroke": lambda: {"dur": fl("dur", 0.9, 0.1, 5.0), "color": st("color", "#39ff14"), "thickness": fl("thickness", 0.012, 0.003, 0.04), "pattern": st("pattern", "wave")},
        "masked_text_glow_stroke": lambda: {"text": st("text", "VIBE"), "dur": fl("dur", 1.2, 0.1, 10.0), "color": st("color", "#00f0ff"), "size_frac": fl("size_frac", 0.18, 0.04, 0.35), "y_frac": fl("y_frac", 0.45, 0.05, 0.95)},
        "motion_tracked_doodle": lambda: {"dur": fl("dur", 1.5, 0.1, 10.0), "color": st("color", "#ffea00"), "style": st("style", "eye_glow"), "alpha": fl("alpha", 0.9, 0.05, 1.0)},
        "luma_matte_flash": lambda: {"dur": fl("dur", 0.3, 0.05, 1.5), "bg_color": st("bg_color", "#ffffff"), "fg_color": st("fg_color", "#0b0b0f"), "alpha": fl("alpha", 0.9, 0.05, 1.0)},
        "rotoscope_cutout": lambda: {"dur": fl("dur", 1.6, 0.1, 15.0), "bg_color": st("bg_color", "#1b0029"), "outline_color": st("outline_color", "#ff2a6d"), "outline_px": fl("outline_px", 0.006, 0.0, 0.02)},
        "text_3d_plane_burst": lambda: {"text": st("text", "BOOM"), "dur": fl("dur", 1.1, 0.1, 5.0), "color": st("color", "#ffffff"), "burst_color": st("burst_color", "#ff2a6d"), "tilt_deg": fl("tilt_deg", -16.0, -45.0, 45.0)},
    }
    if fx_type not in table:
        raise ValueError(f"unknown fx_type '{fx_type}'")
    return table[fx_type]()


def validate_shot_breakdown(sb: Dict[str, Any], fps: Optional[float] = None) -> List[str]:
    errs: List[str] = []
    if not isinstance(sb, dict):
        return ["shot breakdown must be an object"]
    si = sb.get("shot_index", "?")
    tag = f"shot {si}"
    sf, ef = sb.get("start_frame", 0), sb.get("end_frame", 0)
    sm, em = sb.get("start_ms", 0), sb.get("end_ms", 0)
    if ef <= sf:
        errs.append(f"{tag}: end_frame ({ef}) must exceed start_frame ({sf})")
    if em < sm:
        errs.append(f"{tag}: end_ms ({em}) is before start_ms ({sm})")
    layers = sb.get("layers")
    if not isinstance(layers, list) or not layers:
        errs.append(f"{tag}: layers cannot be empty; provide an ordered numbered effect stack")
        return errs

    covered = set()
    has_transition_anchor = False

    for idx, layer in enumerate(layers):
        if not isinstance(layer, dict):
            errs.append(f"{tag} layer {idx + 1}: must be an object")
            continue
        expected_order = idx + 1
        order = layer.get("order")
        if order != expected_order:
            errs.append(f"{tag}: layer order must be strictly sequential 1..N (expected {expected_order}, got {order})")
        cat = layer.get("category")
        if cat not in LAYER_CATEGORIES:
            errs.append(f"{tag} layer {order}: invalid category {cat!r}")
        tech = str(layer.get("technique") or "")
        vague = detect_vague_summary(tech)
        if vague:
            errs.append(f"{tag} layer {order}: technique rejected ({vague})")
        notes = str(layer.get("notes") or "")
        if notes.strip():
            nv = detect_vague_summary(notes)
            if nv:
                errs.append(f"{tag} layer {order}: notes rejected ({nv})")

        fr = int(layer.get("frame", -1))
        ms = int(layer.get("timestamp_ms", -1))
        if fr < sf or fr > ef:
            errs.append(f"{tag} layer {order}: frame {fr} outside shot bounds {sf}..{ef}")
        if ms < sm or ms > em:
            errs.append(f"{tag} layer {order}: timestamp_ms {ms} outside shot bounds {sm}..{em}")
        if fps and fps > 0:
            exp_ms = (fr / fps) * 1000.0
            tol_ms = max(20.0, 1500.0 / fps)
            if abs(ms - exp_ms) > tol_ms:
                errs.append(f"{tag} layer {order}: timestamp_ms {ms} disagrees with frame {fr} at {fps:.2f} fps")

        target = layer.get("target")
        inferred = canonical_fx_for_technique(tech)
        if target == "fx":
            fx = layer.get("fx_type")
            if fx not in ALL_FX_TYPES:
                errs.append(f"{tag} layer {order}: unknown or missing fx_type {fx!r}")
            elif inferred and fx != inferred:
                errs.append(f"{tag} layer {order}: technique {tech!r} maps to '{inferred}', not '{fx}'")
        elif target == "layers":
            lk = str(layer.get("layer_kind") or "").strip()
            if not lk:
                errs.append(f"{tag} layer {order}: target 'layers' requires layer_kind")
            if inferred:
                allowed = (
                    (inferred in ("subtitle_captions", "text_behind_subject") and lk == "text_layer")
                    or (inferred == "rotoscope_cutout" and lk == "rotoscope_mask")
                    or (inferred == "luma_matte_flash" and lk == "luma_matte")
                    or (inferred == "duotone_grade" and lk in ("grade", "lut"))
                )
                if not allowed and layer.get("fx_type") != inferred:
                    errs.append(f"{tag} layer {order}: named FX {tech!r} must target 'fx' with fx_type '{inferred}'")
        elif target == "unmatched":
            reason = str(layer.get("unmatched_reason") or "").strip()
            if not reason:
                errs.append(f"{tag} layer {order}: target 'unmatched' requires unmatched_reason")
            else:
                rv = detect_vague_summary(reason)
                if rv:
                    errs.append(f"{tag} layer {order}: unmatched_reason rejected ({rv})")
            if inferred:
                errs.append(f"{tag} layer {order}: known technique {tech!r} must map to typed fx '{inferred}', not 'unmatched'")
        else:
            errs.append(f"{tag} layer {order}: invalid target {target!r}")

        if cat == "transitions_beat_sfx":
            anchor = layer.get("beat_sfx_anchor")
            if isinstance(anchor, dict) and str(anchor.get("trigger_sound") or "").strip():
                has_transition_anchor = True
            else:
                errs.append(f"{tag} layer {order}: transitions_beat_sfx layer requires beat_sfx_anchor with non-empty trigger_sound")

        if cat in LAYER_CATEGORIES:
            covered.add(cat)

    if not has_transition_anchor:
        errs.append(f"{tag}: missing required 'transitions_beat_sfx' layer with beat_sfx_anchor")

    absent = sb.get("absent_categories") or {}
    for cat in LAYER_CATEGORIES:
        if cat in covered:
            continue
        reason = str(absent.get(cat) or "").strip()
        if not reason:
            errs.append(f"{tag}: missing category '{cat}' in layers or absent_categories")
        elif cat == "transitions_beat_sfx":
            errs.append(f"{tag}: transitions_beat_sfx cannot be absent")

    return errs


def validate_reference_breakdown(
    rb: Dict[str, Any],
    expected_shots: Optional[List[Dict[str, Any]]] = None,
    fps: Optional[float] = None,
) -> List[str]:
    errs: List[str] = []
    if not isinstance(rb, dict):
        return ["breakdown must be a JSON object"]
    if rb.get("summary") is not None:
        v = detect_vague_summary(str(rb["summary"]))
        if v:
            errs.append(f"breakdown summary rejected ({v})")
    shots = rb.get("shots")
    if not isinstance(shots, list) or not shots:
        errs.append("breakdown must contain at least one shot")
        return errs

    seen = set()
    for sb in shots:
        si = sb.get("shot_index") if isinstance(sb, dict) else None
        if si in seen:
            errs.append(f"duplicate breakdown for shot {si}")
        if isinstance(si, int):
            seen.add(si)
        errs.extend(validate_shot_breakdown(sb, fps=fps))

    if expected_shots is not None:
        for s in expected_shots:
            if s["index"] not in seen:
                errs.append(f"missing layer breakdown for shot {s['index']}")
    return errs


def parse_and_validate_breakdown(
    raw: str,
    expected_shots: Optional[List[Dict[str, Any]]] = None,
    fps: Optional[float] = None,
) -> Dict[str, Any]:
    s = raw.strip()
    if not (s.startswith("{") and s.endswith("}")):
        a, b = s.find("{"), s.rfind("}")
        if a < 0 or b <= a:
            raise ValueError("response is not valid JSON")
        s = s[a: b + 1]
    data = json.loads(s)
    errs = validate_reference_breakdown(data, expected_shots=expected_shots, fps=fps)
    if errs:
        raise ValueError("; ".join(errs))
    return data


def apply_breakdown_to_dna(doc: Dict[str, Any], rb: Dict[str, Any]) -> Dict[str, Any]:
    from . import dna as dna_mod

    fps = float(doc["source"]["fps"])
    errs = validate_reference_breakdown(rb, expected_shots=doc["shots"], fps=fps)
    if errs:
        raise ValueError("; ".join(errs))

    n = int(doc["source"]["frame_count"])
    by_idx = {s["index"]: s for s in doc["shots"]}
    events = list(doc.get("events") or [])
    unmatched = list(doc.get("unmatched") or [])
    next_id = len(events)

    for sb in rb["shots"]:
        si = sb["shot_index"]
        if si in by_idx:
            by_idx[si]["layer_breakdown"] = sb
        for layer in sb["layers"]:
            fr = min(max(0, int(layer["frame"])), max(0, n - 1))
            if layer["target"] == "fx":
                fx_type = layer.get("fx_type") or canonical_fx_for_technique(layer["technique"])
                params = _default_fx_params(fx_type, layer.get("params") or {})
                exists = any(e["type"] == fx_type and abs(int(e["frame"]) - fr) <= 1 for e in events)
                if not exists:
                    events.append({
                        "id": f"bd{next_id}",
                        "type": fx_type,
                        "frame": fr,
                        "t": round(fr / fps, 5),
                        "shot": si,
                        "on_cut": any(abs(s["start_frame"] - fr) <= 1 for s in doc["shots"]),
                        "params": params,
                    })
                    next_id += 1
            elif layer["target"] == "unmatched":
                unmatched.append({
                    "kind": layer["technique"],
                    "frame": fr,
                    "t": round(fr / fps, 4),
                    "strength": float((layer.get("params") or {}).get("strength", 0.5)),
                    "reason": str(layer.get("unmatched_reason") or ""),
                })

    events.sort(key=lambda e: (e["frame"], e["id"]))
    doc["events"] = events
    doc["unmatched"] = unmatched
    schema_errs = dna_mod.validate(doc)
    if schema_errs:
        raise ValueError("; ".join(schema_errs))
    return dna_mod.plain(doc)
