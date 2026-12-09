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

- Reuses the `deconstruct` measurements on the render. Frame hashing reuses the dHash used by `backend/scripts/hero_gate.py`.
- Slate test: the DNA rendered onto numbered gray slates and diffed against a test reference.
- Status: planned, after the compiler is deterministic.
