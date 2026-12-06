---
name: AI First-Person POV Story
slash_command: /ai-pov-story
description: Assemble immersive 9:16 AI historical, mythology, and sci-fi first-person POV edits with seamless plate dissolves, ambient pacing, slow push-ins, and narration captions.
category: Viral Niches
builtin_pipeline: ai-pov-story
tags: [ai-pov, storytelling, mythology, sci-fi, history, dissolves, captions, premiere]
---

# AI First-Person POV Story Skill

Compiles AI-generated historical, mythology, or sci-fi first-person POV video plates and narration into a seamless, hypnotic **9:16 (`1080×1920 @ 60fps`)** immersive short film.

## Pipeline & Immersive Pacing
1. **Atmospheric Plate Indexing (`clip_miner`)** evaluates every AI-generated clip or long render pack in pure Rust, prioritizing smooth, high-salience, low-jitter windows (`dark_cinematic`, `moody_contrast`) and rejecting dead/artifact frames.
2. **Seamless First-Person Flow**:
   - **Act 1 — World Immersion (`1.9s–2.6s` plates)**: Continuous slow forward push-ins (`+9%` creeping scale) stitched with extended `Cross Dissolve` transitions (`0.44s`) so every scene breathes into the next.
   - **Act 2 — Story Climax (`1.35s–2.10s` plates)**: Gradually tightened pacing with gentle `+6%` atmospheric swells aligned to narration beats and ambient swells (no jarring hyper-cuts).
   - **Act 3 — Lingering Epilogue (`2.6s` hold)**: Smooth pull-back settle with `ae_fx=atmospheric_glow,push_in` polish.
3. **Narration Captions & Audio**: Syncs voiceover/ambient soundscape on `A1` with crisp narration `.srt` captions and subtle scene-change markers.
4. **Editable NLE Deliverables**: Auto-scales any 16:9 or 9:16 AI video generations into crisp `1080×1920 @ 60fps` Premiere Pro XML (`.xml`), OpenTimelineIO (`.otio`), and ExtendScript (`.jsx`).

## Usage
Attach your AI-generated POV video plates (Runway, Kling, Sora, Veo, Midjourney video) plus narration/ambient audio, then invoke `/ai-pov-story`.
