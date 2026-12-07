---
name: Velocity Edit
slash_command: /velocity
description: "Phonk-grade velocity edit: hero slow-mo ramps on the hit, whip-blur transitions, drop flash & shake."
category: Seamless Edits
builtin_pipeline: "edit:velocity"
tags: [velocity, phonk, speed-ramp, whip]
---

# Velocity Edit

Runs CutCraft's **seamless engine**: hero moments are mined from every attached clip
(uploads, links, or clips sent from MovieBox-TUI), the music's BPM, beat grid and real
drop are detected, and cuts are placed on the beat grid *anchored to the drop*.

Every transition is velocity-matched (the outgoing shot accelerates into the cut, the
incoming shot decelerates out of it) and rendered with true supersampled motion blur, so
the seam lands at peak speed and disappears. Footage is auto-reframed to 9:16 (faces
first, burned-in letterbox bars removed), exposure-matched across sources, graded, and
upsampled to 60fps with optical flow.

## Options (composer → advanced, or `options` in the API)
- `style`: velocity · smooth · cinematic · hype · aesthetic · anime · horror · meme · story
- `music_url`: a YouTube/SoundCloud link to use as the soundtrack (otherwise an attached
  audio file, otherwise the footage's own audio)
- `duration_sec`: target length (6–60s)
- `captions`: `"hook line | second line | third line"`
- `quality`: `preview` (720p60, fast) or `final` (1080p60)

Exports: MP4 + Premiere XML (cuts, transitions, beat/drop markers, SFX track), After
Effects JSX, OTIO, SRT.
