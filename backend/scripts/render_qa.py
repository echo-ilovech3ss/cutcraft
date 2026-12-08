#!/usr/bin/env python3
"""
CutCraft Output Render QA Gate
==============================
Verifies the FINAL rendered MP4 before delivery so framing/subject/loudness/copying
bugs are caught automatically instead of shipped.

Usage:
    python render_qa.py <video.mp4> [--drop <sec>] [--show <name>] [--song <title>] [--captions <json>]
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from typing import Any, Dict, List

import cv2
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shot_tracker import compute_dhash64, detect_faces, detect_yolox, hamming64


def measure_loudness(mp4_path: str) -> Dict[str, float]:
    p = subprocess.run(
        ["ffmpeg", "-hide_banner", "-i", mp4_path, "-af", "ebur128=peak=true", "-f", "null", "-"],
        stderr=subprocess.PIPE,
        stdout=subprocess.DEVNULL,
        text=True,
    )
    lufs = None
    tp = None
    for line in p.stderr.splitlines():
        m_i = re.search(r"I:\s*(-?\d+(?:\.\d+)?)\s*LUFS", line)
        if m_i:
            lufs = float(m_i.group(1))
        m_tp = re.search(r"Peak:\s*(-?\d+(?:\.\d+)?)\s*dBFS", line)
        if m_tp:
            tp = float(m_tp.group(1))
    return {"lufs": lufs if lufs is not None else -99.0, "true_peak_dbtp": tp if tp is not None else 0.0}


def check_originality(show: str, song: str, text_blob: str, fp_path: str) -> Dict[str, Any]:
    if not fp_path or not os.path.isfile(fp_path):
        return {"ok": True, "reason": "no_fingerprints_file"}
    with open(fp_path, encoding="utf-8") as f:
        data = json.load(f)
    show_l = (show or "").lower()
    song_l = re.sub(r"[^a-z0-9]+", " ", (song or "").lower()).strip()
    txt_toks = set(re.findall(r"[a-z]{3,}", (text_blob or "").lower()))
    for bs in data.get("blocked_songs") or []:
        if len(bs) >= 4 and song_l and f" {bs} " in f" {song_l} ":
            return {"ok": False, "reason": f"song is a reference edit's song: {bs}"}

    for ref in data.get("references") or []:
        r_show = (ref.get("show") or "").lower()
        if show_l and r_show and r_show not in show_l and show_l not in r_show:
            continue
        r_song = (ref.get("song_norm") or "").strip()
        if r_song and len(r_song) >= 5 and song_l and (r_song in song_l or song_l in r_song):
            return {"ok": False, "reason": f"song matches reference {ref.get('video_id')}: {r_song}"}
        for q in ref.get("quotes") or []:
            q_toks = set(re.findall(r"[a-z]{3,}", q.lower()))
            if len(q_toks) >= 3 and txt_toks:
                overlap = len(q_toks & txt_toks) / len(q_toks)
                if overlap >= 0.70:
                    return {"ok": False, "reason": f"dialogue overlaps reference quote '{q}' ({overlap:.0%})"}
    return {"ok": True, "reason": "original"}


def repeat_report(timeline_path: str, frames: List[np.ndarray], fps_qa: float = 4.0) -> Dict[str, Any]:
    """No-repeat audit. Structural: any two V1 clips whose source ranges overlap on the same asset.
    Visual: dHash of each rendered shot's middle frame; non-adjacent shots within Hamming 8 are repeats."""
    with open(timeline_path, encoding="utf-8") as f:
        tl = json.load(f)
    clips = sorted((tl.get("video_tracks") or [{}])[0].get("clips") or [], key=lambda c: float(c["start_sec"]))
    overlaps = []
    for i in range(len(clips)):
        for j in range(i + 1, len(clips)):
            a, b = clips[i], clips[j]
            if a["asset_id"] != b["asset_id"]:
                continue
            if float(a["source_in_sec"]) < float(b["source_out_sec"]) and float(b["source_in_sec"]) < float(a["source_out_sec"]):
                overlaps.append([a["id"], b["id"]])
    hashes = []
    for c in clips:
        st, en = float(c["start_sec"]), float(c["end_sec"])
        k = int(round((st + en) * 0.5 * fps_qa))
        if 0 <= k < len(frames) and en - st >= 0.3:
            hashes.append((c["id"], compute_dhash64(frames[k])))
    visual = []
    for i in range(len(hashes)):
        for j in range(i + 2, len(hashes)):
            if hamming64(hashes[i][1], hashes[j][1]) <= 8:
                visual.append([hashes[i][0], hashes[j][0]])
    return {"shots": len(clips), "source_overlaps": overlaps, "visual_repeats": visual}


def exposure_report(frames: List[np.ndarray], fps_qa: float = 4.0) -> Dict[str, float]:
    ys = [cv2.cvtColor(cv2.resize(f, (160, int(160 * f.shape[0] / f.shape[1]))), cv2.COLOR_BGR2GRAY).astype(np.float32) for f in frames]
    means = np.array([y.mean() for y in ys])
    hook = means[: max(1, int(2 * fps_qa))]
    return {
        "luma_mean": round(float(means.mean()), 1),
        "luma_p50": round(float(np.median([np.median(y) for y in ys])), 1),
        "luma_p95": round(float(np.median([np.percentile(y, 95) for y in ys])), 1),
        "rms_contrast": round(float(np.mean([y.std() for y in ys])), 1),
        "dark_frame_pct": round(float(100 * np.mean(means < 40)), 1),
        "hook_luma_2s": round(float(hook.mean()), 1),
        "hook_luma_min": round(float(hook.min()), 1),
    }


