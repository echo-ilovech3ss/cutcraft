# CutCraft Quick Start

## Launch

- **Windows**: Extract the zip folder and double-click `Launch CutCraft.bat`.
- **macOS**: Extract the archive and double-click `Launch CutCraft.command` (first launch: right-click -> Open if macOS Gatekeeper prompts, or run `xattr -dr com.apple.quarantine .` in Terminal inside this folder).

CutCraft starts a local server and opens `http://127.0.0.1:8420` in your browser.

## Optional tools for full local rendering

CutCraft runs the studio UI and timeline compiler out of the box. For full local video rendering, audio analysis, and animation skills, install:

- `ffmpeg` and `ffprobe` on `PATH`
- `yt-dlp` on `PATH` (for downloading reference links)
- Python 3.10+ with `pip install -r backend/scripts/requirements.txt`
- For animation kit skills (`kit/`): run `kit/setup.sh` (macOS) or `kit/setup.ps1` (Windows)

## Included skills

All built-in CutCraft skills (`/reference-edit`, `/edit`, `/reel-recreate`, `/smart-clean`, `/auto-captions`, `/match-cut`, `/craftee-flims`) plus 26 creator and animation skills:

- `/roblox-in-this-town` (Roblox 9:16 story shorts via Roblox Studio MCP)
- `/zackd-director` (Zack D Films style 3D explainer shorts)
- `/cartoon-3d-short` (2D-in-3D cartoon story shorts with Three.js + Remotion)
- Animation skills suite: `/behind-the-person`, `/breakdown`, `/dan-koe`, `/explainer`, `/graph`, `/kurzgesagt`, `/low-poly`, `/map-route`, `/minecraft`, `/minimalistic-graphics`, `/orbit-reel`, `/picture-stack`, `/pro-video-edit`, `/ranking-list`, `/scene-switch`, `/shape-shift`, `/split-screen`, `/stick-figure`, `/storytelling`, `/trial-reels`, `/visual-notes`, `/zach-3d-films`, `/zach-d-films`
