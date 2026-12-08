# Edit-channel DNA: how the big edit channels cut

This spec teaches CutCraft's **channel edit** mode (`/edit-velocity`, `/edit-badass`, `/edit-emotional`, `/edit-flow`) how anime, film and TV "edit channels" build an edit. The machine-readable version is [`edit-channel-dna.json`](edit-channel-dna.json). `backend/src/pipeline/edit_grammar.rs` reads it, and `backend/scripts/beat_fx.py` renders it.

It covers **craft only**: structure, pacing, effects and grade. CutCraft must never copy a reference edit's song, quote or scene list (see `mistake_cutcraft_static_reframe_and_ref_copying` in the wiki).

## Who we studied

| Channel / scene | Format | What defines it |
|---|---|---|
| **XENOZ** (YouTube, ~700K subs, active since 2020) | AE anime edits, 16:9 and Shorts | Clean velocity, heavy beat-locked shake, impact flashes, restrained text |
| **Anime Edits** (YouTube, ~780K subs) and **Anime MV Sensei** (~265K subs) | Compilation and AMV channels | Phrase-locked cuts, twixtor slow motion, glow |
| **Aidyxz Edits** and similar film/TV/game edit channels | Shorts and Reels | Character "built different" edits: the hook line, then a phonk drop |
| CapCut / Alight Motion template ecosystem ("velocity edit phonk", "overlay and shakes for anime edit") | TikTok 9:16 | Preset shake, flash and RGB stacks, auto-beat cuts |

We could not verify a channel named exactly "Aiden edits". The closest match is *Aidyxz Edits* (movie, show and game edits). Subscriber figures come from vidIQ and SpeakRJ snapshots dated 2025–2026.

## Structure (all archetypes)

```
HOOK  0 → 3-7 s   the character's defining line or look, real speed, music low-passed and ducked
BUILD 1-2 bars    who they are: calm establishing shots and faces, desaturated, 2-4 beat cuts, flicker on the last bar
DROP  1 cut       the turning point / most intense shot: white flash + 2-frame impact + big shake + RGB + zoom punch
MAIN  rest        escalation: 1-beat cuts (half-beat doubles on snare fills), velocity ramps, shake on bar downbeats
OUTRO 4-8 beats   twixtor slow-motion face close-up (the emotional landing), optional name title, film burn
```

