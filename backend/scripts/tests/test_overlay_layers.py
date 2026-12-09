"""Text layers and the watermark of a compiled edit."""
import os
import sys

import numpy as np
import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import originality_gate as gate  # noqa: E402
import overlay_layers as ol  # noqa: E402

W, H = 360, 640


def gray():
    return np.full((H, W, 3), 90, np.uint8)


def layer(**kw):
    base = {"text": "NEVER AGAIN", "start_sec": 1.0, "end_sec": 2.0, "box": [0.15, 0.46, 0.7, 0.066], "anchor": "center",
            "size_frac": 0.066, "font_class": "sans bold", "animation": "none"}
    base.update(kw)
    return base


def changed(frame, ref=None):
    ref = gray() if ref is None else ref
    return np.abs(frame.astype(int) - ref.astype(int)).sum(axis=2) > 30


def test_a_text_layer_shows_only_between_its_start_and_end():
    tl = ol.TextLayers([layer()], W, H)
    assert not changed(tl.draw(gray(), 0.5)).any()
    assert changed(tl.draw(gray(), 1.5)).any()
    assert not changed(tl.draw(gray(), 2.0)).any()


def test_the_text_sits_at_the_centre_of_the_reference_box_and_has_its_height():
    tl = ol.TextLayers([layer()], W, H)
    m = changed(tl.draw(gray(), 1.5))
    ys, xs = np.nonzero(m)
    cy = (ys.min() + ys.max()) / 2 / H
    cx = (xs.min() + xs.max()) / 2 / W
    assert cy == pytest.approx(0.46 + 0.066 / 2, abs=0.02)
    assert cx == pytest.approx(0.5, abs=0.03)
    # the lit rows include the outline and the shadow, so a little taller than the letters
    letters = (ys.max() - ys.min()) / H
    assert 0.066 * 0.9 < letters < 0.066 * 2.0, letters


def test_a_left_anchored_layer_keeps_its_left_edge():
    tl = ol.TextLayers([layer(anchor="bottom_left", box=[0.08, 0.8, 0.5, 0.05], text="Hello there")], W, H)
    m = changed(tl.draw(gray(), 1.5))
    xs = np.nonzero(m)[1]
    assert xs.min() / W == pytest.approx(0.08, abs=0.04)


def test_a_long_line_is_wrapped_and_stays_inside_the_frame():
    tl = ol.TextLayers([layer(text="this is a much longer line than the reference had room for in its box", size_frac=0.07)], W, H)
    m = changed(tl.draw(gray(), 1.5))
    xs = np.nonzero(m)[1]
    assert xs.min() >= 0 and xs.max() < W


def test_an_empty_layer_is_skipped():
    tl = ol.TextLayers([layer(text="   ")], W, H)
    assert tl.layers == []


def test_pop_animation_grows_in_and_fades_out():
    tl = ol.TextLayers([layer(animation="pop")], W, H)
    early = changed(tl.draw(gray(), 1.02)).sum()
    steady = changed(tl.draw(gray(), 1.5)).sum()
    late = changed(tl.draw(gray(), 1.99)).sum()
    assert early < steady
    assert late < steady


def test_the_brand_text_sits_in_its_corner_with_a_margin():
    b = ol.BrandLayer({"kind": "text", "text": "@maya", "anchor": "bottom_right", "size_frac": 0.03, "opacity": 1.0, "margin_frac": 0.04, "color": "#ff0000"}, W, H)
    m = changed(b.draw(gray(), 0.0))
    ys, xs = np.nonzero(m)
    assert xs.max() > W * 0.7 and ys.max() > H * 0.9
    assert xs.max() <= W - 0.03 * W and ys.max() <= H - 0.02 * W
    # nothing in the opposite corner
    assert not m[: H // 2, : W // 2].any()


def test_the_brand_image_is_scaled_to_its_height(tmp_path):
    from PIL import Image
    p = tmp_path / "logo.png"
    Image.new("RGBA", (200, 100), (0, 255, 0, 255)).save(p)
    b = ol.BrandLayer({"kind": "image", "image": str(p), "anchor": "top_left", "size_frac": 0.05, "opacity": 1.0, "margin_frac": 0.05}, W, H)
    m = changed(b.draw(gray(), 0.0))
    ys, xs = np.nonzero(m)
    assert (ys.max() - ys.min() + 1) == pytest.approx(0.05 * H, abs=3)
    assert xs.min() == pytest.approx(0.05 * W, abs=2)


def test_no_brand_draws_nothing():
    assert not changed(ol.BrandLayer(None, W, H).draw(gray(), 0.0)).any()


def test_the_gate_stops_the_creators_handle_in_a_text_layer_or_the_watermark():
    base = {"timeline": {"name": "Seq", "assets": [], "video_tracks": []}, "originality": {"reference_paths": [], "branding": ["editking"], "allow_reference_audio": True}}
    ok = dict(base, fx={"text_layers": [{"text": "Never again"}], "brand": {"text": "@maya"}})
    gate.check_spec(ok)
    with pytest.raises(SystemExit):
        gate.check_spec(dict(base, fx={"text_layers": [{"text": "by @EditKing"}]}))
    with pytest.raises(SystemExit):
        gate.check_spec(dict(base, fx={"brand": {"text": "@editking"}}))
