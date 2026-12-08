# CutCraft — Rust Agentic Video Editor for Adobe Premiere Pro

A local-first, **pure-Rust** video editing engine & web studio built so **cheap / small local LLMs** (like **Qwen 4 35B A3B**, `gpt-oss-120b`, Ollama, LM Studio) can recreate viral reels and assemble multi-track **Adobe Premiere Pro** timelines — with a **drop-in `SKILL.md` plugin system** so your own creator workflows (like Roblox / `craftee_flims` animation pipelines) plug right in.

## Why small local models work here
Small MoE models fail when asked to guess frame numbers or write raw Premiere XML. CutCraft keeps the LLM as a **thin JSON planner (<600 tokens)** while a deterministic **Rust DSP + CV engine** handles all heavy lifting:

- **Audio DSP (Pure Rust + `rustfft`)**: STFT spectral flux onset detection, autocorrelation BPM estimation, phase-locked beat grid, and adaptive RMS dB silence/speech VAD.
- **Video CV (Pure Rust on piped `ffmpeg` RGB frames)**: Adaptive histogram + pixel-delta scene cut detection, letterbox framing detection, and motion-energy classification (`static`, `zoom_in`, `pan`, `high_energy`).
- **Strict Timeline IR → Native Compilers**:
  - **Premiere Pro FCP7 XML (`.xml` / XMEML v4)**: exact `pproTicksIn`/`pproTicksOut` (`254,016,000,000` ticks/sec), deduplicated `<file>` refs, Basic Motion keyframes (`scale`, `center`, `rotation`), transitions, and beat/shot markers.
  - **1-Click Premiere Pro 2025/2026 UXP Bridge**: live WebSocket (`ws://127.0.0.1:8420/ws/premiere`) to the included [`premiere-uxp-plugin/`](premiere-uxp-plugin/README.md).
  - **OpenTimelineIO (`.otio`)**, **ExtendScript (`.jsx`)**, and **SubRip Captions (`.srt`)**.
- **Zero-LLM Offline Fallback**: if Ollama / LM Studio / OpenRouter isn't running, CutCraft seamlessly executes skills deterministically in Rust with $0 API cost.

---

## Built-in & Drop-In Skills (`skills/`)
| Slash Command | What it does |
|---|---|
| `/reel-recreate` | 7-step pipeline: `yt-dlp` download → Rust FFT beat detection → speech/VAD captions → RGB shot cuts → beat-snapped B-roll swap → Basic Motion keyframes → Premiere XML/UXP export |
| `/smart-clean` | Strips dead air/silences via adaptive VAD + alternating `100%/107%` jump-cut punch-ins |
| `/auto-captions` | Extracts word-level captions via Whisper API (or offline VAD fallback) → `.srt` + `.xml` |
| `/match-cut` | Scores motion energy across attached clips and builds an escalating match-cut sequence |
| `/craftee-flims` | Polyglot Python drop-in template showing how a Roblox 3D city animation skill compiles straight into Premiere Pro |

### Plugging in your own laptop skills (zero code changes)
1. Click **+ Link Skill Folder** in the CutCraft sidebar (or add the folder path to `extra_skill_dirs` in Settings).
2. Any folder containing a `SKILL.md` (standard YAML frontmatter) auto-registers as a `/slash-command`.
3. Optionally include a `handler.py`, `handler.ts`, `handler.js`, or `handler.ps1` that reads job JSON from `stdin` and prints a `TimelineIR` JSON to `stdout` — CutCraft automatically compiles it to Premiere XML, OTIO, SRT, JSX, and UXP live import.

---

## Quick Start (Windows)

