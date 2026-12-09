---
name: Seamless Edit
slash_command: /edit
description: "Any footage to a seamless beat-synced 60fps edit in the style you pick. Styles are defined in styles/*.dna.json."
category: Seamless Edits
builtin_pipeline: "edit"
tags: [universal, seamless, beat-sync, 60fps]
---

# Seamless Edit

Runs CutCraft's **seamless engine**: hero moments are mined from every attached clip
(uploads, links, or clips sent from MovieBox-TUI), the music's BPM, beat grid and real
drop are detected, and cuts are placed on the beat grid *anchored to the drop*.

Every transition is velocity-matched (the outgoing shot accelerates into the cut, the
incoming shot decelerates out of it) and rendered with true supersampled motion blur, so
the seam lands at peak speed and disappears. Footage is auto-reframed to 9:16 (faces
first, burned-in letterbox bars removed), exposure-matched across sources, graded, and
upsampled to 60fps with optical flow.

## Options (composer to advanced, or `options` in the API)
- `style`: any id or alias from `styles/*.dna.json` (velocity, smooth, cinematic, hype, aesthetic, anime, horror, meme, story, dark_psych, edit_velocity, edit_badass, edit_emotional, edit_flow). The old slash commands such as `/horror-edit` or `/edit-velocity` still pick the matching style.
- `animation_level`: `hyper` (default full-bleed CapCut velocity cuts, wave-ripple/rebound-swing/bloom-flash/split-slide transitions, ghost-trail echoes, radial zoom-blur, kinetic word/phrase pops, zero borders) · `dynamic` · `classic`
- `music_url`: a YouTube/SoundCloud link to use as the soundtrack (otherwise an attached audio file, otherwise the footage's own audio)
- `duration_sec`: target length (6 to 60 s)
- `captions`: `"hook line | second line | third line"`
- `top_title`: persistent animated two-tone top header
- `quality`: `preview` (720p60, fast) or `final` (1080p60)

Exports: MP4 + Premiere XML (cuts, transitions, beat/drop markers, SFX track), After
Effects JSX, OTIO, SRT.

## Styles

Each style is one file in `styles/` (planner numbers, transition language, UI strings, aliases). Add a file with a new id and it appears in the style gallery. To match a specific edit instead of a preset look, use `/reference-edit`.
