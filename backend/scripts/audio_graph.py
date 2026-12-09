"""
CutCraft audio graph builder
============================

Builds the FFmpeg input list and `filter_complex` graph that mixes the timeline's audio
tracks (music, dialogue) and the planned SFX cues into one master. `seamless_engine.py`
muxes the result with the rendered frames.

This was extracted unchanged from the retired `vfx_compositor.py` so the single renderer
(`seamless_engine.py` + `beat_fx.py`) no longer depends on it. The audio pipeline rework
(stem-aware ducking, loudness targets) lands here.
"""

from __future__ import annotations

import os
import re
import subprocess
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple


def _probe_has_audio(path: str) -> bool:
    if not path or not os.path.isfile(path):
        return False
    try:
        proc = subprocess.run(
            [
                "ffprobe",
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_type",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
                path,
            ],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=8,
            check=False,
        )
        return b"audio" in proc.stdout.lower()
    except Exception:
        return False


def build_ffmpeg_audio_args(
    timeline: Dict[str, Any],
    assets_by_id: Dict[str, Dict[str, Any]],
    sfx_cues: List[Dict[str, Any]],
    total_dur: float,
) -> Tuple[List[str], Optional[str], bool]:
    """
    Constructs deduplicated FFmpeg audio inputs and a clean filter_complex graph
    mixing A1 (and any extra audio tracks) + all sfx_cues via adelay + volume + amix.
    Returns (extra_input_args, filter_complex_str, has_audio).
    """
    @dataclass
    class AudioEvent:
        path: str
        start_sec: float
        src_in: Optional[float]
        src_out: Optional[float]
        volume_db: float
        role: str  # "music" | "dialogue" | "sfx"
        lowpass_hz: float = 0.0

    events: List[AudioEvent] = []
    audio_probe_cache: Dict[str, bool] = {}

    def valid_audio_file(p: str) -> bool:
        np_ = os.path.normpath(p) if p else ""
        if not np_ or not os.path.isfile(np_):
            return False
        if np_ not in audio_probe_cache:
            audio_probe_cache[np_] = _probe_has_audio(np_)
        return audio_probe_cache[np_]

    # 1. Timeline audio tracks (A1 music + A3 dialogue)
    for track in timeline.get("audio_tracks") or []:
        tname = str(track.get("name") or "").lower()
        for clip in track.get("clips") or []:
            asset = assets_by_id.get(clip.get("asset_id", ""))
            if not asset:
                continue
            p = os.path.normpath(asset.get("path", ""))
            if not valid_audio_file(p):
                continue
            s_start = max(0.0, float(clip.get("start_sec", 0.0)))
            if s_start >= total_dur:
                continue
            src_in = max(0.0, float(clip.get("source_in_sec", 0.0)))
            src_out = float(clip.get("source_out_sec", 0.0))
            clip_len = max(0.05, float(clip.get("end_sec", total_dur)) - s_start)
            if src_out <= src_in + 0.02:
                src_out = src_in + clip_len
            vol_db = float(clip.get("volume_db") if clip.get("volume_db") is not None else 0.0)
            cname = str(clip.get("name") or "").lower()
            clabel = str(clip.get("label") or "").lower()
            cid = str(clip.get("id") or "").lower()
            is_dlg = "dialogue" in tname or "dialogue" in cname or "dialogue" in clabel or cid.startswith("a3-")
            lp_m = re.search(r"lowpass (\d+)", clabel)
            events.append(AudioEvent(p, s_start, src_in, src_out, vol_db, role=("dialogue" if is_dlg else "music"),
                                     lowpass_hz=float(lp_m.group(1)) if lp_m else 0.0))

    # 2. Auto-SFX cues from spec.json
    for cue in sfx_cues or []:
        p = os.path.normpath(str(cue.get("path") or ""))
        if not valid_audio_file(p):
            continue
        start_sec = max(0.0, float(cue.get("start_sec", 0.0)))
        if start_sec >= total_dur:
            continue
        vol_db = float(cue.get("volume_db") if cue.get("volume_db") is not None else -3.0)
        events.append(AudioEvent(p, start_sec, None, None, vol_db, role="sfx"))

    if not events:
        return [], None, False

    # Deduplicate unique input file paths and use asplit when reused
    path_to_input_idx: Dict[str, int] = {}
    path_use_counts: Dict[str, int] = {}
    unique_paths: List[str] = []
    for ev in events:
        if ev.path not in path_to_input_idx:
            path_to_input_idx[ev.path] = len(unique_paths) + 1  # input 0 is rawvideo pipe
            unique_paths.append(ev.path)
            path_use_counts[ev.path] = 0
        path_use_counts[ev.path] += 1

    input_args: List[str] = []
    for p in unique_paths:
        input_args.extend(["-i", p])

    filter_parts: List[str] = []
    path_split_cursor: Dict[str, int] = {p: 0 for p in unique_paths}

    # Emit asplit nodes for files referenced more than once
    for p in unique_paths:
        cnt = path_use_counts[p]
        in_idx = path_to_input_idx[p]
        if cnt > 1:
            outs = "".join(f"[in_{in_idx}_{k}]" for k in range(cnt))
            filter_parts.append(f"[{in_idx}:a]asplit={cnt}{outs}")

    music_labels: List[str] = []
    dlg_labels: List[str] = []
    sfx_labels: List[str] = []
    dlg_windows: List[Tuple[float, float]] = []
    for idx, ev in enumerate(events):
        in_idx = path_to_input_idx[ev.path]
        if path_use_counts[ev.path] > 1:
            sub = path_split_cursor[ev.path]
            path_split_cursor[ev.path] += 1
            src_label = f"[in_{in_idx}_{sub}]"
        else:
            src_label = f"[{in_idx}:a]"

        chain: List[str] = []
        if ev.src_in is not None and ev.src_out is not None:
            chain.append(f"atrim=start={ev.src_in:.4f}:end={ev.src_out:.4f}")
        chain.append("asetpts=PTS-STARTPTS")
        chain.append("aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo")
        if ev.role == "dialogue":
            # Crisp viral-edit vocal presence: roll off rumble, boost 2.8kHz intelligibility, compress tightly
            chain.append("highpass=f=85")
            chain.append("equalizer=f=2800:width_type=o:width=1.4:g=2.5")
            chain.append("acompressor=threshold=-16dB:ratio=3.0:attack=8:release=110:makeup=2.2")
            win_len = (ev.src_out - ev.src_in) if (ev.src_in is not None and ev.src_out is not None) else 4.0
            dlg_windows.append((max(0.0, ev.start_sec - 0.10), min(total_dur, ev.start_sec + win_len + 0.08)))
        if ev.lowpass_hz > 40:
            # muffled "under water" music under the hook line, opens up on the build
            chain.append(f"lowpass=f={ev.lowpass_hz:.0f}:p=2")
        if abs(ev.volume_db) > 0.05:
            chain.append(f"volume={ev.volume_db:.2f}dB")
        delay_ms = int(round(ev.start_sec * 1000.0))
        if delay_ms > 0:
            chain.append(f"adelay={delay_ms}|{delay_ms}")

        out_lbl = f"[m{idx}]"
        filter_parts.append(f"{src_label}{','.join(chain)}{out_lbl}")
        if ev.role == "music":
            music_labels.append(out_lbl)
        elif ev.role == "dialogue":
            dlg_labels.append(out_lbl)
        else:
            sfx_labels.append(out_lbl)

    final_mix_inputs: List[str] = []
    if music_labels and dlg_labels:
        if len(music_labels) == 1:
            mus_src = music_labels[0]
        else:
            filter_parts.append(
                f"{''.join(music_labels)}amix=inputs={len(music_labels)}:duration=longest:dropout_transition=0:normalize=0[mus_raw]"
            )
            mus_src = "[mus_raw]"
        # Smooth piecewise-linear ramped ducking (80ms attack / 250ms release — ZERO hard step click!)
        # combined with responsive sidechain compression so music breathes naturally around speech
        def _smooth_duck_term(st: float, en: float) -> str:
            atk = 0.08
            rel = 0.25
            s0 = max(0.0, st - atk)
            e1 = min(total_dur, en + rel)
            return (
                f"if(between(t,{s0:.3f},{st:.3f}),(t-{s0:.3f})/{atk:.3f},"
                f"if(between(t,{st:.3f},{en:.3f}),1,"
                f"if(between(t,{en:.3f},{e1:.3f}),({e1:.3f}-t)/{rel:.3f},0)))"
            )
        duck_sum = "+".join(_smooth_duck_term(st, en) for (st, en) in dlg_windows) or "0"
        # Maps smooth envelope [0..1] -> gain [1.0 .. 0.22] (~ -13.2 dB under dialogue, smooth ramp into drop!)
        filter_parts.append(
            f"{mus_src}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"volume='1.0-0.78*min(1.0,{duck_sum})':eval=frame[mus_pad]"
        )

        if len(dlg_labels) == 1:
            dlg_src = dlg_labels[0]
        else:
            filter_parts.append(
                f"{''.join(dlg_labels)}amix=inputs={len(dlg_labels)}:duration=longest:dropout_transition=0:normalize=0[dlg_raw]"
            )
            dlg_src = "[dlg_raw]"
        filter_parts.append(
            f"{dlg_src}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},asplit=2[dlg_sc][dlg_mix]"
        )
        # Responsive sidechain compression over ramped bed
        filter_parts.append(
            "[mus_pad][dlg_sc]sidechaincompress=threshold=0.03:ratio=8:attack=60:release=350:makeup=1.0[mus_ducked]"
        )
        final_mix_inputs.extend(["[mus_ducked]", "[dlg_mix]"])
        final_mix_inputs.extend(sfx_labels)
    else:
        final_mix_inputs = music_labels + dlg_labels + sfx_labels

    fade_dur = min(0.25, max(0.05, total_dur * 0.05))
    fade_st = max(0.0, total_dur - fade_dur)

    if len(final_mix_inputs) == 1:
        filter_parts.append(
            f"{final_mix_inputs[0]}apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"afade=t=out:st={fade_st:.4f}:d={fade_dur:.4f}[aout]"
        )
    else:
        joined = "".join(final_mix_inputs)
        # Broadcast-grade -11 LUFS / <= -1.0 dBTP mastering (0.82 sample ceiling keeps AAC true-peak <= -1.0 dBTP)
        filter_parts.append(
            f"{joined}amix=inputs={len(final_mix_inputs)}:duration=longest:dropout_transition=0:normalize=0,"
            f"loudnorm=I=-11:TP=-1.5:LRA=8,alimiter=limit=0.78:attack=2:release=40:level=disabled,"
            f"apad=whole_dur={total_dur:.4f},atrim=start=0:end={total_dur:.4f},"
            f"afade=t=out:st={fade_st:.4f}:d={fade_dur:.4f}[aout]"
        )

    return input_args, ";".join(filter_parts), True
