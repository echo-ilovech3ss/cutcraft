---
name: Reference Edit
slash_command: /reference-edit
description: "Match a reference video's edit (cuts, camera moves, effects, text style, sound) on your own footage. Never reuses the reference footage or its creator's branding."
category: Reference Edits
builtin_pipeline: "reference-edit"
role: conductor
specialists: [deconstruct, audio-id, brief, source-clips, cast-compile, verify]
tags: [reference, edit-dna, conductor]
---

# Reference Edit

The one skill a user runs to copy the craft of an edit they like. It owns the order of the work and hands each stage to a specialist skill. It does no analysis or rendering itself.

## Flow

1. **deconstruct** measures the reference and writes its Edit DNA.
2. **audio-id** identifies the reference music, splits stems and finds the sound effects.
3. **brief** asks the user at most 3 questions that the reference does not already answer.
4. **source-clips** gathers footage from the user's library, MovieBox or stock.
5. **cast-compile** places clips into the DNA's slots and compiles the timeline for the renderer.
6. **verify** deconstructs the render, compares it to the reference DNA and reports the gaps.

## Contract

- Input: a reference (link or file from the reference slot), plus optional user clips, music choice and text.
- Output: a rendered 9:16 edit, Premiere, After Effects and OTIO exports, and a fidelity report.
- The reference footage never appears in the output. The originality guard rejects it in the compiler and again in the renderer.

## Agent rules

- Run the specialists in order. Do not skip `verify`.
- Require `deconstruct` to deliver a complete, validated Layer-by-Layer / Shot-by-Shot Effect Breakdown (`shots[].layer_breakdown` + typed `events` + `unmatched`) for every shot/beat. Reject any vague summary and require re-breakdown before compiling.
- Ask nothing the reference already answers. Ask only through the `brief` skill.
- Hand each specialist structured data, never prose. Each specialist returns JSON.
- When a specialist fails, say which one failed and what the user can do. Do not substitute a generic edit.
- Treat the originality rules in the director bible as hard limits.

## Implementation

- Pipeline entry: `run_reference_edit` in `backend/src/skills/runner.rs`.
- The reference slot and DNA preview: `backend/src/reference.rs`, `frontend/src/components/ReferenceSlot.tsx`.
- Guard: `backend/src/pipeline/originality.rs` and `backend/scripts/originality_gate.py`.
- Today the conductor checks the reference and the guard, takes the reference length as the edit length, and runs the seamless edit pipeline in the style the user picks. The reference's cuts and effects are applied once `deconstruct` and `cast-compile` land.
