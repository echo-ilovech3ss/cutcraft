---
name: Deconstruct
slash_command: /deconstruct
description: "Measure a reference video at its native frame rate and write its Edit DNA: shots, camera moves, effects, text layers, watermarks, grade."
category: Reference Edits
role: specialist
tags: [reference, edit-dna, analysis]
---

# Deconstruct

Turns a reference video into Edit DNA, a JSON document that describes how it was cut. The measurements come from code. A vision model only labels.

## Contract

- Input: the reference file from the reference slot.
- Output: Edit DNA v1 (`docs/edit-dna.schema.json`):
  - shot boundaries at the reference's native frame rate,
  - per shot: camera move (shake, zoom, pan), speed curve, size, subject, action, emotion,
  - per shot `layer_breakdown`: mandatory ordered, numbered effect stack (`1..N`) covering background & compositing, color grade, camera & motion, typography & strokes, overlays/bursts/tracking, and transitions & beat/SFX anchors (`frame` + `timestamp_ms` + `trigger_sound`),
  - effect events with parameters fitted to the footage across all 28 typed FX (10 classic + 18 viral motion-tracked FX),
  - text layers with timing, position, font class and animation, with handles and watermarks tagged,
  - the grade and the letterbox,
  - an `unmatched` list for anything seen but not explained.

## Agent rules

- Label shots with the vocabulary in the director bible. Say unknown when unsure.
- Enforce the mandatory Layer-by-Layer / Shot-by-Shot Effect Breakdown contract on every shot/beat: never return vague generic summaries like "fast-paced edit with zoom".
- Every numbered layer must cover its category (`background_compositing`, `color_grade`, `camera_motion`, `typography_strokes`, `overlays_bursts_tracking`, `transitions_beat_sfx`), exact `frame` and `timestamp_ms`, and map cleanly to `target: "fx"` (with exact `fx_type`), `target: "layers"` (`layer_kind`), or `target: "unmatched"` (`unmatched_reason`).
- Every `transitions_beat_sfx` layer must carry `beat_sfx_anchor` (`frame`, `timestamp_ms`, `trigger_sound`).
- Tag every watermark, handle, logo and end card as branding. The compiler removes tagged branding.
- Never invent timing. Report a time only when it is in the measured data.
- Put anything you cannot fit to a known effect in `unmatched`. Do not drop it and do not guess.

## Implementation

- Measurements: `backend/scripts/deconstruct/` (cuts, camera fits, effect fits, overlays and OCR, grade, `breakdown.py`). Run `python backend/scripts/deconstruct_reference.py <video> --out <dna.json>`.
- Semantic labels and layer-by-layer breakdown: VLM pass (`analyze_reference_breakdown` in `backend/src/agent/runtime.rs`), validated by `backend/src/dna/breakdown.rs` and `backend/scripts/deconstruct/breakdown.py` and mapped into `shots[].layer_breakdown`, `events`, and `unmatched`.
- Schema and Rust types: `docs/edit-dna.schema.json`, `backend/src/dna/`. Documentation: `docs/edit-dna.md`.
- The reference card calls this automatically. `GET /api/references/{id}/dna` returns the document and `GET /api/references/{id}/grade.cube` the baked LUT.
- Handles read from the reference's pixels are added to the originality guard. `visual_originality.py` checks the rendered output against the reference frames.
