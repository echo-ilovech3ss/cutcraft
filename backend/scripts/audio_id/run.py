"""
run.py: command line for the audio identification stage.

  match  --reference reel.mp4 [--track full.mp3] [--library library.json] [--clips dir] --out audio_match.json
  index  --dir assets/sfx --out assets/sfx/library.json

`match` finds where the reel's music sits inside the full track (when a track is given), the SFX in the reel and
the library files that sound like them. It never contacts a network service.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

from . import align, sfx
from .signal_io import duration_sec, has_audio, load_mono, loudness

SCHEMA = "cutcraft.audio-match/1"


def match(reference: str, track: str | None, library: str | None, clips: str | None) -> dict:
    out: dict = {"schema": SCHEMA, "reference": {"path": os.path.basename(reference), "duration_sec": 0.0, "has_audio": False}}
    if not has_audio(reference):
        out["track"] = None
        out["sfx"] = {"source": "none", "events": []}
        out["note"] = "the reference has no audio stream"
        return out
    reel = load_mono(reference)
    out["reference"].update({"duration_sec": round(duration_sec(reference), 3), "has_audio": True, "loudness": loudness(reference)})
    lib = sfx.load_library(library) if library and os.path.exists(library) else []
    tr = None
    m = None
    if track:
        tr = load_mono(track)
        m = align.locate(reel, tr)
        out["track"] = {"path": os.path.basename(track), "duration_sec": round(tr.size / 22050.0, 3), **m.to_json()}
    else:
        out["track"] = None
    use_track = tr is not None and m is not None and m.matched
    res = sfx.analyze(reel, lib, tr if use_track else None, m.offset_sec if use_track else 0.0, m.rate if use_track else 1.0,
                      m.pitch_semitones if use_track else 0.0, out_dir=clips)
    if not use_track:
        res["confidence"] = "low"
        res["note"] = "no matching track, so drum hits and other repeating sounds may be listed as effects"
    else:
        res["confidence"] = "high" if res["isolated_audio"] else "medium"
    out["sfx"] = res
    out["library_size"] = len(lib)
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(prog="audio_id")
    sub = ap.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("match")
    m.add_argument("--reference", required=True)
    m.add_argument("--track")
    m.add_argument("--library")
    m.add_argument("--clips")
    m.add_argument("--out", required=True)
    i = sub.add_parser("index")
    i.add_argument("--dir", required=True)
    i.add_argument("--out", required=True)
    a = ap.parse_args(argv)
    if a.cmd == "match":
        doc = match(a.reference, a.track, a.library, a.clips)
        with open(a.out, "w") as f:
            json.dump(doc, f, indent=2)
        t = doc.get("track")
        print(json.dumps({"track_matched": bool(t and t.get("matched")), "sfx_events": len(doc["sfx"]["events"])}))
        return 0
    n = sfx.index_directory(a.dir, a.out)
    print(json.dumps({"indexed": n}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
