#!/usr/bin/env python3
"""
CutCraft Montage Hero-Shot Quality Gate
=======================================
Eliminates non-character B-roll slop (coolers, fridges, doors, empty hallways,
walls, windows, TV screens, light bulbs, studio logos) from Rust's coarse mined
candidates BEFORE timeline planning.

Usage:
    python hero_gate.py <candidates_in.json> <candidates_out.json> [dlg_start] [dlg_end]

Input JSON:
    {"probes": [{"path": "...", "width": 1280, "height": 720, "duration_sec": 1200.0}],
     "candidates": [HeroCandidate, ...]}

Output JSON:
    Filtered, protagonist-clustered, deduplicated, ranked HeroCandidate list with
    `face_h`, `person_area`, `subject_cx`, `char_ids`, `slop_prob`, `gate` filled.
"""

from __future__ import annotations

import json
import os
import sys
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shot_tracker import (
    box_sharpness,
    compute_dhash64,
    detect_faces,
    detect_yolox,
    face_embedding,
    hamming64,
    has_screen_moire,
)


def _grab_frame_cap(cap: cv2.VideoCapture, t_sec: float, target_w: int = 640) -> Optional[np.ndarray]:
    cap.set(cv2.CAP_PROP_POS_MSEC, max(0.0, t_sec) * 1000.0)
    ok, f = cap.read()
    if not ok or f is None or f.size == 0:
        return None
    h, w = f.shape[:2]
    if w > target_w:
        nh = max(2, int(round(h * target_w / w)) & ~1)
        f = cv2.resize(f, (target_w, nh), interpolation=cv2.INTER_AREA)
    return f


def _extract_protagonist_embeddings(cap: cv2.VideoCapture, dlg_start: float, dlg_end: float) -> List[np.ndarray]:
    if dlg_end <= dlg_start + 0.5:
        return []
    embs: List[np.ndarray] = []
    times = np.linspace(dlg_start + 0.4, max(dlg_start + 0.5, dlg_end - 0.4), 10)
    for t in times:
        f = _grab_frame_cap(cap, float(t))
        if f is None:
            continue
        faces = detect_faces(f, score_thresh=0.58)
        if len(faces) == 0:
            continue
        best = max(faces, key=lambda r: float(r[2] * r[3]) * float(r[14]))
        e = face_embedding(f, best)
        if e is not None:
            embs.append(e)
    return embs


def _cluster_embeddings(embs: List[Optional[np.ndarray]], proto_embs: List[np.ndarray]) -> Tuple[List[List[int]], List[bool]]:
    """Simple online cosine clustering (OpenCV SFace threshold 0.363)."""
    clusters: List[np.ndarray] = []
    # Seed cluster 0 with protagonist mean if available
    proto_clusters: List[np.ndarray] = []
    for pe in proto_embs:
        matched = False
        for ci, c in enumerate(proto_clusters):
            if float(np.dot(pe, c)) >= 0.363:
                proto_clusters[ci] = (c + pe) / max(1e-6, float(np.linalg.norm(c + pe)))
                matched = True
                break
        if not matched:
            proto_clusters.append(pe)

    char_ids_out: List[List[int]] = []
    is_proto_out: List[bool] = []
    for emb in embs:
        if emb is None:
            char_ids_out.append([])
            is_proto_out.append(False)
            continue
        is_p = any(float(np.dot(emb, pc)) >= 0.363 for pc in proto_clusters)
        cid = -1
        for i, c in enumerate(clusters):
            if float(np.dot(emb, c)) >= 0.363:
                cid = i
                clusters[i] = (c + emb) / max(1e-6, float(np.linalg.norm(c + emb)))
                break
        if cid < 0:
            cid = len(clusters)
            clusters.append(emb)
        char_ids_out.append([cid])
        is_proto_out.append(is_p)
    return char_ids_out, is_proto_out


