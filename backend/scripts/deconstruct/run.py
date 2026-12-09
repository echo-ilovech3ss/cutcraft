"""
python -m deconstruct.run <reference.mp4> --out data/references/<id>/dna.json

Measures a reference reel at its native frame rate and writes Edit DNA v1 plus a baked grade.cube next to it.
Prints one JSON progress line per stage on stderr and the output path on stdout.
"""
from __future__ import annotations

import argparse
import json
import os
import sys

from . import dna


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="Deconstruct a reference reel into Edit DNA")
    ap.add_argument("video")
    ap.add_argument("--out", required=True, help="path of the dna.json to write")
    ap.add_argument("--width", type=int, default=360, help="analysis width in pixels")
    ap.add_argument("--no-ocr", action="store_true")
    ap.add_argument("--no-validate", action="store_true")
    a = ap.parse_args(argv)

    def say(stage: str) -> None:
        print(json.dumps({"stage": stage}), file=sys.stderr, flush=True)

    doc = dna.build(a.video, out_dir=os.path.dirname(os.path.abspath(a.out)), use_ocr=not a.no_ocr, width=a.width, progress=say)
    if not a.no_validate:
        errs = dna.validate(doc)
        if errs:
            print(json.dumps({"error": "schema", "details": errs[:20]}), file=sys.stderr)
            return 2
    dna.write(doc, a.out)
    print(a.out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
