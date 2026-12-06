---
name: Craftee Flims Template
slash_command: /craftee-flims
description: Drop-in Roblox 3D city animation storyboard -> multi-track Premiere Pro timeline (V1 3D renders, V2 reaction/face overlays, V3 captions, A1 VO, A2 SFX).
category: Drop-In Creator Skill
entry_script: handler.py
tags: [craftee_flims, roblox, animation, polyglot, drop-in]
---

# Craftee Flims Drop-In Skill Template

Demonstrates how **any existing laptop skill** (Python, Bun/TypeScript, PowerShell, or pure `SKILL.md`) plugs seamlessly into CutCraft's Rust engine and compiles straight into Adobe Premiere Pro XML + SRT + UXP live import.

## How to plug in your real Craftee Flims skill
1. Click **+ Link Skill Folder** in the sidebar and paste the path to your existing skill directory on your laptop (or drop it into `skills/`).
2. Any folder with a `SKILL.md` is auto-discovered as a `/slash-command`.
3. Add a `handler.py` (or `handler.ts`) that reads JSON from `stdin` (`prompt`, `local_files`, `llm_plan`, `job_dir`) and prints a `TimelineIR` JSON to `stdout` — CutCraft's Rust compiler handles Premiere XML, OTIO, SRT, ExtendScript, and 1-click Premiere Pro 2026 UXP import automatically.
