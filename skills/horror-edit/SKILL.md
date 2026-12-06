---
name: Horror & Analog Edit
slash_command: /horror-edit
description: Craft high-tension cinema & analog horror 9:16 edits with shadow-priority clip mining, eerie buildup, horror sting SFX, and AE shake/grain/flash adjustment layers.
category: Viral Niches
builtin_pipeline: horror-edit
tags: [horror-edit, analog-horror, cinema, sfx, shake, grain, after-effects, premiere]
---

# Horror & Analog Edit Skill

Builds spine-chilling vertical **9:16 (`1080×1920 @ 60fps`)** cinema and analog horror edits engineered for dread buildup and maximum scare-drop retention.

## Pipeline & Editorial Grammar
1. **Shadow-Priority Clip Mining (`clip_miner`)** scans raw horror footage locally at zero LLM token cost, boosting `horror_shadow` (low luma + eerie silhouette contrast), `dark_cinematic` frames, and sudden `FLASH` scare spikes.
2. **Dread Pacing Architecture**:
   - **Act 1 — Slow Tension Buildup (`1.6s–2.3s` cuts)**: Unsettling creeping zoom-ins (`+8%`) holding on dark corridors, silhouettes, and center-framed faces.
   - **Pre-Drop Blackout**: Hard `Dip to Black` beat pause right before the scare/bass drop.
   - **Act 2 — Scare Drop (`0.45s–0.85s` hits)**: Violent punch-in cuts (`+16%` snap decay), `WhipFlash` jumps, and `speed_ramp` jitter hits synced to strong audio transients.
   - **Act 3 — Lingering Outro**: Slow cold pull-back into `Dip to Black`.
3. **SFX & After Effects Layering**: Tags clips with `ae_fx=shake,grain,flash,vignette` so the After Effects `.jsx` generator builds a dedicated Adjustment Layer (camera shake, film grain, exposure flash spikes, heavy vignette) alongside horror riser/sting/sub-drop SFX markers.
4. **Full NLE Export**: Outputs editable Premiere Pro XML (`.xml`), `.otio`, `.jsx`, and `.srt`.

## Usage
Attach horror film scenes, analog/found-footage clips, and a creepy ambient or bass-drop audio track, then invoke `/horror-edit`.