### Prerequisites
- [Rust](https://rustup.rs/) (`cargo`), [Bun](https://bun.sh/) (or Node.js)
- `ffmpeg`, `ffprobe`, `yt-dlp` on `PATH`
- Optional: Ollama / LM Studio running **Qwen 4 35B A3B** (or OpenRouter API key for `gpt-oss-120b`)

### Launch
```powershell
.\scripts\start.ps1
```
Opens **http://127.0.0.1:8420** (serves both the Rust API and built React UI).

For dev mode with Vite HMR:
```powershell
.\scripts\start.ps1 -Dev
```

---

## Seamless Edits (any footage × any style)

Pick a style in the studio (or use a slash command) and CutCraft builds a finished, beat-synced 9:16 60fps short:

| Style | Slash | Feel |
|---|---|---|
| Velocity | `/velocity` | slow-mo ramps on the hit, whip blur, drop flash & shake |
| Smooth transitions | `/smooth` | travel-reel zoom / spin / slide transitions on the beat |
| Cinematic | `/cinematic` | slow build, light-leak dissolves, then hard hits |
| Hype / Sports | `/hype` | every-beat punches, RGB-split glitches, strobes |
| Aesthetic | `/aesthetic` | glow dissolves, halation, film grain, drifting shots |
| AMV | `/amv` | impact frames, flash cuts, chroma hits |
| Horror | (via `/edit` + style) | crushed blacks, dips, glitches, stings |
| Meme / Brainrot | `/meme-edit` | zoom punches, shake, giant captions |
| Story / POV | `/story-edit` | caption-led, phrase-length cuts, push-ins |

**Why it feels seamless** (`backend/scripts/seamless_engine.py` + `backend/src/pipeline/edit_planner.rs`):
- **Drop-anchored beat grid** — the song's real drop is found from its sub-bass/loudness envelope, the song window is chosen so the drop lands at the style's sweet spot, and cuts are counted outward *from the drop*, so the biggest hit always lands on a cut. Shot lengths adapt to tempo (1/2/4/8 beats).
- **Velocity-matched transitions** — the outgoing shot accelerates into the cut, the incoming one decelerates out of it; the seam happens at peak speed under true supersampled motion blur.
- **Auto-reframe** — burned-in letterbox bars are detected and removed, then 16:9 is cropped to 9:16 around faces (Haar) or saliency.
- **One look** — every clip is exposure-matched before the style grade, so mixed sources read as one piece.
- **60fps optical flow** — 24/30fps footage and slow-mo are interpolated with DIS optical flow.
- **Sound design** — riser into the drop, sub hit on it, whooshes aligned by their *peak* to the cut.
- Preview renders at 720p60; **Render 1080p** re-renders the same plan at full quality. Premiere XML / AE / OTIO / SRT exports carry the same cuts, transitions, drop/beat markers and SFX track.

Options (`ChatRunRequest.options`): `style`, `music_url`, `duration_sec`, `captions` (`"hook | line 2"`), `quality` (`preview`/`final`).

## Edit-channel mode (character edits like the big anime/film/TV edit channels)

`/edit-velocity`, `/edit-badass`, `/edit-emotional`, `/edit-flow` (styles `edit_*`). See [`docs/edit-channel-dna.md`](docs/edit-channel-dna.md).

1. **Show brief** (`show_brief.rs`): title and episode, Wikipedia synopsis (cached), cast from the subtitles, focus character, defining lines, no-dialogue action stretches.
2. **Perception only** (`runtime::perceive_for_edit`): the Director watches a labelled proxy reel with audio (Gemini via `agy` / Gemini API video) and tags each shot's kind, intensity, focus character, and credits/text rejects, plus the hook line, climax and outro. The result is validated in Rust.
3. **Grammar** (`edit_grammar.rs` + `docs/edit-channel-dna.json`): HOOK → BUILD → DROP → MAIN → OUTRO, with the song's drop one beat after the hook line, beat-locked cuts, velocity-ramp knots per shot and a per-beat `fx.events` timeline.
4. **Render** (`beat_fx.py` inside `seamless_engine.py`): shake and zoom punches with motion blur, flashes, ink impact frames, RGB split, flicker, glow, film burn, letterbox, section grades, kinetic name title, optical-flow slow motion, and frame-blended blur at speed.

Options: `focus_character`, `duration_sec`, `music_url`, `hook: false`, `perception: false`, `web_lookup: false`, `quality`.

## MovieBox as an edit source (built in)

Click **MovieBox** in the Inbox (or **Browse MovieBox** on the start screen) to search the MovieBox catalogue without leaving CutCraft:

1. Search or browse the shelves (Trending, Hollywood, Anime, K-Drama…), then open a title.
2. Pick the audio (Original / dubs) and, for series, the season and episode.
3. Choose how much to grab:
   - **Highlights** (default) samples 6–24 twelve-second moments across the whole title, skipping intros and credits, and stitches them into one source. A 2-hour movie becomes a few minutes of footage the miner can cut from, instead of a multi-GB download.
   - **Clip** grabs one exact range (start time + length).
   - **Full** grabs the whole file.
4. Pick a quality (Auto = best MP4 at or below 1080p) and a subtitle language. Subtitles are re-timed to the grabbed footage and feed hook captions.
5. Click **Add to edit**. The grab shows progress in the Inbox and auto-attaches to your next edit when it's ready.

The signed MovieBox mobile-API client lives in `backend/src/moviebox/`, vendored from [MovieBox-TUI](https://github.com/mesamirh/MovieBox-TUI) (MIT OR Apache-2.0). To find playable files it tries, in order: subject detectors, `play-info/v2` (signed DASH), the legacy resource list, and `resource/v2`, falling back to `resource-position` to recover entries the API hides behind its "update the app" placeholder clip. Highlight and clip grabs are re-encoded to H.264 so cuts land on clean frames; stream-copying open-GOP HEVC leaves broken frames at every join.

API:

| Endpoint | |
|---|---|
| `GET /api/moviebox/home` | shelves of titles |
| `GET /api/moviebox/search?q=` | movies + series |
| `GET /api/moviebox/title/{id}` | description, seasons/episodes, dubs |
| `GET /api/moviebox/streams?id=&season=&episode=` | playable files + subtitles |
| `POST /api/moviebox/use` | `{id, season, episode, title, mode: "highlights"\|"range"\|"full", clips?, start_sec?, duration_sec?, stream_url?, subtitle_lang?}`, queues the grab into the Inbox |

If MovieBox starts answering 403 on every host, it is rate-limiting your IP. Wait a few minutes.

### Generic ingest

Anything else can feed the Inbox through `POST /api/ingest/stream`:

```json
{ "url": "https://…/master.m3u8", "headers": [["Referer", "…"]], "subtitle_url": "…",
  "title": "Show", "season": 1, "episode": 3, "start_sec": 600, "duration_sec": 120,
  "segments": [[600, 12], [1500, 12]], "reencode": true }
```

It downloads with the stream's headers (ffmpeg stream-copy → transcode → yt-dlp fallbacks), saves subtitles as a sidecar, makes a thumbnail, and auto-attaches the clip to your next edit. Other endpoints: `GET /api/library`, `DELETE /api/library/{id}`, `GET /api/styles`, `POST /api/jobs/{id}/render-final`.

### Adobe Premiere Pro 2025/2026 Live Import
Load [`premiere-uxp-plugin/`](premiere-uxp-plugin/README.md) in **Adobe UXP Developer Tool** — the panel auto-connects to `ws://127.0.0.1:8420/ws/premiere` for 1-click **Send to Premiere Pro**. Or simply drag-and-drop any downloaded `.xml` + `.srt` directly into Premiere Pro (`File → Import`).
