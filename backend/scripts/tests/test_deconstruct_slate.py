"""
The slate test: render a reference reel with known ground truth, re-encode it like a platform would, run the
deconstructor and check what it measured against what was put in.

Acceptance (from the overhaul plan):
  * every cut within 1 frame, none missing and none extra
  * flash, zoom punch and RGB split together at F1 >= 0.90
  * shake amplitude within 20 % (the plan says 15 to 20 %)
and the same at 24, 30 and 60 fps, because every timing is measured at the reel's own frame rate.
"""
import json
import os
import sys

import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from deconstruct import dna, evaluate, slate  # noqa: E402

CASES = [
    # fps, crf of the platform-style re-encode (18 is the slate as rendered, with no second generation of loss)
    (24.0, 26),
    (30.0, 28),
    (30.0, 18),
    (60.0, 24),
]


@pytest.fixture(scope="module", params=CASES, ids=[f"{int(c[0])}fps_crf{c[1]}" for c in CASES])
def measured(request, tmp_path_factory):
    fps, crf = request.param
    d = tmp_path_factory.mktemp(f"slate{int(fps)}_{crf}")
    src = str(d / "slate.mp4")
    truth = slate.write_slate(slate.default_spec(fps), src)
    q = str(d / "slate_q.mp4")
    slate.reencode(src, q, crf=crf)
    doc = dna.build(q, out_dir=str(d / "out"), use_ocr=True)
    return doc, truth, evaluate.score(doc, truth), d


def test_document_validates_against_the_schema(measured):
    doc, _, _, _ = measured
    assert dna.validate(doc) == []


def test_frame_rate_is_native(measured):
    doc, truth, _, _ = measured
    assert doc["source"]["fps"] == pytest.approx(truth["fps"], abs=0.01)
    assert doc["source"]["frame_count"] == round(truth["duration_sec"] * truth["fps"])


def test_every_cut_within_one_frame(measured):
    _, _, res, _ = measured
    c = res["cut"]
    assert c["max_err_frames"] <= 1, c
    assert c["extra"] == 0 and c["missed"] == 0, c


def test_flash_zoom_rgb_split_f1(measured):
    _, _, res, _ = measured
    assert res["flash_zoom_rgb_f1"] >= 0.90, res["effects"]


def test_shake_amplitude_within_twenty_percent(measured):
    _, _, res, _ = measured
    assert res["shake_amp_rel_err_max"] is not None
    assert res["shake_amp_rel_err_max"] <= 0.20, res["effects"]["shake"]


def test_shake_rate_and_decay(measured):
    _, _, res, _ = measured
    s = res["effects"]["shake"]
    assert s["param_rel_err_max"]["hz"] <= 0.05
    assert s["param_rel_err_max"]["decay"] <= 0.30


def test_zoom_scale_is_accurate(measured):
    _, _, res, _ = measured
    assert res["effects"]["zoom_punch"]["param_rel_err_max"]["scale"] <= 0.15


def test_flash_strength_is_accurate(measured):
    _, _, res, _ = measured
    assert res["effects"]["flash"]["param_rel_err_max"]["alpha"] <= 0.10


def test_drop_cluster_is_found_as_one_moment(measured):
    doc, truth, _, _ = measured
    drop = round(5.2 * truth["fps"])
    near = {e["type"] for e in doc["events"] if abs(e["frame"] - drop) <= 3}
    assert {"impact_frame", "shake", "zoom_punch", "rgb_split"} <= near, near


def test_letterbox_slam_and_flicker_found(measured):
    _, _, res, _ = measured
    assert res["effects"]["letterbox"]["tp"] == 1
    assert res["effects"]["flicker"]["tp"] == 1
    assert res["effects"]["impact_frame"]["tp"] == 1


def test_letterbox_size_survives_a_watermark_on_the_bar(measured):
    """The slate draws its watermark over the bottom bar. The bar height must still come out right."""
    _, _, res, _ = measured
    assert res["effects"]["letterbox"]["param_rel_err_max"]["frac"] <= 0.20, res["effects"]["letterbox"]


def test_flicker_rate_and_depth(measured):
    _, truth, res, _ = measured
    f = res["effects"]["flicker"]["param_rel_err_max"]
    true_hz = next(e["params"]["hz"] for e in truth["events"] if e["type"] == "flicker")
    # Above half the frame rate adjacent dim frames merge, so the rate is only recoverable approximately.
    aliased = true_hz > 0.5 * truth["fps"]
    assert f["hz"] <= (0.45 if aliased else 0.05), (f, aliased)
    assert f["alpha"] <= 0.35, f


def test_impact_frame_count(measured):
    _, _, res, _ = measured
    assert res["effects"]["impact_frame"]["param_rel_err_max"]["frames"] == 0


def test_watermark_is_found_and_tagged_as_branding(measured):
    doc, truth, res, _ = measured
    assert res["watermark"]["found"], res["watermark"]
    assert any(o["kind"] == "watermark" for o in doc["overlays"])
    assert any("editking" in b.get("handles", []) for b in doc["branding"])


def test_captions_are_text_layers_not_branding(measured):
    doc, _, res, _ = measured
    assert res["captions"]["matched"] == res["captions"]["truth"], res["captions"]
    assert all(not l.get("branding") for l in doc["text_layers"])


def test_nothing_is_dropped_silently(measured):
    doc, _, _, _ = measured
    # anything the effect models could not explain must be listed, never guessed
    for u in doc["unmatched"]:
        assert u["kind"] and "frame" in u


def test_cube_lut_is_written_and_reads_back(measured):
    doc, _, _, d = measured
    assert doc["grade"]["lut"]["file"] == "grade.cube"
    from deconstruct import grade

    lut = grade.read_cube(str(d / "out" / "grade.cube"))
    assert lut.shape == (33, 33, 33, 3)
    assert 0.0 <= float(lut.min()) and float(lut.max()) <= 1.0
