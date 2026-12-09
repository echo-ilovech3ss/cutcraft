"""
visual_originality.py: the perceptual half of the originality guard.

The byte check in originality_gate.py catches a file that is the reference. It does not catch a copy that was
re-encoded, scaled, mirrored or colour graded. This module compares what the frames look like.

Each frame becomes a 64 bit difference hash (dHash): the gray frame is scaled to 9 x 8 and every pixel is
compared with its right neighbour. A re-encode, a scale, a grade or a small crop barely changes the hash,
while an unrelated frame differs in about half the bits. Hashes of the output are compared with the
reference's, including the mirrored output, because a mirrored copy is the usual way to hide a copy.

This guards the reference's PIXELS only. The reference's audio is not checked here: the user may choose to
keep the reference track and its sound effects, and that is a policy decision made elsewhere.

CLI:
    python3 visual_originality.py hash <video> --out <hashes.npy>
    python3 visual_originality.py check --reference <video or hashes.npy> --candidate <video> [--json]
Exit status 0 means original, 3 means reference pixels were found.
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple

import cv2
import numpy as np

HASH_W, HASH_H = 9, 8
MAX_DISTANCE = 9            # of 64 bits: a frame this close is the same picture
MIN_STRUCT_STD = 7.0        # below this the frame is blank, flat or a dip and carries no picture
MIN_MATCHED = 4             # sampled candidate frames that must match before the output is rejected
MIN_FRACTION = 0.04         # ...or this fraction of the sampled frames, whichever is larger
PROBE_FPS = 4.0             # frames hashed per second of video


def _popcount64(x: np.ndarray) -> np.ndarray:
    x = x - ((x >> np.uint64(1)) & np.uint64(0x5555555555555555))
    x = (x & np.uint64(0x3333333333333333)) + ((x >> np.uint64(2)) & np.uint64(0x3333333333333333))
    x = (x + (x >> np.uint64(4))) & np.uint64(0x0F0F0F0F0F0F0F0F)
    return ((x * np.uint64(0x0101010101010101)) >> np.uint64(56)).astype(np.int32)


def dhash(gray: np.ndarray) -> int:
    s = cv2.resize(gray, (HASH_W, HASH_H), interpolation=cv2.INTER_AREA)
    bits = (s[:, 1:] > s[:, :-1]).flatten()
    v = 0
    for b in bits:
        v = (v << 1) | int(b)
    return v


def dhash_pair(gray: np.ndarray) -> Tuple[int, int]:
    """(hash, hash of the mirrored frame)."""
    return dhash(gray), dhash(gray[:, ::-1])


def _centre(gray: np.ndarray, frac: float = 0.0) -> np.ndarray:
    if frac <= 0:
        return gray
    h, w = gray.shape
    dy, dx = int(h * frac), int(w * frac)
    return gray[dy: h - dy, dx: w - dx]


def video_hashes(path: str, fps: float = PROBE_FPS, max_sec: float = 600.0) -> Dict[str, np.ndarray]:
    """Hashes of frames sampled at `fps`: arrays `h` (uint64), `m` (mirrored), `t` (seconds), `ok` (has structure)."""
    w, h = 96, 160
    cmd = ["ffmpeg", "-v", "error", "-nostdin", "-i", path, "-t", f"{max_sec}", "-an", "-sn",
           "-vf", f"fps={fps},scale={w}:{h}:flags=area", "-pix_fmt", "gray", "-f", "rawvideo", "-"]
    buf = subprocess.run(cmd, check=True, capture_output=True, timeout=600).stdout
    n = len(buf) // (w * h)
    frames = np.frombuffer(buf[: n * w * h], np.uint8).reshape(n, h, w)
    hs, ms, ok = [], [], []
    for g in frames:
        a, b = dhash_pair(g)
        hs.append(a)
        ms.append(b)
        ok.append(float(g.std()) >= MIN_STRUCT_STD)
    return {
        "h": np.asarray(hs, np.uint64), "m": np.asarray(ms, np.uint64),
        "t": np.arange(n, dtype=np.float32) / fps, "ok": np.asarray(ok, bool),
    }


def save_hashes(hs: Dict[str, np.ndarray], path: str) -> None:
    os.makedirs(os.path.dirname(os.path.abspath(path)) or ".", exist_ok=True)
    np.savez_compressed(path if path.endswith(".npz") else path + ".npz", **hs)


def load_hashes(path: str) -> Dict[str, np.ndarray]:
    z = np.load(path if os.path.exists(path) else path + ".npz")
    return {k: z[k] for k in z.files}


@dataclass
class Verdict:
    original: bool
    matched: int
    sampled: int
    fraction: float
    mirrored_matches: int
    closest: List[Dict[str, Any]]

    def to_json(self) -> Dict[str, Any]:
        return {"original": self.original, "matched": self.matched, "sampled": self.sampled, "fraction": round(self.fraction, 4),
                "mirrored_matches": self.mirrored_matches, "closest": self.closest}


def compare(reference: Dict[str, np.ndarray], candidate: Dict[str, np.ndarray], max_distance: int = MAX_DISTANCE) -> Verdict:
    ref_ok = reference["ok"]
    ref_h = reference["h"][ref_ok]
    ref_t = reference["t"][ref_ok]
    if ref_h.size == 0:
        return Verdict(True, 0, int(candidate["ok"].sum()), 0.0, 0, [])
    cand_idx = np.flatnonzero(candidate["ok"])
    matched = mirrored = 0
    close: List[Dict[str, Any]] = []
    for i in cand_idx:
        d_plain = _popcount64(ref_h ^ candidate["h"][i])
        d_mirror = _popcount64(ref_h ^ candidate["m"][i])
        j, jm = int(np.argmin(d_plain)), int(np.argmin(d_mirror))
        best, via = (int(d_plain[j]), "same") if d_plain[j] <= d_mirror[jm] else (int(d_mirror[jm]), "mirrored")
        jj = j if via == "same" else jm
        if best <= max_distance:
            matched += 1
            mirrored += via == "mirrored"
            if len(close) < 12:
                close.append({"candidate_sec": round(float(candidate["t"][i]), 2), "reference_sec": round(float(ref_t[jj]), 2), "distance": best, "via": via})
    sampled = int(cand_idx.size)
    frac = matched / max(1, sampled)
    original = not (matched >= MIN_MATCHED and frac >= MIN_FRACTION)
    return Verdict(original, matched, sampled, frac, mirrored, close)


def check(reference_path: str, candidate_path: str) -> Verdict:
    ref = load_hashes(reference_path) if reference_path.endswith(".npz") or reference_path.endswith(".npy") else video_hashes(reference_path)
    cand = video_hashes(candidate_path)
    return compare(ref, cand)


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("hash")
    a.add_argument("video")
    a.add_argument("--out", required=True)
    c = sub.add_parser("check")
    c.add_argument("--reference", required=True)
    c.add_argument("--candidate", required=True)
    c.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    if args.cmd == "hash":
        save_hashes(video_hashes(args.video), args.out)
        print(args.out)
        return 0
    v = check(args.reference, args.candidate)
    if args.json:
        print(json.dumps(v.to_json()))
    else:
        print(("original" if v.original else "REFERENCE PIXELS FOUND") + f": {v.matched}/{v.sampled} frames match")
    return 0 if v.original else 3


if __name__ == "__main__":
    sys.exit(main())