def run_qa(mp4_path: str, drop_sec: float = 0.0, show: str = "", song: str = "", text_blob: str = "", fp_path: str = "",
           timeline_path: str = "", archetype: str = "", dna_path: str = "") -> Dict[str, Any]:
    probe = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,r_frame_rate:format=duration",
        "-of", "json", mp4_path,
    ], text=True))
    w = int(probe["streams"][0]["width"])
    h = int(probe["streams"][0]["height"])
    dur = float(probe["format"]["duration"])

    # Decode at 4 fps for QA verification
    dw = 480
    dh = max(2, int(round(dw * h / max(1, w))) & ~1)
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", mp4_path, "-an", "-vf", f"fps=4,scale={dw}:{dh}", "-f", "rawvideo", "-pix_fmt", "bgr24", "-"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True,
    ).stdout
    fsz = dw * dh * 3
    n = len(raw) // fsz
    frames = [np.frombuffer(raw[i * fsz:(i + 1) * fsz], np.uint8).reshape(dh, dw, 3) for i in range(n)]

    total_subject = 0
    dlg_frames = 0
    dlg_subject = 0
    face_total = 0
    face_in_bounds = 0
    post_hashes: List[int] = []

    for i, f in enumerate(frames):
        t = i / 4.0
        in_dlg = drop_sec > 0.5 and t < drop_sec - 0.15
        if in_dlg:
            dlg_frames += 1
        faces = detect_faces(f, score_thresh=0.50)
        has_subj = False
        if len(faces) > 0:
            has_subj = True
            top_f = max(faces, key=lambda r: float(r[2] * r[3]))
            fx, fy, fw, fh_ = float(top_f[0]), float(top_f[1]), float(top_f[2]), float(top_f[3])
            face_total += 1
            # Face is cleanly inside canvas (not severely sliced by left/right/top/bottom border)
            if fx >= -0.08 * fw and (fx + fw) <= dw + 0.08 * fw and fy >= -0.10 * fh_ and (fy + fh_) <= dh + 0.10 * fh_:
                face_in_bounds += 1
        else:
            persons, _ = detect_yolox(f, conf_thresh=0.35)
            if persons and (persons[0][2] * persons[0][3]) / max(1.0, float(dw * dh)) >= 0.03:
                has_subj = True

        if has_subj:
            total_subject += 1
            if in_dlg:
                dlg_subject += 1
        if drop_sec > 0.5 and t >= drop_sec + 0.2 and i % 3 == 0:
            post_hashes.append(compute_dhash64(f))

    loud = measure_loudness(mp4_path)
    orig = check_originality(show, song, text_blob, fp_path)

    subj_pct = (total_subject / max(1, n)) * 100.0
    dlg_pct = (dlg_subject / max(1, dlg_frames)) * 100.0 if dlg_frames > 0 else 100.0
    bounds_pct = (face_in_bounds / max(1, face_total)) * 100.0 if face_total > 0 else 100.0

    checks = {
        "subject_on_canvas_pct": round(subj_pct, 1),
        "dialogue_subject_pct": round(dlg_pct, 1),
        "face_in_bounds_pct": round(bounds_pct, 1),
        "lufs": round(loud["lufs"], 2),
        "true_peak_dbtp": round(loud["true_peak_dbtp"], 2),
        "resolution": f"{w}x{h}",
        "duration_sec": round(dur, 2),
        "originality": orig,
    }
    passed = (
        subj_pct >= 80.0
        and dlg_pct >= 85.0
        and bounds_pct >= 90.0
        and (-13.5 <= loud["lufs"] <= -8.5)
        and loud["true_peak_dbtp"] <= -0.3
        and bool(orig["ok"])
    )
    # ---- round 2: exposure vs the measured reference range, hook brightness, no repeats ----
    exp = exposure_report(frames)
    checks["exposure"] = exp
    hook_ok = exp["hook_luma_2s"] >= 40.0 and exp["hook_luma_min"] >= 18.0
    checks["hook_ok"] = hook_ok
    exp_ok = True
    if archetype and dna_path and os.path.isfile(dna_path):
        with open(dna_path, encoding="utf-8") as f:
            meas = (json.load(f).get("archetypes", {}).get(archetype, {}) or {}).get("measured") or {}
        rng = meas.get("luma_mean")
        if isinstance(rng, list) and len(rng) == 2:
            lo, hi = float(rng[0]) * 0.85, float(rng[1]) * 1.1
            exp_ok = lo <= exp["luma_mean"] <= hi
            checks["exposure_ref_range"] = [round(lo, 1), round(hi, 1)]
    checks["exposure_ok"] = exp_ok
    rep_ok = True
    if timeline_path and os.path.isfile(timeline_path):
        rr = repeat_report(timeline_path, frames)
        checks["repeats"] = rr
        rep_ok = not rr["source_overlaps"] and not rr["visual_repeats"]
    checks["no_repeats"] = rep_ok
    passed = passed and hook_ok and exp_ok and rep_ok
    checks["passed"] = passed
    return checks


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("mp4")
    ap.add_argument("--drop", type=float, default=0.0)
    ap.add_argument("--show", default="")
    ap.add_argument("--song", default="")
    ap.add_argument("--text", default="")
    ap.add_argument("--fingerprints", default="")
    ap.add_argument("--timeline", default="", help="timeline.json: structural + visual no-repeat audit")
    ap.add_argument("--archetype", default="", help="compare exposure with docs/edit-channel-dna.json measured range")
    ap.add_argument("--dna", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "docs", "edit-channel-dna.json"))
    args = ap.parse_args()
    res = run_qa(args.mp4, args.drop, args.show, args.song, args.text, args.fingerprints, args.timeline, args.archetype, args.dna)
    print(json.dumps(res, indent=2))
    return 0 if res["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
