---
name: Verify
slash_command: /verify
description: "Deconstruct the finished edit, compare it to the reference DNA and report where it differs."
category: Reference Edits
role: specialist
tags: [verification, fidelity, qa]
---

# Verify

Closes the loop. The same measurements that built the DNA are run on the render, and the two are compared.

## Contract

- Input: the rendered video and the reference Edit DNA.
- Output: a fidelity report with cut time error, effect event hits and misses, text timing, grade distance and loudness error, plus an originality check on the frames.
- The loop adjusts compile parameters, not the model's opinion. It stops when the gaps are inside tolerance or after a fixed number of passes.

## Agent rules

- Report numbers and the list of misses. Do not call an edit faithful without a passing report.
- Say what was not verified.
- Any frame that matches the reference by perceptual hash is a failure, whatever else passes.

## Implementation

- `backend/src/dna/fidelity.rs`: `compare` scores two Edit DNA documents (cuts, per-kind event F1 with a 2-frame window, strength ratios, grade, text, branding). `run_loop` renders, measures, compares and corrects effect strengths, up to three renders, and keeps the best round. `backend/src/dna/stage.rs` is the real stage: the seamless engine renders, `deconstruct_reference.py` measures the render, and `visual_originality.py` checks its frames against the reference's hashes.
- The loop changes one number per effect kind, a gain on the strength, clamped to 0.5x to 2x per round and kept inside the parameter ranges. A kind fails on bias (the median ratio of reference to output), never on the scatter of single events. Cut times come from casting and clips, so they are reported and never "corrected". A letterbox is not corrected when the output has a watermark, because the watermark hides the bar height from the measurement.
- The grade is compared only when both fits have more than low confidence. A grade is read off the picture by matching frame statistics against neutral content, so it is not readable on every footage. When it is skipped the summary says "Note: grade was not compared".
- Details, thresholds and limits: `docs/fidelity.md`.
- Slate test: the DNA rendered onto numbered gray slates and diffed against a test reference (`backend/scripts/tests/test_deconstruct_slate.py`). End to end: `cargo test -- --ignored --nocapture compile_render_and_verify`.
