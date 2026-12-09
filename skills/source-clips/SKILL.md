---
name: Source Clips
slash_command: /source-clips
description: "Gather footage for the edit from the user's library, MovieBox or stock sites."
category: Reference Edits
role: specialist
tags: [footage, moviebox, stock, library]
---

# Source Clips

Builds the pool of footage that the casting step draws from.

## Contract

- Input: the brief's footage choice and the genre or subject of the reference.
- Output: a pool of candidate clips with source, duration, thumbnail and a semantic label.
- Sources, behind one interface:
  - the user's library and uploads,
  - MovieBox: genre, then shelves and titles, then Highlights,
  - stock: Pexels and Pixabay.

## Agent rules

- Prefer what the user attached. Reach for other sources only when the user chose them or the pool is too small.
- Never include the reference in the pool. The guard rejects it, so do not try.
- Report the pool size and the sources used. Do not claim variety that is not there.
- Respect each source's license notes. Put them in the export notes.

## Implementation

- `backend/src/library.rs` (inbox), `backend/src/moviebox/` (catalogue and Highlights), `backend/src/pipeline/clip_miner.rs` (hero moments).
- Status: library and MovieBox work today. The shared interface and stock sources are the sourcing phase.
