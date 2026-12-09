"""
Audio identification tests on synthetic material: two different songs and six distinct sound effects.

The reel is a 15 second excerpt of song A, quieter than the original, with the six effects mixed in at known
times and levels. Everything the stage reports is compared with what was put in.
"""
import json
import os
import subprocess
import sys

import numpy as np
import pytest
from scipy.signal import resample_poly

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from audio_id import align, sfx, signal_io, synth  # noqa: E402
from audio_id import run as audio_run  # noqa: E402

SR = signal_io.SR
T0 = 23.4
TRUTH = [(1.2, "whoosh_up", -6.0), (3.5, "whoosh_down", -4.0), (5.0, "sub_boom", -3.0),
         (8.1, "riser", -3.0), (10.3, "punch", -3.0), (12.4, "glitch", -6.0)]


@pytest.fixture(scope="module")
def songs():
    return synth.music(1, 90.0), synth.music(2, 90.0)


@pytest.fixture(scope="module")
def bank():
    return synth.sfx_bank()


@pytest.fixture(scope="module")
def library(bank):
    return sfx.library_from_signals(bank)


@pytest.fixture(scope="module")
def music_only(songs):
    a = songs[0]
    return (a[int(T0 * SR): int((T0 + 15) * SR)] * 0.8).astype(np.float32)


@pytest.fixture(scope="module")
def reel(music_only, bank):
    y = music_only.copy()
    for at, k, g in TRUTH:
        synth.mix_in(y, bank[k], at, g)
    return y


def through_aac(y, tmp_path, kbps=96):
    w, m = str(tmp_path / "a.wav"), str(tmp_path / "a.m4a")
    signal_io.write_wav(w, y)
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-nostdin", "-i", w, "-c:a", "aac", "-b:a", f"{kbps}k", m], check=True, timeout=60)
    return signal_io.load_mono(m)


# ---------------------------------------------------------------------------------------------------------------
# which part of the track
# ---------------------------------------------------------------------------------------------------------------
def test_the_same_section_of_the_track_is_found(songs, music_only):
    m = align.locate(music_only, songs[0])
    assert m.matched, m.to_json()
    assert abs(m.offset_sec - T0) < 0.03
    assert abs(m.rate - 1.0) < 0.01
    assert m.pitch_semitones == 0.0


def test_a_different_track_is_rejected(songs, music_only):
    m = align.locate(music_only, songs[1])
    assert not m.matched, m.to_json()
    assert m.reason


def test_sound_effects_on_top_do_not_hide_the_track(songs, reel):
    m = align.locate(reel, songs[0])
    assert m.matched and abs(m.offset_sec - T0) < 0.03, m.to_json()


def test_a_reel_that_played_the_track_faster_is_found(songs):
    a = songs[0]
    sped = resample_poly(a[int(30 * SR): int(50 * SR)], 10, 11).astype(np.float32)   # 1.1 times faster, pitch up
    m = align.locate(sped, a)
    assert m.matched, m.to_json()
    assert abs(m.offset_sec - 30.0) < 0.05
    assert abs(m.rate - 1.1) < 0.03
    assert abs(m.pitch_semitones - 12 * np.log2(1.1)) < 0.5


def test_a_lossy_copy_of_the_reel_is_found(songs, reel, tmp_path):
    y = through_aac(reel, tmp_path)
    m = align.locate(y, songs[0])
    assert m.matched and abs(m.offset_sec - T0) < 0.03, m.to_json()


def test_a_reel_longer_than_the_track_is_reported_not_crashed(songs):
    short = songs[0][: 5 * SR]
    m = align.locate(songs[1][: 20 * SR], short)
    assert not m.matched


# ---------------------------------------------------------------------------------------------------------------
# sound effects
# ---------------------------------------------------------------------------------------------------------------
def _run(reel, songs, library, out_dir=None):
    m = align.locate(reel, songs[0])
    return sfx.analyze(reel, library, songs[0], m.offset_sec, m.rate, m.pitch_semitones, out_dir=out_dir)


def test_every_effect_is_found_and_named(songs, reel, library):
    out = _run(reel, songs, library)
    assert out["source"] == "track" and out["isolated_audio"]
    got = [(e["match"]["id"] if e["match"] else None) for e in out["events"]]
    assert got == [k for _, k, _ in TRUTH], got


def test_effect_start_times_are_sample_accurate_on_a_clean_reel(songs, reel, library):
    out = _run(reel, songs, library)
    for e, (at, k, _) in zip(out["events"], TRUTH):
        assert abs(e["file_t"] - at) < 0.004, (k, e["file_t"], at)


def test_effect_levels_are_measured(songs, reel, library):
    out = _run(reel, songs, library)
    for e, (_, k, g) in zip(out["events"], TRUTH):
        assert abs(e["gain_db"] - g) < 0.5, (k, e["gain_db"], g)


def test_music_level_inside_the_reel_is_measured(songs, reel, library):
    out = _run(reel, songs, library)
    assert abs(out["music_gain_db"] - 20 * np.log10(0.8)) < 0.6


