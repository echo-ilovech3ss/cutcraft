---
name: Movie & TV Edit
slash_command: /movie-edit
description: Turn raw movie/TV clips (e.g. HBO Lanterns, DC/Marvel, Cinema) + trending audio into a 9:16 60fps velocity edit with Premiere XML, After Effects Bezier speed ramps, and SFX.
category: Viral Niches
builtin_pipeline: movie-edit
tags: [movie-edit, lanterns, cinema, velocity, speed-ramp, after-effects, premiere, sfx]
---

# Movie & TV Edit Skill

Transforms raw long-form movie episodes, trailers, or clip packs plus trending audio into a viral **9:16 (`1080×1920 @ 60fps`)** cinematic edit—using **zero LLM tokens** to scan raw footage.

## Zero-Token Mining + Director Pipeline
1. **Pure-Rust Clip Mining (`clip_miner`)** streams `96×54 @ 4fps` RGB frames + `8kHz` audio RMS via `ffmpeg` to extract the top 12–24 highest-drama hero moments (`dark_cinematic`, `moody_contrast`, `bright_action`, center-third salience, flash peaks) with full-timeline diversity.
2. **Ultra-Compact Shot Sheet (<350 tokens)** feeds a pipe-delimited `ClipSheet` to `gemini-4-hydrogen-high` (or any configured model) to select cut order, tension buildup shots, beat-drop velocity hits, and climax hero outro.
3. **Audio Beat & Drop Sync** detects BPM, strong onsets, and the primary beat drop, locking Act 1 buildup (`1.4s–2.1s` creeping zooms) → `Dip to Black` → Act 2 rapid `0.45s–0.90s` beat-drop punch-ins & `speed_ramp` velocity hits → Act 3 hero outro.
4. **Smart 9:16 Framing** auto cover-scales 16:9 (`178%` on 1080p) and `2.39:1` cinemascope footage cleanly with zero black bars.
5. **Multi-App Export** compiles Premiere Pro FCP7 XML (`.xml`), OpenTimelineIO (`.otio`), After Effects ExtendScript (`.jsx`) with Bezier Time-Remap velocity ramps & flash/chroma glow markers, plus riser/impact SFX cues.

## Usage
Attach one or more raw movie/TV episodes or scene packs plus an optional trending audio track/reel URL, then run `/movie-edit` (e.g., `/movie-edit Make an 18s dark HBO Lanterns edit hitting hard on the drop`).
