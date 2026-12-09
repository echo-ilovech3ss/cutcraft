---
name: Reel Recreate
slash_command: /reel-recreate
description: Legacy. Rebuild a reference reel's cut structure as an editable Premiere Pro timeline filled with your own clips. For rendered edits use /reference-edit.
category: Core Editing
builtin_pipeline: reel-recreate
tags: [reel, premiere, beats, cuts, template]
---

# Reel Recreate Skill

Analyzes a reference reel URL (or local video) and rebuilds its cut structure as an editable multi-track Premiere Pro sequence. Every slot is filled from your own clips. The reference footage is never placed in the sequence, and without your own clips the run stops with an error. For a rendered video that matches the reference, use `/reference-edit`.

## 7-Step Deterministic Rust Pipeline
1. **Download / Ingest** via `yt-dlp` + exact `ffprobe` FPS/dimension extraction.
2. **Audio DSP** via `rustfft` STFT spectral flux → tempo (BPM) + phase-locked beat grid.
3. **Speech & Captions** via local Whisper API (if configured) or offline VAD speech-slot fallback.
4. **Shot & Cut Detection** via adaptive RGB histogram + luma delta analysis on piped frames, generating a 4×4 multi-frame `motion_sheet.jpg` across cut boundaries so vision models can read animations across consecutive frames in one image.
5. **Beat Matching** snaps visual cuts onto musical beats and maps your clips into every slot.
6. **Motion & Effects** injects Premiere Basic Motion (`scale`, `center`, `rotation`) keyframes + Cross Dissolve transitions + V2 high-energy accents.
7. **Export** compiles Premiere Pro FCP7 XML (`.xml`), OpenTimelineIO (`.otio`), ExtendScript (`.jsx`), and timed captions (`.srt`).

## Usage
Paste an Instagram Reel / YouTube Shorts / TikTok URL, attach your own clips to fill the slots, and invoke `/reel-recreate`. The edit uses the reference's music track and sound effects by default. Give it another track with `music_path` or `music_url`, or turn the reference audio off with `allow_reference_audio: false`. The reference footage never goes on a video track.
