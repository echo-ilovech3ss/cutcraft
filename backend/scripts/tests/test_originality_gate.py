import os
import sys

import pytest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import originality_gate as gate  # noqa: E402


def write(path, size, seed):
    data = bytes((i * 31 + seed) % 251 for i in range(size))
    path.write_bytes(data)
    return str(path)


def spec_for(video_asset, audio_asset=None, ref=None, branding=None, allow_audio=False, captions=None):
    assets = [{"id": "v", "name": "clip.mp4", "path": video_asset}]
    audio_clips = []
    if audio_asset:
        assets.append({"id": "a", "name": "song.mp4", "path": audio_asset})
        audio_clips = [{"id": "m1", "name": "song", "asset_id": "a"}]
    return {
        "timeline": {
            "name": "Seq",
            "assets": assets,
            "video_tracks": [{"clips": [{"id": "c1", "name": "c1", "asset_id": "v"}]}],
            "audio_tracks": [{"clips": audio_clips}] if audio_clips else [],
            "captions": [{"index": i + 1, "text": t} for i, t in enumerate(captions or [])],
        },
        "originality": {
            "reference_paths": [ref] if ref else [],
            "branding": branding or [],
            "allow_reference_audio": allow_audio,
        },
    }


def test_spec_without_originality_block_passes(tmp_path):
    gate.check_spec({"timeline": {"assets": [], "video_tracks": []}})


def test_reference_on_video_track_is_rejected(tmp_path):
    ref = write(tmp_path / "ref.mp4", 5000, 1)
    with pytest.raises(gate.OriginalityError):
        gate.check_spec(spec_for(ref, ref=ref))


def test_renamed_copy_is_rejected_but_other_file_of_same_size_passes(tmp_path):
    ref = write(tmp_path / "ref.mp4", 5000, 1)
    copy = tmp_path / "mine.mp4"
    copy.write_bytes((tmp_path / "ref.mp4").read_bytes())
    other = write(tmp_path / "other.mp4", 5000, 2)
    with pytest.raises(gate.OriginalityError):
        gate.check_spec(spec_for(str(copy), ref=ref))
    gate.check_spec(spec_for(other, ref=ref))


def test_symlink_to_reference_is_rejected(tmp_path):
    ref = write(tmp_path / "ref.mp4", 4000, 3)
    link = tmp_path / "link.mp4"
    os.symlink(ref, link)
    with pytest.raises(gate.OriginalityError):
        gate.check_spec(spec_for(str(link), ref=ref))


def test_reference_audio_needs_opt_in(tmp_path):
    ref = write(tmp_path / "ref.mp4", 4000, 4)
    mine = write(tmp_path / "mine.mp4", 4000, 5)
    with pytest.raises(gate.OriginalityError):
        gate.check_spec(spec_for(mine, audio_asset=ref, ref=ref))
    gate.check_spec(spec_for(mine, audio_asset=ref, ref=ref, allow_audio=True))


def test_branding_in_captions_is_rejected_on_whole_tokens_only(tmp_path):
    mine = write(tmp_path / "mine.mp4", 3000, 6)
    with pytest.raises(gate.OriginalityError):
        gate.check_spec(spec_for(mine, branding=["@EditKing"], captions=["thanks to editking."]))
    gate.check_spec(spec_for(mine, branding=["@EditKing"], captions=["the editkingdom"]))
    gate.check_spec(spec_for(mine, branding=["ab"], captions=["ab"]))
