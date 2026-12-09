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
- `backend/src/sourcing/`: one `ClipSource` trait, `ClipSourcer::gather`, and the sources `user.rs` (library plus attached files), `moviebox.rs` (search, then highlight windows into the library) and `stock.rs` (Pexels and Pixabay, keys in `PEXELS_API_KEY` and `PIXABAY_API_KEY`).
- Policy: the user's footage first. Chosen sources next. If the pool is below about one clip per five seconds of the reference, licensed stock is added. MovieBox is never added automatically.
- Route: `POST /api/references/{id}/pool` with `{brief, local_files}` lists the pool, per-source counts, license notes, rejected candidates and the shortfall. It does not download stock or MovieBox files.
- Status: implemented. The user library and the parsing of stock responses are tested. The live Pexels, Pixabay and MovieBox calls are not exercised by the tests, and the stock sources need a key.
