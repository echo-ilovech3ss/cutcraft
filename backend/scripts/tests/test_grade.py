import os
import sys

import cv2
import numpy as np
import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

import grade_ops  # noqa: E402
from deconstruct import grade  # noqa: E402

TRUTH = {"contrast": 0.16, "crush": 0.03, "lift": 0.0, "saturation": 0.8,
         "shadow_tint": [-0.03, 0.02, 0.045], "highlight_tint": [0.015, 0.0, -0.01]}


def small(images):
    return [cv2.resize(i, (64, 36), interpolation=cv2.INTER_AREA) for i in images]


def test_renderer_and_fitter_share_one_grade_function():
    import beat_fx

    g = {"contrast": 0.2, "crush": 0.05, "saturation": 0.7, "tint": "teal_orange"}
    assert np.array_equal(beat_fx._tint_lut(g), grade_ops.tint_lut(g))


def test_float_path_matches_the_8_bit_path():
    imgs = grade_ops.neutral_images(2)
    for im in imgs:
        a = grade_ops.apply_grade(im, TRUTH).astype(np.float32)
        b = grade_ops.apply_grade_float(im.astype(np.float32) / 255.0, TRUTH) * 255.0
        assert float(np.abs(a - b).mean()) < 2.0


def test_neutral_grade_is_detected():
    assert grade_ops.is_neutral({})
    assert grade_ops.is_neutral({"saturation": 1.0, "contrast": 0.0})
    assert not grade_ops.is_neutral(TRUTH)


def test_fit_recovers_the_grade_on_known_footage():
    """Fit against the same footage the grade was applied to: the tone and saturation come back."""
    footage = small(grade_ops.neutral_images(10, size=(128, 72), seed=7))
    graded = [grade_ops.apply_grade(f, TRUTH) for f in footage]
    stats = grade.reference_stats(graded)
    fit = grade.fit_grade(stats, neutral=footage)
    p = fit["params"]
    assert fit["residual"] < 1.0
    assert abs(p["contrast"] - TRUTH["contrast"]) < 0.08
    assert abs(p["saturation"] - TRUTH["saturation"]) < 0.12
    assert fit["neutral"] == "user_frames"


def test_a_neutral_reference_fits_as_neutral():
    footage = small(grade_ops.neutral_images(8, size=(128, 72), seed=3))
    fit = grade.fit_grade(grade.reference_stats(footage), neutral=footage)
    assert not grade.is_graded(fit) or fit["residual"] < 0.5
    assert abs(fit["params"]["saturation"] - 1.0) < 0.1
    assert abs(fit["params"]["contrast"]) < 0.06


def test_cube_round_trip(tmp_path):
    lut = grade.bake_cube(TRUTH, 17)
    path = str(tmp_path / "g.cube")
    grade.write_cube(path, lut, "test")
    back = grade.read_cube(path)
    assert back.shape == lut.shape
    assert float(np.abs(back - lut).max()) < 1e-5


def test_cube_applies_the_same_grade_as_the_parameters(tmp_path):
    lut = grade.bake_cube(TRUTH, 33)
    im = grade_ops.neutral_images(1, size=(160, 90))[0]
    direct = grade_ops.apply_grade(im, TRUTH).astype(np.float32)
    via_cube = grade.apply_cube(im, lut).astype(np.float32)
    assert float(np.abs(direct - via_cube).mean()) < 2.5


def test_a_user_supplied_cube_is_read(tmp_path):
    # an identity LUT written by hand in the Adobe format
    n = 5
    rows = []
    for b in range(n):
        for g in range(n):
            for r in range(n):
                rows.append(f"{r / (n - 1):.6f} {g / (n - 1):.6f} {b / (n - 1):.6f}")
    path = tmp_path / "id.cube"
    path.write_text('TITLE "id"\nLUT_3D_SIZE 5\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n' + "\n".join(rows) + "\n")
    lut = grade.read_cube(str(path))
    im = grade_ops.neutral_images(1, size=(64, 36))[0]
    assert float(np.abs(grade.apply_cube(im, lut).astype(np.float32) - im.astype(np.float32)).mean()) < 2.0


def test_one_dimensional_cube_is_rejected(tmp_path):
    path = tmp_path / "bad.cube"
    path.write_text("LUT_1D_SIZE 4\n0 0 0\n0.3 0.3 0.3\n0.6 0.6 0.6\n1 1 1\n")
    with pytest.raises(ValueError):
        grade.read_cube(str(path))
