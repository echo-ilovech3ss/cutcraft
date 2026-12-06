"""
Drop-in polyglot skill handler for CutCraft (Craftee Flims Roblox animation style).
Reads job context JSON from stdin and writes a strict TimelineIR JSON to stdout.
CutCraft's Rust engine then compiles it into Premiere Pro XML, OTIO, SRT, and JSX.
"""
import json
import os
import sys
import uuid


def main():
    payload = json.loads(sys.stdin.read() or "{}")
    prompt = payload.get("prompt", "").strip()
    local_files = payload.get("local_files", [])
    llm_plan = payload.get("llm_plan") or {}

    # Use scenes planned by small local LLM (e.g. Qwen 4 35B A3B) or split prompt sentences
    scenes = llm_plan.get("scenes") or []
    if not scenes:
        raw_parts = [s.strip() for s in prompt.replace("!", ".").replace("\n", ".").split(".") if len(s.strip()) > 3]
        # Strip slash command if it's the only text
        raw_parts = [p.replace("/craftee-flims", "").strip() for p in raw_parts]
        raw_parts = [p for p in raw_parts if len(p) > 2]
        scenes = raw_parts or [
            "Wide 3D Roblox city street establishing shot — character walks in",
            "Close-up shocked Roblox face reaction + zoom punch",
            "Chaotic chase across downtown intersection",
            "Punchline freeze-frame + funny caption drop",
        ]

    # Map attached renders/audio if provided, otherwise clean Premiere relinkable placeholders
    video_assets = []
    audio_assets = []
    for idx, fpath in enumerate(local_files):
        ext = os.path.splitext(fpath)[1].lower()
        name = os.path.basename(fpath)
        if ext in (".wav", ".mp3", ".m4a", ".aac"):
            audio_assets.append({
                "id": f"audio-{idx + 1}",
                "name": name,
                "path": fpath,
                "media_type": "audio",
                "duration_sec": 30.0,
                "fps": 30.0,
                "width": 1080,
                "height": 1920,
                "has_audio": True,
                "sample_rate": 48000,
                "audio_channels": 2,
            })
        else:
            video_assets.append({
                "id": f"render-{idx + 1}",
                "name": name,
                "path": fpath,
                "media_type": "video",
                "duration_sec": 30.0,
                "fps": 30.0,
                "width": 1080,
                "height": 1920,
                "has_audio": True,
                "sample_rate": 48000,
                "audio_channels": 2,
            })

    if not video_assets:
        video_assets.append({
            "id": "render-placeholder-1",
            "name": "Roblox_City_Scene_Placeholder.mp4",
            "path": "C:/CutCraft/craftee_assets/Roblox_City_Scene_Placeholder.mp4",
            "media_type": "placeholder",
            "duration_sec": 60.0,
            "fps": 30.0,
            "width": 1080,
            "height": 1920,
            "has_audio": True,
            "sample_rate": 48000,
            "audio_channels": 2,
        })

    v1_clips = []
    v2_clips = []
    captions = []
    markers = []
    cursor = 0.0

    for idx, beat_text in enumerate(scenes):
        dur = 2.2 if idx % 2 == 0 else 1.8
        asset = video_assets[idx % len(video_assets)]
        is_reaction = any(k in beat_text.lower() for k in ("face", "react", "shock", "punch", "zoom"))

        v1_clips.append({
            "id": f"v1-scene-{idx + 1}",
            "name": f"Scene_{idx + 1:02d}_Render",
            "asset_id": asset["id"],
            "start_sec": round(cursor, 3),
            "end_sec": round(cursor + dur, 3),
            "source_in_sec": 0.0,
            "source_out_sec": round(dur, 3),
            "speed": 1.0,
            "motion": {
                "scale": 106.0 if is_reaction else 100.0,
                "center_x": 0.0,
                "center_y": 0.0,
                "rotation": 0.0,
                "scale_keyframes": [
                    {"time_sec": 0.0, "value": 100.0},
                    {"time_sec": round(dur * 0.25, 3), "value": 114.0 if is_reaction else 104.0},
                ],
                "position_keyframes": [],
            },
            "opacity": 100.0,
            "label": "Mango" if is_reaction else "Caribbean",
            "notes": beat_text,
        })

        # Add a V2 face/overlay slot on reaction beats if >= 2 assets exist
        if is_reaction and len(video_assets) >= 2:
            face_asset = video_assets[(idx + 1) % len(video_assets)]
            v2_clips.append({
                "id": f"v2-face-{idx + 1}",
                "name": f"FaceOverlay_{idx + 1:02d}",
                "asset_id": face_asset["id"],
                "start_sec": round(cursor, 3),
                "end_sec": round(cursor + dur * 0.7, 3),
                "source_in_sec": 0.0,
                "source_out_sec": round(dur * 0.7, 3),
                "speed": 1.0,
                "motion": {
                    "scale": 45.0,
                    "center_x": 0.0,
                    "center_y": -0.22,
                    "rotation": 0.0,
                    "scale_keyframes": [],
                    "position_keyframes": [],
                },
                "opacity": 100.0,
                "label": "Violet",
                "notes": "Roblox reaction face overlay",
            })

        captions.append({
            "index": idx + 1,
            "start_sec": round(cursor, 3),
            "end_sec": round(cursor + dur, 3),
            "text": beat_text,
            "style": "craftee_bold_pop",
        })

        markers.append({
            "name": f"Beat {idx + 1:02d}",
            "comment": beat_text,
            "time_sec": round(cursor, 3),
            "color": "magenta" if is_reaction else "green",
        })

        cursor += dur

    audio_tracks = []
    if audio_assets:
        audio_tracks.append({
            "index": 1,
            "name": "A1 - Voiceover / BGM",
            "clips": [{
                "id": "a1-vo-1",
                "name": audio_assets[0]["name"],
                "asset_id": audio_assets[0]["id"],
                "start_sec": 0.0,
                "end_sec": round(cursor, 3),
                "source_in_sec": 0.0,
                "source_out_sec": round(cursor, 3),
                "speed": 1.0,
                "volume_db": 0.0,
            }],
            "transitions": [],
        })

    video_tracks = [{
        "index": 1,
        "name": "V1 - 3D City Renders",
        "clips": v1_clips,
        "transitions": [],
    }]
    if v2_clips:
        video_tracks.append({
            "index": 2,
            "name": "V2 - Roblox Face Overlays",
            "clips": v2_clips,
            "transitions": [],
        })

    seq_name = llm_plan.get("sequence_name") or "Craftee_Flims_Episode"
    timeline = {
        "id": str(uuid.uuid4()),
        "name": seq_name,
        "width": 1080,
        "height": 1920,
        "fps": 30.0,
        "ntsc": False,
        "sample_rate": 48000,
        "duration_sec": round(max(cursor, 1.0), 3),
        "assets": video_assets + audio_assets,
        "video_tracks": video_tracks,
        "audio_tracks": audio_tracks,
        "captions": captions,
        "markers": markers,
        "metadata": {
            "skill": "craftee-flims-template",
            "scene_count": len(scenes),
        },
    }
    sys.stdout.write(json.dumps(timeline))


if __name__ == "__main__":
    main()
