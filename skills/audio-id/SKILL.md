---
name: Audio ID
slash_command: /audio-id
description: "Find the reference's music track and sound effects so the edit sounds the same."
category: Reference Edits
role: specialist
tags: [reference, audio, music, sfx]
---

# Audio ID

Works out what the reference sounds like so the edit can use the same sound. The default is the same music track, from the same section, and the same sound effects.

## Contract

- Input: the reference reel and the facts its page lists (track and artist).
- Output (`ReferenceAudio`, stored at `data/references/<id>/audio/reference_audio.json`):
  - the track candidates, how each was found and why a candidate was rejected,
  - the full track, when one matched, and where in it the reel starts (`offset_sec`), how fast it plays (`rate`) and how far the pitch moved,
  - each sound effect: its time, the library file it matches and the match score, its level, and for an effect with no library match the clip cut out of the reel,
  - the loudness of the reel and how loud the music sits against the full track.
- `AudioPlan::build` turns that into the soundtrack and effect list for the edit.

## Agent rules

- Use the reference's own sound by default. Do not ask the user to pick a soundtrack. Tell them which track the edit uses.
- Change the track or the effects only when the user asks, links another track or attaches a music file.
- Identify the music from the metadata the platform lists. An audio fingerprint service (AcoustID) runs only when the user set `CUTCRAFT_ACOUSTID_KEY`, because it sends a hash of the reel's audio to a third party.
- A downloaded track is accepted only when the reel's chroma matches a section of it (a score and a margin against every other section). A wrong search result is rejected and the next result is tried.
- When no full track matches, the reel's own audio is the soundtrack and no effects are added on top, because they are already in it.
- Never present a guess as an identified track.
- Take effects from the library first, then the clip cut from the reel, then the closest library file.

## Implementation

- `backend/scripts/audio_id/`: `align.py` finds the section and speed, `sfx.py` removes the aligned music from the reel and matches what is left against `assets/sfx/library.json`, `run.py` is the command line (`audio_id_cli.py match` and `index`).
- `backend/src/pipeline/audio_id.rs`: track providers, the yt-dlp fetcher, `resolve_reference_audio`, `AudioPlan`.
- Route: `GET /api/references/{id}/audio`.
- Method and measured accuracy: `docs/audio-id.md`.
- Status: implemented. The edit compiler consumes `AudioPlan` in the Timeline IR v2 phase.
