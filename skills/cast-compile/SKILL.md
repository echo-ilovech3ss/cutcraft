---
name: Cast and Compile
slash_command: /cast-compile
description: "Place the user's clips into the reference's slots and compile one timeline for the renderer."
category: Reference Edits
role: specialist
tags: [casting, timeline, compile]
---

# Cast and Compile

Turns Edit DNA plus a clip pool into a timeline.

## Contract

- Input: Edit DNA (with measured `events`, `text_layers`, `grade`, and `shots[].layer_breakdown`), the brief, the clip pool, the music choice.
- Output: a timeline with typed `fx` events (all 10 classic + 18 viral motion-tracked FX), speed curves, text layers, the look and parameterized transitions, then the render and the exports.
- Casting rule: each slot gets the clip that best fits its size, subject, motion direction and duration. A clip is used once.

## Agent rules

- Do not choose clips by feel when the scores disagree. Report the score and the slot.
- If no clip fits a slot, say so and name the slot. Do not stretch a poor match.
- Preserve every mapped effect from the shot-by-shot layer breakdown (`events`) and surface any `unmatched` layers in the report without dropping them silently.
- Remove tagged branding from the DNA. Add the user's brand layer last, after all effects.
- Never write timing or effect numbers. The compiler derives them from the DNA.

## Implementation

- Orchestration: `backend/src/dna/pipeline.rs` runs ingest, casting, soundtrack, compile, the originality check and the fidelity loop. `backend/src/skills/runner.rs` (`run_dna_edit`) calls it for a reference with Edit DNA and reports each step on the job card. A reference without DNA keeps the older length-only edit and the job summary says so.
- Casting: `backend/src/cast/`. `hungarian.rs` solves the assignment (checked against brute force). `mod.rs` scores each window against each slot on length (feasibility, down to half speed), shot size, camera motion, subject, action, emotion and quality, then fills slots so the total score is highest. A window is used once, windows of one file that overlap are not both used, and neighbouring slots avoid one source when scores are close. A slot with no window scoring 0.40 or more stays empty and is reported with its best score. `cast/windows.rs` turns the clip miner's candidates into casting windows.
- Labels that perception could not read count as neutral (0.5), so a known good match beats an unknown one.
- Compile: `backend/src/dna/compile.rs` is deterministic and covered by a golden fixture. The timeline carries `TimelineIR` v2 (`backend/src/dna/ir.rs`). See `docs/compile.md`.
- Soundtrack: `backend/src/dna/soundtrack.rs` mixes the audio plan into one WAV.
- Watermark: `data/brand.json` or an `@handle` from the chat, drawn last by `backend/scripts/overlay_layers.py`.
- The renderer is the seamless engine only (`seamless_engine.py`, `beat_fx.py`). `vfx_compositor.py` is retired.
