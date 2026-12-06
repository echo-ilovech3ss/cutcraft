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

### Adobe Premiere Pro 2025/2026 Live Import
Load [`premiere-uxp-plugin/`](premiere-uxp-plugin/README.md) in **Adobe UXP Developer Tool** — the panel auto-connects to `ws://127.0.0.1:8420/ws/premiere` for 1-click **Send to Premiere Pro**. Or simply drag-and-drop any downloaded `.xml` + `.srt` directly into Premiere Pro (`File → Import`).
