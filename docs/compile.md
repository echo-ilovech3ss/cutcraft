# Compile: from Edit DNA to a rendered edit

The compiler turns a reference's Edit DNA, the user's footage and the brief into one timeline, and the renderer draws it. No model writes timing or effect numbers. Every number comes from the DNA or from the brief, so the same inputs always give the same timeline.

## Flow

1. `dna::pipeline::run` reads the reference's `dna.json` and audio analysis.
2. The user's footage is probed and cut into casting windows (`cast::windows`). Clips from the library, MovieBox and stock join the pool through the clip sourcer (`sourcing`).
3. `cast::cast` assigns one window to each slot of the DNA with the Hungarian method. A slot with no window that scores 0.40 or more stays empty and is reported.
4. `AudioPlan::build` plans the music and sound effects. `dna::soundtrack` mixes them into one `soundtrack.wav` with a single ffmpeg filter graph.
5. `dna::compile` builds the timeline and the effect spec.
6. The originality guard checks the timeline. Then the fidelity loop renders, measures and corrects (see `docs/fidelity.md`).

## TimelineIR v2

The legacy `TimelineIR` struct is unchanged. Version 2 adds a typed `FxSpec` under `metadata["fx"]` and sets `metadata["ir_version"]` to 2. `backend/src/dna/ir.rs` defines it.

| Part | Content |
|---|---|
| `mode` | `"channel"`, which makes the renderer drive `beat_fx.FxTimeline` from the events |
| `cuts` | One entry per cut, either `cut` or `dissolve` with its length in frames |
| `clips` | Per clip: speed ramp knots and a drift (push in, pull out, pan left, pan right, none) |
| `events` | Time, name and a tagged kind: `shake`, `zoom_punch`, `flash`, `rgb_split`, `impact_frame`, `flicker`, `letterbox`, `blur_in`, `glow`, `film_burn` |
| `sections` | The grade for a stretch of the edit, applied as a lookup table |
| `text_layers` | The user's words in the reference's text style: box, size, font class, animation, timing |
| `brand` | The user's watermark |

Sizes are fractions of the output width, so a 720p preview and a 1080p final render look the same. The edit renders at the reference's frame rate, clamped to 24 to 60.

## What the compiler decides

- Shots become clips tiled onto the frame grid. A shot with no cast window is absorbed into the previous clip, and the report lists it as held.
- Reference text is never copied. The user's lines fill the reference's text layers in order. A layer with no line is dropped.
- The reference creator's watermark and handles are dropped. If the user's text or brand text contains one of the reference handles, the compile stops with that reason.
- Speed ramps come from the DNA's knots, scaled by the speed of the cast window.
- The soundtrack goes on the first audio track as one clip.

## brand.json

The user's own watermark sits in `data/brand.json`. Every key is optional.

```json
{
  "text": "@yourname",
  "image": "assets/brand/logo.png",
  "anchor": "bottom_right",
  "size_frac": 0.03,
  "opacity": 0.8,
  "margin_frac": 0.04,
  "color": "#ffffff"
}
```

`image` wins over `text` when both are set. Without `anchor` the mark goes where the reference had its own. The renderer draws the mark last, after the flash, shake, grade and blur, so no effect touches it. A handle typed in the chat (`@name`) makes a text mark with the default style.

## Renderer

`backend/scripts/overlay_layers.py` holds two classes. `TextLayers` draws the text layers after the grade and before the flash. `BrandLayer` draws the watermark as the last operation on every frame. `seamless_engine.py` calls both.

## Exports

Premiere XML, After Effects JSX, OTIO and the timeline JSON come from the same timeline as the video. Letterbox bars and captions are not in the Premiere XML. They stay in `fx.text_layers` and `fx.events` of the timeline JSON.

## Tests

- `cargo test dna::` runs the compiler, brand, soundtrack, fidelity and IR tests. A golden fixture, `backend/src/dna/fixtures/slate30.compiled.fx.json`, pins the compiled effect spec. Regenerate it with `UPDATE_GOLDEN=1 cargo test golden` after a deliberate change.
- `cargo test -- --ignored --nocapture compile_render_and_verify` runs the full chain on a generated reference and generated footage. It takes about five minutes.
- `python -I -m pytest backend/scripts/tests` covers the overlay layers and the deconstructor's parameter clamping.
