"""
CutCraft originality gate (renderer side)
=========================================

The Rust compiler already rejects any timeline that reuses the reference video. This module
repeats the check inside the renderer so a hand-edited or stale spec still cannot put the
reference footage on screen.

The spec carries `originality`, written by `OriginalityGuard::to_spec`:

    {"reference_paths": [...], "branding": ["editking"], "allow_reference_audio": false}

Rules, the same as the Rust guard:
  * No video track may use a file that is the reference (same path, same inode, or same bytes).
  * An audio track may use the reference only when `allow_reference_audio` is true.
  * Captions and the sequence name must not contain the reference creator's handle.
"""

from __future__ import annotations

import hashlib
import os
import re
from typing import Any, Dict, Iterable, List


class OriginalityError(SystemExit):
    """Raised as SystemExit so the render process stops with the message on stderr."""


def _md5(path: str) -> str:
    h = hashlib.md5()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def same_file(a: str, b: str) -> bool:
    """True when `a` and `b` are the same file or hold identical bytes."""
    if not a or not b:
        return False
    ra, rb = os.path.realpath(a), os.path.realpath(b)
    if ra == rb:
        return True
    try:
        sa, sb = os.stat(ra), os.stat(rb)
    except OSError:
        return False
    if (sa.st_ino, sa.st_dev) == (sb.st_ino, sb.st_dev):
        return True
    if sa.st_size != sb.st_size or sa.st_size == 0:
        return False
    return _md5(ra) == _md5(rb)


def _branding_patterns(branding: Iterable[str]) -> List[re.Pattern]:
    out = []
    for raw in branding:
        needle = str(raw).strip().lstrip("@").strip().lower()
        if len(needle) < 3:
            continue
        out.append(re.compile(r"(?<!\w)(?<!\w\.)" + re.escape(needle) + r"(?!\w|\.\w)"))
    return out


def _clips(tracks: Iterable[Dict[str, Any]]) -> Iterable[Dict[str, Any]]:
    for t in tracks or []:
        for c in t.get("clips") or []:
            yield c


def check_spec(spec: Dict[str, Any]) -> None:
    """Stops the render when the spec would show or credit the reference."""
    org = spec.get("originality") or {}
    refs = [p for p in (org.get("reference_paths") or []) if p]
    patterns = _branding_patterns(org.get("branding") or [])
    if not refs and not patterns:
        return

    tl = spec.get("timeline") or {}
    assets = {a["id"]: a for a in (tl.get("assets") or []) if "id" in a}
    allow_audio = bool(org.get("allow_reference_audio"))

    def is_reference(asset_id: str) -> bool:
        path = (assets.get(asset_id) or {}).get("path", "")
        return any(same_file(path, ref) for ref in refs)

    for clip in _clips(tl.get("video_tracks")):
        if is_reference(clip.get("asset_id", "")):
            raise OriginalityError(
                f"Originality gate: video clip '{clip.get('name', clip.get('id'))}' uses the reference video. "
                "Use your own footage."
            )
    if not allow_audio:
        for clip in _clips(tl.get("audio_tracks")):
            if is_reference(clip.get("asset_id", "")):
                raise OriginalityError(
                    f"Originality gate: audio clip '{clip.get('name', clip.get('id'))}' uses the reference audio, "
                    "which needs an explicit opt-in."
                )

    texts = [("sequence name", str(tl.get("name") or ""))]
    texts += [(f"caption #{c.get('index', i + 1)}", str(c.get("text") or "")) for i, c in enumerate(tl.get("captions") or [])]
    fx = spec.get("fx") or {}
    texts += [(f"text layer #{i + 1}", str(t.get("text") or "")) for i, t in enumerate(fx.get("text_layers") or [])]
    texts += [("watermark text", str((fx.get("brand") or {}).get("text") or ""))]
    for field, text in texts:
        lowered = text.lower()
        for pat in patterns:
            if pat.search(lowered):
                raise OriginalityError(
                    f"Originality gate: {field} contains the reference creator's handle or watermark text. Remove it."
                )
