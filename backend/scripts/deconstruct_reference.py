"""
Entry point for the deconstructor: python3 deconstruct_reference.py <reference.mp4> --out <dna.json>

Puts this directory on sys.path so the `deconstruct` package and `grade_ops` import the same way
under `python3 -I` as they do under pytest.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from deconstruct.run import main  # noqa: E402

if __name__ == "__main__":
    raise SystemExit(main())
