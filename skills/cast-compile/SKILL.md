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

- Input: Edit DNA, the brief, the clip pool, the music choice.
- Output: a timeline with fx events, speed curves, text layers, the look and parameterized transitions, then the render and the exports.
- Casting rule: each slot gets the clip that best fits its size, subject, motion direction and duration. A clip is used once.

## Agent rules

- Do not choose clips by feel when the scores disagree. Report the score and the slot.
- If no clip fits a slot, say so and name the slot. Do not stretch a poor match.
- Remove tagged branding from the DNA. Add the user's brand layer last, after all effects.
- Never write timing or effect numbers. The compiler derives them from the DNA.

## Implementation

- Today: `backend/src/pipeline/edit_planner.rs`, `edit_grammar.rs` and `assembler.rs`, rendered by `backend/scripts/seamless_engine.py` and `beat_fx.py`.
- Later: Hungarian casting and `dna::compile` in `backend/src/dna/`.
- The renderer is the seamless engine only. `vfx_compositor.py` is retired.