def test_a_lossy_reel_gives_the_same_effects(songs, reel, library, tmp_path):
    y = through_aac(reel, tmp_path)
    out = _run(y, songs, library)
    got = [(e["match"]["id"] if e["match"] else None) for e in out["events"]]
    assert got == [k for _, k, _ in TRUTH], got
    for e, (at, k, g) in zip(out["events"], TRUTH):
        assert abs(e["file_t"] - at) < 0.015, (k, e["file_t"], at)
        assert abs(e["gain_db"] - g) < 1.0, (k, e["gain_db"], g)


def test_music_alone_reports_no_effects(songs, music_only, library):
    out = _run(music_only, songs, library)
    assert out["events"] == []


def test_an_effect_missing_from_the_library_is_cut_out_and_given_close_matches(songs, reel, bank, tmp_path):
    partial = sfx.library_from_signals({k: v for k, v in bank.items() if k != "sub_boom"})
    out = _run(reel, songs, partial, out_dir=str(tmp_path / "clips"))
    boom = next(e for e in out["events"] if abs(e["t"] - 5.0) < 0.1)
    assert boom["match"] is None
    assert boom["closest"], "an unmatched effect still lists the nearest library files"
    assert os.path.exists(boom["clip"])
    clip = signal_io.load_mono(boom["clip"])
    assert 0.3 < clip.size / SR < 1.6
    assert float(np.sqrt(np.mean(clip ** 2))) > 0.01
    # the others still match
    assert [e["match"]["id"] for e in out["events"] if e["match"]] == ["whoosh_up", "whoosh_down", "riser", "punch", "glitch"]


def test_without_a_track_the_fallback_says_it_is_low_confidence(reel, library, tmp_path):
    w = str(tmp_path / "reel.wav")
    signal_io.write_wav(w, reel)
    doc = audio_run.match(w, None, None, None)
    assert doc["track"] is None
    assert doc["sfx"]["confidence"] == "low"
    assert doc["sfx"]["source"] == "rolling_median"
    assert "note" in doc["sfx"]


def test_without_a_track_a_match_is_clear_and_never_wrong(reel, library):
    out = sfx.analyze(reel, library)
    assert out["source"] == "rolling_median"
    wrong = []
    for e in out["events"]:
        if not e["match"]:
            continue
        assert e["match"]["score"] >= sfx.MATCH_MIN_NO_TRACK
        near = min(TRUTH, key=lambda t: abs(t[0] - e["t"]))
        if abs(near[0] - e["t"]) > 0.2 or near[1] != e["match"]["id"]:
            wrong.append((e["t"], e["match"]["id"]))
    assert not wrong, wrong


# ---------------------------------------------------------------------------------------------------------------
# library index and command line
# ---------------------------------------------------------------------------------------------------------------
def test_index_and_load_a_library_from_wav_files(bank, tmp_path):
    for k, y in bank.items():
        signal_io.write_wav(str(tmp_path / f"{k}.wav"), y)
    n = sfx.index_directory(str(tmp_path), str(tmp_path / "library.json"))
    assert n == 6
    lib = sfx.load_library(str(tmp_path / "library.json"))
    assert {i.id for i in lib} == set(bank)
    kinds = {i.id: i.kind for i in lib}
    assert kinds["whoosh_up"] == "whoosh" and kinds["riser"] == "riser"


def test_command_line_match_end_to_end(songs, reel, bank, tmp_path):
    d = tmp_path
    signal_io.write_wav(str(d / "reel.wav"), reel)
    signal_io.write_wav(str(d / "track.wav"), songs[0])
    lib = d / "lib"
    lib.mkdir()
    for k, y in bank.items():
        signal_io.write_wav(str(lib / f"{k}.wav"), y)
    sfx.index_directory(str(lib), str(lib / "library.json"))
    script = os.path.join(os.path.dirname(__file__), "..", "audio_id_cli.py")
    r = subprocess.run([sys.executable, "-I", script, "match", "--reference", str(d / "reel.wav"), "--track", str(d / "track.wav"),
                        "--library", str(lib / "library.json"), "--clips", str(d / "clips"), "--out", str(d / "m.json")],
                       capture_output=True, text=True, timeout=300)
    assert r.returncode == 0, r.stderr
    doc = json.load(open(d / "m.json"))
    assert doc["schema"] == "cutcraft.audio-match/1"
    assert doc["track"]["matched"] and abs(doc["track"]["offset_sec"] - T0) < 0.03
    assert doc["sfx"]["confidence"] == "high"
    assert [e["match"]["id"] for e in doc["sfx"]["events"]] == [k for _, k, _ in TRUTH]
    assert doc["reference"]["loudness"]["lufs"] < 0


def test_a_reference_without_audio_is_reported(tmp_path):
    v = str(tmp_path / "silent.mp4")
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-nostdin", "-f", "lavfi", "-i", "color=c=gray:s=64x64:d=1:r=10",
                    "-c:v", "libx264", v], check=True, timeout=60)
    doc = audio_run.match(v, None, None, None)
    assert doc["reference"]["has_audio"] is False
    assert doc["sfx"]["events"] == []
