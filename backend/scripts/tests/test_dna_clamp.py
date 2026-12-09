import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from deconstruct import dna  # noqa: E402


def test_a_value_outside_the_schema_range_is_clamped_and_recorded():
    p, moved = dna.clamp_params("shake", {"amp": 0.183, "hz": 6.0, "decay": 0.27, "rot_deg": 1.2})
    assert p["amp"] == 0.12
    assert p["hz"] == 6.0
    assert moved == [{"param": "amp", "measured": 0.183, "used": 0.12}]


def test_values_inside_the_range_are_untouched():
    p, moved = dna.clamp_params("flash", {"color": "white", "dur": 0.06, "alpha": 0.59})
    assert p == {"color": "white", "dur": 0.06, "alpha": 0.59}
    assert moved == []


def test_every_effect_range_matches_the_schema():
    import json

    with open(dna.schema_path()) as fh:
        defs = json.load(fh)["$defs"]
    for kind, rng in dna._RANGES.items():
        props = defs["p_" + kind]["properties"]
        for k, (lo, hi) in rng.items():
            assert props[k].get("minimum", lo) == lo, (kind, k)
            if "maximum" in props[k]:
                assert props[k]["maximum"] == hi, (kind, k)
