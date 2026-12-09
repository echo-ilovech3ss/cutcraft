import os
import subprocess
import sys

import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

import visual_originality as vo  # noqa: E402
from deconstruct import slate  # noqa: E402


def ff(args):
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-nostdin"] + args, check=True)


@pytest.fixture(scope="module")
def clips(tmp_path_factory):
    d = tmp_path_factory.mktemp("vo")
    spec = slate.default_spec(30.0)
    spec.watermark = None
    spec.captions = []
    ref = str(d / "ref.mp4")
    slate.write_slate(spec, ref, with_audio=False)
    other_spec = slate.default_spec(30.0)
    other_spec.seed = 99          # different scenes, same effect timing
    other_spec.watermark = None
    other_spec.captions = []
    other = str(d / "other.mp4")
    slate.write_slate(other_spec, other, with_audio=False)
    return d, ref, other


def verdict(clips, candidate):
    d, ref, _ = clips
    return vo.compare(vo.video_hashes(ref), vo.video_hashes(candidate))


def test_identical_copy_is_found(clips):
    _, ref, _ = clips
    v = verdict(clips, ref)
    assert not v.original and v.fraction > 0.8


def test_platform_reencode_is_found(clips):
    d, ref, _ = clips
    out = str(d / "re.mp4")
    ff(["-i", ref, "-c:v", "libx264", "-crf", "32", "-preset", "veryfast", "-vf", "scale=202:360", out])
    assert not verdict(clips, out).original


def test_mirrored_copy_is_found(clips):
    d, ref, _ = clips
    out = str(d / "mirror.mp4")
    ff(["-i", ref, "-vf", "hflip", "-c:v", "libx264", "-crf", "24", out])
    v = verdict(clips, out)
    assert not v.original and v.mirrored_matches > 0


def test_graded_copy_is_found(clips):
    d, ref, _ = clips
    out = str(d / "graded.mp4")
    ff(["-i", ref, "-vf", "eq=contrast=1.25:saturation=0.6:brightness=0.04,hue=h=12", "-c:v", "libx264", "-crf", "24", out])
    assert not verdict(clips, out).original


def test_lightly_cropped_and_scaled_copy_is_found(clips):
    d, ref, _ = clips
    out = str(d / "crop.mp4")
    ff(["-i", ref, "-vf", "crop=iw*0.94:ih*0.94,scale=360:640", "-c:v", "libx264", "-crf", "24", out])
    assert not verdict(clips, out).original


def test_a_short_excerpt_is_found(clips):
    d, ref, _ = clips
    out = str(d / "cut.mp4")
    ff(["-ss", "6", "-t", "5", "-i", ref, "-c:v", "libx264", "-crf", "26", out])
    assert not verdict(clips, out).original


def test_different_footage_with_the_same_edit_is_original(clips):
    _, _, other = clips
    v = verdict(clips, other)
    assert v.original, v.to_json()
    assert v.matched <= 2


def test_black_and_white_frames_alone_never_match(clips, tmp_path):
    out = str(tmp_path / "flat.mp4")
    ff(["-f", "lavfi", "-i", "color=c=black:s=360x640:d=3:r=30", "-f", "lavfi", "-i", "color=c=white:s=360x640:d=3:r=30",
        "-filter_complex", "[0][1]concat=n=2:v=1:a=0", "-c:v", "libx264", out])
    assert verdict(clips, out).sampled == 0


def test_cli_exit_status(clips):
    d, ref, other = clips
    script = os.path.join(os.path.dirname(__file__), "..", "visual_originality.py")
    bad = subprocess.run([sys.executable, "-I", script, "check", "--reference", ref, "--candidate", ref], capture_output=True)
    good = subprocess.run([sys.executable, "-I", script, "check", "--reference", ref, "--candidate", other], capture_output=True)
    assert bad.returncode == 3
    assert good.returncode == 0


def test_stored_hashes_stand_in_for_the_reference(clips, tmp_path):
    _, ref, _ = clips
    path = str(tmp_path / "ref_hashes")
    vo.save_hashes(vo.video_hashes(ref), path)
    v = vo.check(path + ".npz", ref)
    assert not v.original