- **The drop lands on the hook line's last word.** We pick the song window so that the track's real drop falls one beat after the line ends.
- **Cut density:** hook has 0–1 cuts. Build cuts every 2–4 beats. Main cuts every beat (about 0.40–0.50 s at 120–150 BPM), or every 2 beats for flow and emotional edits. Visual changes in phonk edits fall every 0.4–0.6 s, and motion peaks sit within 2 frames of the kick ([Hailuo phonk breakdown](https://hailuoai.video/knowledge/phonk-edit-camera-speed-kineticism)).
- **Shots must be long enough to read.** `min_shot_sec` per archetype: at 144 BPM a velocity edit cuts every 2 beats (0.83 s), not every beat. When the source yields only a few gated hero shots, the edit gets shorter, cuts slow down to at most 2x the style's natural rate, and shots are reused round-robin from different sub-windows. The same shot never plays twice in a row.
- **Drop order:** 2-frame ink impact frame (silhouette + edges, then inverted), then the white flash (`delay` 0.067 s), then the name title tracking in.
- **One clear hit per shot.** The speed ramp's slow-motion "hit" lands on the beat, and the footage races between beats ([Morphic velocity anatomy](https://morphic.com/id/resources/vfx/velocity-edit-effect): 2x lead-in, 0.5x on the hit). Random speed changes on every clip read as noise, so ramps must follow the motion.

## Effects and when they fire

| Effect | Fires on | Parameters (the JSON `effects` table) |
|---|---|---|
| Velocity ramp | every main cut (`ramp_every`) | `hit_on_cut`: 0.22x at the cut, then accelerates to 2.9x into the next cut. AEJuice recipe: Timewarp 200 at markers, 20 between, Easy Ease, plus motion blur ([AEJuice](https://aejuice.com/blog/how-to-do-velocity-edits-after-effects/)) |
| Twixtor slow motion | drop hero and outro | 0.32x with DIS optical-flow interpolation (synthetic in-between frames, not duplicated ones) |
| Zoom punch | every main cut | scale 1.11, exponential decay 0.17 s; big version 1.24 / 0.30 s on the drop (AEJuice: 100→130 % between markers) |
| Camera shake | bar downbeats (heavy), snare onsets (light), drop | heavy: 3 % width at 13 Hz, 0.30 s decay, ±1.8°; drop: 4.5 % at 11 Hz, 0.6 s. Wiggle-style band-limited noise ([School of Motion wiggle](https://www.schoolofmotion.com/blog/wiggle-expression)) |
| Motion blur | shake, zoom and fast ramp segments | shutter supersampling of the camera move, plus frame blending at speed > 1.6x |
| Flash | drop (white, 0.12 s, full); bar downbeats (white, 0.07 s, 60 %); build downbeats (black 0.05 s) | |
| Impact frame | drop | 2 frames of threshold B&W and its inversion (anime "impact frame") |
| RGB split | every main cut (1.2 % width, 0.14 s); drop (2.4 %, 0.35 s) | channel offset, decaying ([RGB split write-up](https://www.patreon.com/EdTadeo/posts/rgb-split-offset-25891145)) |
| Flicker | last bar before the drop | 15 Hz exposure strobe at 45 %. Preset packs ship 10/25/50 % flicker ([preset listing](https://pippit.capcut.com/templates/overlay-and-shakes-for-anime-edit)) |
| Glow | drop, outro, emotional downbeats | highlight bloom pulse, 0.35 s decay |
| Film burn | outro entry, emotional transitions | procedural warm light leak, 0.55 s |
| Letterbox slam | badass drop | bars slam in over 0.12 s (11 % per side) |
| Blur-in | build and emotional cuts | 0.22 s defocus-to-sharp |
| Title | at the drop (velocity, badass) or the outro (emotional) | focus character's name, tracked-in uppercase, with glow |

## Archetypes

| id | Length | BPM | Genres (never specific songs) | Grade |
|---|---|---|---|---|
| `velocity` | 18–30 s | 120–165 | phonk, Brazilian funk, slowed hard trap | crushed teal shadows, red accent, B&W outro |
| `badass` | 20–32 s | 90–150 | dark phonk, hard trap, dark synth | teal/orange, high contrast, letterbox drop |
| `emotional` | 22–40 s | 60–100 | slowed + reverb ballad, piano, lo-fi | warm faded, B&W hook into colour, halation |
| `flow` | 20–40 s | 85–140 | alt / j-rock, melodic EDM | clean, saturated, glow |
| `showcase` | 24–45 s | 100–150 | slowed hip-hop / alt rap, phonk | clean, lifted shadows, hot highlights, 1:1 |

## Show understanding (required before cutting)

1. **Identify the source.** Parse the title, season and episode from the filename or MovieBox metadata. Fetch the show's Wikipedia summary and cache it in `data/research/show_briefs/`.
2. **Identify the cast.** Extract the cast from the subtitles (vocatives, repeated proper nouns) and cross-check it against the synopsis. The focus character is the most-addressed name that also appears in the synopsis.
3. **Shortlist iconic lines.** Prefer complete, short, declarative lines with weight: threats, vows, confessions and identity statements, especially ones followed by a dramatic pause. Exclude reference-fingerprinted quotes.
4. **Find action windows.** Look for subtitle-free stretches with high motion from the clip miner (fights, chases, transformations).
5. **Perception, not editing.** The Director (Gemini or another vision model) returns only perception data: `focus_character`, a one-sentence `edit_thesis`, and timestamped `moments` (`fight`, `transformation`, `iconic_line`, `emotional_peak`, `reveal`, `establishing`, `reaction`) with intensity and face visibility. Rust validates and clamps every field. The deterministic grammar above decides cuts, ramps and effects. The model never picks frame numbers, transitions or effects.

## Round 2: measured numbers (2026-12-08)

We measured 17 popular public edits (YouTube, 22K to 11M views) instead of relying on write-ups. Each was fetched at 360p into a scratch folder outside the repo, analysed, and then deleted. Every one is in the fingerprint blacklist (`data/research/ref_fingerprints.json`: its song goes into `blocked_songs` for every show, and its quotes and captions are blocked for its show).

| Archetype | Channels / edits sampled | Cuts/s (post-drop) | Shot median | Beats per cut | Flashes /10 s | Shakes /10 s | Luma mean (p50 / p95) | Saturation | Dark frames |
|---|---|---|---|---|---|---|---|---|---|
| velocity (anime AMV) | Flimzy, Akane, sanchezae, Noctryxae | 1.4–1.85 | 0.38–0.60 s | ~1 | 1.7–7.8 | 0.9–1.9 | 60–101 (32–92 / 173–209) | 90–137 | 15–27 % |
| badass (movie/TV phonk) | Jemartob, jack jeans, luxoper, LOREBOUND, richy | 0.8–1.74 | 0.57–1.2 s | 1.4–2.1 | 0–1.7 | 0–0.4 | 40–62 (12–32 / 104–169) | 56–134 | 35–62 % |
| emotional (sad edit) | ticedit, Yuuki., Visuals | 0.49–0.85 | 0.72–1.9 s | 2.1–4.9 | 0.3–2.5 | ~0 | 50–107 (26–96 / 101–187) | 88–127 | 8–57 % |
| flow (YouTube flow edit) | Iruzen, kazneth, GOJO | 0.93–2.44 | 0.25–0.8 s | 0.6–1.9 | 2.5–4.8 | 1.7–5.1 | 46–79 (20–60 / 113–191) | 37–124 | 27–55 % |
| **showcase** (new) | Aidyxz Edits (live-action TV) | 1.51 | 0.50 s | 0.94 (68 % on onsets) | 4.4 | 2.6 | 68 (33 / 172), 1:1 frame | 82 | 32 % |
| (AidenManEdits, cars) | AidenManEdits | 0.75 | 1.35 s | 2.65 | 0.4 | 0 | 95 (67 / 242) | 54 | 15 % |

Luma is 0-255 over the full frame. Cuts land on a beat or half-beat 48–87 % of the time (±80 ms). Burned-in caption lines are 4–6.5 % of the frame height (median 5.8 %), centred at about 60–70 % down the frame.

"Aiden edits" most likely means **AidenManEdits** (1M+ subs). That channel cuts cars, not characters: it's bright, slow and very contrasty. The character channel with a similar name is **Aidyxz Edits**. Its live-action showcase style became the new `showcase` archetype (`/edit-showcase`, 1:1).

**What this changed:**
- **Exposure, the main lesson.** Reference edits are not "brighter shadows": they have deep blacks (p5 ≈ 1–20) *and* hot highlights (p95 ≈ 105–210), with an RMS contrast of 35–58. Round-1 Daredevil came out at p95 92, contrast 32 and 58 % dark frames, which reads as murky. `backend/scripts/exposure.py` runs per shot: chroma denoise plus shadow-weighted luma smoothing, then levels (white point stretched toward the archetype's `target_p95`), then gamma to `target_median`, then a highlight shoulder, then a CLAHE gain map. A shadow-aware sharpen comes after the look LUT. The targets live in each archetype's `exposure` block. The hook gets `hook_target_median`.
- Saturation was too high (ours 146 against a reference median of about 100), so the grades now run at 0.74–0.82.
- `velocity.main.min_shot_sec` is 0.38, giving true 1-beat cuts as measured. `badass` cuts every 2 beats and only shakes on the drop (the references barely shake). `flow` is fast and smooth, not slow.
- Captions are 1.45x larger with a solid outline, and a contrast scrim darkens the band behind them only when the picture there is brighter than luma 112 (about 4.5:1 against white).
- **Hook gate.** The hook line is the most iconic line whose footage reaches `hook_min_source_luma` (median luma of the active picture). If none does, the brightest line wins. `render_qa.py` fails a render if its hook averages below luma 40.
- **No repeats.** The planner gives each shot a non-overlapping source range. A shot whose frame dHash matches an earlier pick counts as the same shot. A candidate can be used a second time only as a sub-range whose own dHash is new, or as a punch-in crop of an unused sub-range. When the pool runs dry, the edit gets shorter (cuts merge into longer shots) instead of repeating. Channel jobs mine 240 windows and gate them in tiers of 110 until 32 shots pass.
- **Music.** The bed is picked by archetype style, BPM range and mood, rotated (recent picks are penalised, `data/research/beat_rotation.json`), and is never a track listed in `seen_in_refs` or `blocked_songs`.
- **Gap:** we do not pull anime footage, so the anime velocity numbers drive the archetype parameters but have not been test-rendered on anime sources.
