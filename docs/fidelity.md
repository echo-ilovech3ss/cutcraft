# Fidelity: checking the render against the reference

After the compile, the render is measured with the same deconstructor that read the reference, and the two Edit DNA documents are compared. If effect strengths are off, the loop corrects them and renders again. The code is `backend/src/dna/fidelity.rs` (comparison and loop), `backend/src/dna/stage.rs` (the real renderer and measurer) and `backend/src/dna/pipeline.rs` (the call site).

## The loop

1. Render at preview size.
2. Run the deconstructor on the render and compare with the reference DNA.
3. For each effect kind with a measured strength bias, scale that kind's strength by the median ratio, limited to 0.5x to 2x of the compiled value and to the parameter's allowed range. A kind the reference has and the output shows nothing of is made 1.25x stronger.
4. Render again. Stop when the comparison passes, when no gain moves by 3% or more, or after three renders (the job option `fidelity_rounds` sets 1 to 5).
5. Keep the best round, ranked by fewest problems and then by F1. It is not always the last one.
6. A `final` quality request renders once more at full size with the strengths of the best round.

The loop changes strengths only. Cut times come from the casting and the clips, so a wrong cut is reported and never "corrected".

## What the comparison checks

| Check | Rule | Default |
|---|---|---|
| Cuts | every reference cut has an output cut within the tolerance. A dissolve gets a window as wide as its blend. Missed or extra cuts are problems | 2 frames |
| Events | per kind, an output event within the window of a reference event is a match. F1 over flash, zoom punch and RGB split together must reach the floor | 2 frames, F1 0.65 |
| Strength | per kind, the median ratio of reference to output must lie within 1/1.25 and 1.25. Scatter between single events is reported (`strength_err`) and does not fail a kind | 25% |
| Grade | the worst parameter, divided by its range, must be within the limit. Compared only when both grade fits have more than low confidence | 12% of a range |
| Originality | no frame of the output matches the reference by perceptual hash, and no creator handle of the reference is in the output | always |
| Text and length | reported as notes | |

The originality check fails the edit whatever else passes.

## What is not compared, and the note it leaves

The summary ends with a "Note:" for each of these, so a pass does not hide them.

- Grade, when a fit has low confidence. The fitter matches the frame statistics against neutral content. It marks its own result low when the footage is far from neutral, and the reference slate fixture reads low too. Two low fits of different footage cannot be compared. The renderer and the fitter share one grade function (`backend/scripts/tests/test_grade.py` checks it), and a known grade is recovered on neutral footage, so the grade is checked at that level.
- Letterbox strength, when the output carries a watermark. The deconstructor measures a bar from the frame edge inward and stops at the first row that is not black. The watermark sits inside the bottom bar, so the bar reads far too short. Without this rule the loop doubled a correct bar. The letterbox is left as compiled.
- An extra cut within 8 frames after a reference flash or impact frame. The flash fading back looks like a dissolve to the dissolve finder.

## Calibration

The end to end test builds a 20 s reference from a known Edit DNA on numbered slates, makes 15 scenes of vertical footage (`deconstruct/footage.py`), runs the whole chain and applies the comparison. It was calibrated on these runs:

| Measure | Result |
|---|---|
| Cuts | 13 of 13 within 2 frames. The worst error is 2 frames, next to a flash or an impact frame |
| Flash | 5 of 5 matched, strength ratio 1.00 |
| Flicker, impact frame | matched |
| RGB split | 3 of 5 matched. The two missed sit on a cut with an impact frame and a zoom |
| Zoom punch | 3 of 6 matched, strength ratio 0.99 |
| Key F1 | 0.73, from 0.76 in the first round |
| Letterbox, grade | not compared, see above |

The unmatched zoom punches are in the render. A frame-to-frame scale estimate (ECC) of the final render shows the punch at 9.4 s and at 18.4 s, with the same size and decay as the punches the deconstructor does find. The deconstructor misses punches in the middle of a shot when the footage drifts by itself. That is why the F1 floor is 0.65 and not the 0.80 the slate test reaches on clean content. Treat the F1 as a lower bound on how many effects are present.

Findings from building the test, which also apply to real footage:

- Landscape footage with no detectable subject is fitted on a blurred backdrop, a rule of the renderer ("never zoom into a wall"). The picture then fills a third of a portrait frame. Cuts and effects are much harder to measure, and the first test run found 5 of 13 cuts for this reason. The test footage is vertical. A reference edit made from landscape clips of scenery will measure worse.
- Two unrelated clips of smooth noise can look alike to the structure-based cut detector, especially after a crop and enlargement. Test footage needs hard edges, which `footage.py` adds. The detector's threshold was left alone.

## Thresholds

`Thresholds::default()` holds the values above. They are inputs of `run_loop`, so a caller can tighten them for a reference whose effects were measured on clean content.

## Not verified

- The comparison was run on generated footage only. Footage from a phone, a camera or a film was not part of the calibration.
- The loop does not read audio. Music and sound effect fidelity are checked by `docs/audio-id.md` at plan time.
- No person watched the rendered video in this phase. Numbers and single frames were inspected.
