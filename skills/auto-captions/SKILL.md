---
name: Auto Captions
slash_command: /auto-captions
description: Generate word-grouped viral reel captions (.srt + Premiere markers & XML timeline).
category: Captions
builtin_pipeline: auto-captions
tags: [captions, srt, whisper, hinglish]
---

# Auto Captions Skill

Extracts 16kHz mono audio, transcribes via any OpenAI-compatible Whisper endpoint (local `whisper.cpp`, Faster-Whisper server, Groq, OpenAI) or offline VAD chunking, and outputs a ready-to-import `.srt` caption file alongside a Premiere Pro `.xml` timeline with caption markers.
