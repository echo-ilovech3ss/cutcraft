---
name: pro-video-edit
description: Edit any raw video like a pro editor — auto-trim silence, add punch-in/smooth/Ken Burns/shake zooms, kinetic text animations (slam, slide, pop badge, typewriter, rolling stat counter), word-synced captions, B-roll/image overlays, and background music.
---

# Pro Video Edit

Turns any raw talking-head or vertical clip into a retention-edited short (1080x1920, 30 fps) with one JSON spec.

## Workflow

1. **Transcribe & find word timestamps** (works with `GROQ_API_KEY` or 100% locally via `kit/words.py`):
   ```bash
   python kit/reel.py words <video> [--start S] [--end E]
   ```
2. **Check a frame** with the Instagram safe-zone ruler so zooms and text never cover the speaker's eyes or fall under the UI:
   ```bash
   python kit/reel.py frame <video> 1.5 frame.jpg
   ```
3. **Write `<name>.pro-edit.json`** next to the clip.
4. **Render** with `skills/pro-video-edit/build.py`:
   ```bash
   python skills/pro-video-edit/build.py <name>.pro-edit.json
   ```
5. **Inspect the safe-zone contact sheet** (`<name>.pro-edit.sheet.jpg`) and tweak any timing or y-offset before delivering.

## Spec Reference

Every time field (`at`) accepts either **seconds** (`2.4`) or a **spoken word anchor** (`"secret"`, `"secret#2"`, `"secret+0.25"`).

```json
{
  "video": "raw_clip.mp4",
  "start": 0,
  "end": 32,
  "trim_silence": true,
  "silence_db": -32.0,
  "min_silence": 0.45,
  "zoom_origin": [540, 760],
  "captions": "bold_yellow",
  "caption_top": 1320,
  "keys": ["secret", "three", "never"],
  "zooms": [
    {"at": "secret", "dur": 1.6, "scale": 1.26, "style": "punch"},
    {"at": "three", "dur": 2.4, "scale": 1.22, "style": "smooth"},
    {"at": "never", "dur": 0.4, "scale": 1.18, "style": "shake"}
  ],
  "texts": [
    {"at": 0.2, "dur": 2.0, "text": "STOP DOING THIS", "style": "slam", "top": 280, "color": "#FFE14D"},
    {"at": "three", "dur": 2.2, "text": "3x Higher Retention", "style": "pop", "top": 340, "color": "#111111", "bg": "#FFE14D"},
    {"at": "never", "dur": 2.0, "to": 300, "suffix": "%", "style": "stat", "top": 320, "color": "#4ADE80"}
  ],
  "overlays": [
    {"at": "secret+0.2", "dur": 2.4, "image": "proof.png", "anim": "pop", "width": 780, "top": 270}
  ],
  "music": "bgm.mp3",
  "music_vol": 0.14
}
```

### Options
- **`captions`**: `"bold_yellow"` (Hormozi uppercase + yellow keywords), `"karaoke"` (pill bar with word sweep), `"tiktok_pop"`, `"minimal"`, or `"none"`.
- **`zooms[].style`**: `"punch"` (instant jump-cut zoom), `"smooth"` (eased zoom in & out), `"ken_burns"` (slow continuous drift with optional `dx`/`dy`), `"shake"` (impact micro-shake).
- **`texts[].style`**: `"slam"`, `"slide_up"`, `"pop"`, `"typewriter"`, `"stat"` (rolling counter from `0` to `to` with optional `prefix`/`suffix`).
- **`overlays[].anim`**: `"pop"`, `"slide_left"`, `"slide_right"`, `"fullscreen"`.

## Specialized Companion Skills
For dedicated formats, you can also invoke:
- `/trial-reels` — 3 distinct visual hooks from 1 clip
- `/behind-the-person` — speaker cutout in front of charts/screenshots
- `/explainer` — speaker bottom + top visual panel
- `/split-screen` — half-and-half step tutorial
- `/ranking-list` — S-to-F tier list on chest
- `/storytelling` — 3 image cards + title over continuous take
- `/shape-shift`, `/picture-stack`, `/scene-switch`, `/visual-notes`, `/orbit-reel` — photographic motion templates
