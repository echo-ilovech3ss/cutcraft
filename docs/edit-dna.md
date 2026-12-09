# Edit DNA v1

Edit DNA is the document that describes how a reference reel was cut. The deconstructor measures it from the video at the reel's own frame rate. The schema is [`edit-dna.schema.json`](edit-dna.schema.json). The Rust types and checks are in `backend/src/dna/`. The measurement code is in `backend/scripts/deconstruct/`.

Measurements come from code. A vision model only fills the semantic labels (shot size, subject, action, emotion), and those stay `unknown` until it does.

## What it contains

| Section | Content |
|---|---|
| `source` | fps, size, aspect, frame count, whether the file was variable frame rate |
| `shots` | every shot with its first and last frame, the transition into it (`cut` or `dissolve`), camera drift and zoom per second, and the labels |
| `events` | fitted effects: `zoom_punch`, `shake`, `flash`, `rgb_split`, `impact_frame`, `flicker`, `letterbox`, `blur_in`. Each has `frame`, `t`, `shot`, `on_cut`, the fitted `params` and a `fit` block (`r2`, `onset_inferred`) |
| `text_layers` | timed text with box, anchor, size and persistence. Words are kept so the compiler can tell content from branding |
| `overlays` and `branding` | regions that stay the same across at least three shots (watermarks, logos) and the handles read from them |
| `grade` | fitted parameters, the colour statistics they were fitted to, a confidence label and a baked `grade.cube` |
| `unmatched` | motion the effect models do not explain. Reported, never dropped and never guessed |

## Timing

Every time is `frame / fps`. A cut is the first frame of the new shot. An event's `frame` is the first frame it changes. When the first frames of an effect are hidden (an impact frame, a full white flash, a blur-in), the onset is placed at the shot start and `onset_inferred` is true.

## Effect models

The definitions live in the schema under `$defs`. In short, with `x` in seconds since the event and `E(x) = exp(-x / decay * 2.3)`, so `decay` is the time to settle to 10 %:

- zoom punch: scale `1 + (scale - 1) * min(x / 0.025, 1) * E(max(0, x - 0.025))`
- shake: translation and rotation oscillate at `hz` under the envelope `E(x)`. `amp` is a fraction of the width
- flash: blend toward white or black with `alpha * E`, the first frame held at full strength
- RGB split: red moves right and blue moves left by `frac * width * E` pixels
- flicker: every other half cycle is dimmed by `alpha * (0.35 + 0.65 * x / dur)`. Above half the frame rate the rate aliases and the smallest matching rate is reported

## Grade

`grade.params` uses the parameters of `backend/scripts/grade_ops.py`, the same function the renderer applies, so a fitted grade renders as measured. It is fitted against a canonical neutral image set, so on its own it describes the look relative to typical footage and carries a confidence label. The compiler fits again against the user's footage with `grade.stats` as the target. `grade.cube` is the grade baked into a 33 point 3D LUT for Resolve, Premiere, CapCut and ffmpeg `lut3d`. A user LUT can replace it.

## Verification

`backend/scripts/tests/test_deconstruct_slate.py` renders a slate reel with known ground truth (14 shots, every effect, a watermark and two captions), re-encodes it with H.264 and checks the measurements. It runs at 24, 30 and 60 fps. The criteria:

- every cut within one frame, none missing, none extra
- flash, zoom punch and RGB split together at F1 of at least 0.90
- shake amplitude within 20 %

Measured results on the slate are in the test output. Known limits:

- The blur-in radius is only approximate, because a strong blur leaves no measurable detail. The event and its timing are found.
- A flicker above half the frame rate aliases, so its rate is approximate.
- The canonical grade fit is low confidence when the reference content differs a lot from typical footage.

## Originality

The DNA carries no footage. `branding` lists the handles read from the reference's own pixels, and they join the originality guard. `backend/scripts/visual_originality.py` compares what the rendered frames look like with the reference (64 bit dHash per frame, mirrored too), so a re-encoded, scaled, mirrored, graded or lightly cropped copy is caught. It checks pixels only. Reference audio is a user choice and is not checked.
