---
name: Character Velocity Edit (Channel)
slash_command: /edit-velocity
description: "Edit-channel velocity character edit: show brief, the character's defining line as the hook, flicker build, flash and impact drop, beat-locked velocity ramps with shakes and RGB hits, twixtor outro."
category: Edit Channels
builtin_pipeline: "edit:edit_velocity"
tags: [channel, velocity, phonk, character, anime, tv]
---

# Character Velocity Edit (Channel)

Runs CutCraft's **edit-channel grammar** (`docs/edit-channel-dna.md`):

1. **Show understanding**: parses the title and episode, looks up the synopsis, extracts the cast from the subtitles, picks the focus character, and shortlists their defining lines.
2. **Perception**: the Director (Gemini via `agy` watches a labelled proxy reel with audio) tags every hero shot (fight, transformation, emotional peak and others) with its intensity and whether the focus character is on screen. It never picks cuts or effects.
3. **Grammar**: deterministic HOOK → BUILD → DROP → MAIN → OUTRO. The song's real drop lands one beat after the hook line, cuts lock to the beat grid, each shot gets velocity-ramp knots, and a per-beat effect timeline handles shake, zoom punch, flash, impact frames, RGB split, flicker, glow, film burn and the name title.
4. **Render**: `seamless_engine.py` + `beat_fx.py` at 60fps, with optical-flow slow motion, frame-blended motion blur at speed, per-shot face reframing and section grades.

## Options
- `focus_character`: force the character the edit is about
- `duration_sec`: target length
- `music_url`: your own track (otherwise a non-reference built-in bed matching the archetype)
- `hook`: `false` to skip the spoken hook
- `perception`: `false` to skip the model and use CV features only
- `web_lookup`: `false` to skip the synopsis lookup
- `quality`: `preview` | `final`
