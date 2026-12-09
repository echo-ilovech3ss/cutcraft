---
name: Audio ID
slash_command: /audio-id
description: "Identify the reference music, split stems, find the sound effects and measure the mix."
category: Reference Edits
role: specialist
tags: [reference, audio, music, sfx]
---

# Audio ID

Works out what the reference sounds like so the edit can sound the same without copying it.

## Contract

- Input: the reference audio.
- Output:
  - music candidates (title, artist, confidence, how it was found),
  - stem split (music, voice, effects),
  - sound effect events matched to `assets/sfx/library.json`, each with a time, a library id and a match score,
  - mix measurements: integrated loudness, music ducking under voice.

## Agent rules

- Identify music from metadata first, then from the audio fingerprint. Report confidence honestly.
- Never present a guess as an identified track.
- Offer the user three choices for the soundtrack: the reference track, a trending sound, or similar music. The user decides.
- Match effects to the real library before synthesizing anything.

## Implementation

- `backend/src/pipeline/audio_id.rs`, `backend/scripts/deconstruct/audio_split.py` (Demucs, yt-dlp metadata, fingerprint, CLAP or envelope matching).
- Library: `assets/sfx/library.json` with synthesized fallbacks in `backend/src/pipeline/sfx.rs`.
- Status: planned. Today the engine picks a bed from `assets/beats/catalog.json`.
