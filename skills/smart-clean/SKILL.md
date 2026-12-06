---
name: Smart Clean
slash_command: /smart-clean
description: Automatically cut dead air and silences with subtle alternating punch-in jump cuts for Premiere Pro.
category: Core Editing
builtin_pipeline: smart-clean
tags: [silence, jump-cut, talking-head, premiere]
---

# Smart Clean Skill

Runs adaptive RMS dB Voice Activity Detection (VAD) in pure Rust to strip silent pauses while keeping natural breathing room, then applies alternating `100% / 107%` Basic Motion scale punch-ins on every cut so jump cuts look intentional in Premiere Pro.