def gate_candidates(data: Dict[str, Any], dlg_start: float = -1.0, dlg_end: float = -1.0, relaxed: bool = False) -> Dict[str, Any]:
    # `relaxed` (channel edits need 25-45 distinct shots): lower the sharpness floors for dark /
    # motion-blurred action and accept single confident face hits. Object/screen/moire slop
    # rejection is unchanged, so coolers, doors and TV screens still never pass.
    face_sharp_min = 18.0 if relaxed else 35.0
    person_sharp_min = 15.0 if relaxed else 30.0
    # Non-dialogue montage shots must show a character: person-only (no face) passes need a
    # confident, tall, upright person box (round 2: smoke + hand-over-box inserts got through).
    person_conf_min = 0.55
    person_h_min = 0.38
    probes = data.get("probes") or []
    cands = data.get("candidates") or []
    if not probes or not cands:
        return {"candidates": cands}

    caps: Dict[int, cv2.VideoCapture] = {}
    for idx, pr in enumerate(probes):
        p = str(pr.get("path") or "")
        if p and os.path.isfile(p):
            caps[idx] = cv2.VideoCapture(p)

    proto_embs: List[np.ndarray] = []
    if 0 in caps and dlg_end > dlg_start >= 0.0:
        proto_embs = _extract_protagonist_embeddings(caps[0], dlg_start, dlg_end)

    evaluated: List[Dict[str, Any]] = []
    embs_for_cluster: List[Optional[np.ndarray]] = []
    dhashes: List[int] = []

    try:
        for cand in cands:
            ai = int(cand.get("asset_index", 0))
            st = float(cand.get("start_sec", 0.0))
            en = float(cand.get("end_sec", st + 1.5))
            # Never repeat dialogue scene inside the post-drop montage
            if ai == 0 and dlg_end > dlg_start >= 0.0:
                if en > (dlg_start - 2.0) and st < (dlg_end + 2.0):
                    continue
            cap = caps.get(ai)
            if cap is None:
                continue
            dur = max(0.3, en - st)
            sample_ts = [st + dur * 0.25, st + dur * 0.50, st + dur * 0.75]
            frames_t = [(t, f) for t, f in ((t, _grab_frame_cap(cap, t)) for t in sample_ts) if f is not None]
            frames = [f for _, f in frames_t]
            if not frames:
                continue

            face_hits = 0
            best_fh = 0.0
            best_face_cx = 0.5
            best_face_score = 0.0
            best_emb = None
            moire_hits = 0
            sharp_vals: List[float] = []
            person_hits = 0
            best_p_area = 0.0
            best_p_cx = 0.5
            slop_hits = 0

            mid_frame = frames[len(frames) // 2]
            dh, dw = mid_frame.shape[:2]
            dh64 = compute_dhash64(mid_frame)
            # per-sample hashes (25/50/75 %) so the planner can tell real sub-shots apart from repeats
            q_hashes = [[round(t, 3), format(compute_dhash64(f), "016x")] for t, f in frames_t]

            for f in frames:
                fh_, fw_ = f.shape[:2]
                faces = detect_faces(f, score_thresh=0.58)
                if len(faces) > 0:
                    top_f = max(faces, key=lambda r: float(r[2] * r[3]) * float(r[14]))
                    fh_frac = float(top_f[3]) / max(1, fh_)
                    fsc = float(top_f[14])
                    if fh_frac >= 0.085 and fsc >= 0.62:
                        if has_screen_moire(f, top_f[:4]):
                            moire_hits += 1
                        else:
                            sh = box_sharpness(f, top_f[:4])
                            sharp_vals.append(sh)
                            if sh >= face_sharp_min:
                                face_hits += 1
                                if fh_frac > best_fh:
                                    best_fh = fh_frac
                                    best_face_cx = float(top_f[0] + top_f[2] * 0.5) / max(1, fw_)
                                    best_face_score = fsc
                                    if f is mid_frame or best_emb is None:
                                        best_emb = face_embedding(f, top_f)

            # Run YOLOX on middle frame (and first/last if face didn't already pass) for person + slop check
            check_frames = [mid_frame] if face_hits >= 2 else frames
            for f in check_frames:
                fh_, fw_ = f.shape[:2]
                persons, slops = detect_yolox(f, conf_thresh=0.38)
                p_area = 0.0
                if persons:
                    p0 = persons[0]
                    p_area = float(p0[2] * p0[3]) / max(1.0, float(fw_ * fh_))
                    sh = box_sharpness(f, p0[:4])
                    # A real character, not a hand over a box or a smoke plume: confident, tall
                    # enough to hold a head + torso, and not a wide sliver (arms / props).
                    plausible = (
                        float(p0[4]) >= person_conf_min
                        and float(p0[3]) >= fh_ * person_h_min
                        and float(p0[3]) >= float(p0[2]) * 0.75
                    )
                    if p_area >= 0.06 and sh >= person_sharp_min and plausible:
                        person_hits += 1
                        if p_area > best_p_area:
                            best_p_area = p_area
                            best_p_cx = float(p0[0] + p0[2] * 0.5) / max(1, fw_)
                if slops:
                    max_slop = max(float(s[3] * s[4]) / max(1.0, float(fw_ * fh_)) for s in slops)
                    if max_slop > 0.10 and p_area < max_slop * 1.3 and face_hits < 2:
                        slop_hits += 1

            # Gate verdict
            if moire_hits >= 2 or slop_hits >= 1:
                gate = "REJECT"
                slop_prob = 0.85
            elif face_hits >= 2:
                gate = "PASS_FACE"
                slop_prob = 0.05
            elif face_hits == 1 and best_fh >= 0.14 and best_face_score >= 0.72:
                gate = "PASS_FACE"
                slop_prob = 0.12
            elif person_hits >= 3 and best_p_area >= 0.10:
                gate = "PASS_PERSON"
                slop_prob = 0.22
            elif relaxed and face_hits == 1 and best_face_score >= 0.66:
                gate = "PASS_FACE"
                slop_prob = 0.18
            elif relaxed and person_hits >= 2 and best_p_area >= 0.10:
                gate = "PASS_PERSON"
                slop_prob = 0.3
            else:
                gate = "REJECT"
                slop_prob = 0.75

            if gate == "REJECT":
                continue

            c_copy = dict(cand)
            c_copy["face_h"] = round(best_fh, 4)
            c_copy["person_area"] = round(best_p_area, 4)
            c_copy["subject_cx"] = round(best_face_cx if gate == "PASS_FACE" else best_p_cx, 4)
            c_copy["slop_prob"] = round(slop_prob, 3)
            c_copy["gate"] = gate
            c_copy["dhash"] = format(dh64, "016x")
            c_copy["dhash_q"] = q_hashes
            evaluated.append(c_copy)
            embs_for_cluster.append(best_emb)
            dhashes.append(dh64)
    finally:
        for cap in caps.values():
            cap.release()

    if not evaluated:
        return {"candidates": [], "passed": 0, "total_in": len(cands)}

    char_ids, is_proto = _cluster_embeddings(embs_for_cluster, proto_embs)
    scored_items: List[Tuple[float, int, Dict[str, Any], int]] = []
    for idx, (c, cids, proto) in enumerate(zip(evaluated, char_ids, is_proto)):
        c["char_ids"] = cids
        drama = float(c.get("drama_score", 0.5))
        subj_score = (
            min(1.0, 0.55 + float(c["face_h"]) * 2.0)
            if c["gate"] == "PASS_FACE"
            else min(0.78, 0.40 + float(c["person_area"]) * 1.4)
        )
        proto_score = 1.0 if proto else (0.35 if c["gate"] == "PASS_FACE" else 0.20)
        total_sc = 0.35 * drama + 0.40 * subj_score + 0.25 * proto_score
        c["drama_score"] = round(min(1.0, total_sc), 3)
        scored_items.append((total_sc, idx, c, dhashes[idx]))

    scored_items.sort(key=lambda x: x[0], reverse=True)

    # Deduplicate near-identical shots (dHash Hamming <= 10) and enforce minimum 2.0s spacing
    deduped: List[Dict[str, Any]] = []
    kept_hashes: List[int] = []
    for _, _, c, dh64 in scored_items:
        if any(hamming64(dh64, kh) <= 10 for kh in kept_hashes):
            continue
        if any(c["asset_index"] == k["asset_index"] and abs(c["start_sec"] - k["start_sec"]) < 2.2 for k in deduped):
            continue
        deduped.append(c)
        kept_hashes.append(dh64)
        if len(deduped) >= (96 if relaxed else 32):
            break

    # Lock the Drop Hero Shot at index 0: protagonist's largest crisp face (face_h >= 0.16)
    drop_idx = None
    for i, c in enumerate(deduped):
        if c["gate"] == "PASS_FACE" and float(c["face_h"]) >= 0.16 and (not proto_embs or c["drama_score"] >= 0.65):
            drop_idx = i
            break
    if drop_idx is not None and drop_idx > 0:
        hero_c = deduped.pop(drop_idx)
        deduped.insert(0, hero_c)

    return {
        "candidates": deduped,
        "passed": len(deduped),
        "total_in": len(cands),
        "proto_samples": len(proto_embs),
    }


def main() -> int:
    if len(sys.argv) < 3:
        sys.stderr.write("Usage: hero_gate.py <in.json> <out.json> [dlg_start] [dlg_end]\n")
        return 2
    with open(sys.argv[1], "r", encoding="utf-8") as f:
        data = json.load(f)
    ds = float(sys.argv[3]) if len(sys.argv) > 3 else -1.0
    de = float(sys.argv[4]) if len(sys.argv) > 4 else -1.0
    relaxed = len(sys.argv) > 5 and sys.argv[5] == "relaxed"
    res = gate_candidates(data, ds, de, relaxed=relaxed)
    with open(sys.argv[2], "w", encoding="utf-8") as f:
        json.dump(res, f)
    sys.stdout.write(f"hero_gate: {res.get('passed', 0)}/{res.get('total_in', 0)} passed (proto={res.get('proto_samples', 0)})\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
