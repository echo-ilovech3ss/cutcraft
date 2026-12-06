use crate::exporters::fcp7_xml::to_premiere_pathurl;
use crate::models::{MediaAsset, TimelineIR};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Exports an OpenTimelineIO (.otio) v0.17 JSON timeline compatible with
/// DaVinci Resolve, Adobe Premiere Pro Beta, Nuke, and standard OTIO tools.
pub fn export_otio_json(tl: &TimelineIR) -> String {
    let asset_map: HashMap<&str, &MediaAsset> =
        tl.assets.iter().map(|a| (a.id.as_str(), a)).collect();

    let mut tracks: Vec<Value> = Vec::new();

    for vt in &tl.video_tracks {
        let children: Vec<Value> = vt
            .clips
            .iter()
            .map(|c| build_otio_clip(c, &asset_map, tl.fps))
            .collect();
        tracks.push(json!({
            "OTIO_SCHEMA": "Track.1",
            "name": vt.name,
            "kind": "Video",
            "children": children,
            "metadata": {}
        }));
    }

    for at in &tl.audio_tracks {
        let children: Vec<Value> = at
            .clips
            .iter()
            .map(|c| build_otio_clip(c, &asset_map, tl.fps))
            .collect();
        tracks.push(json!({
            "OTIO_SCHEMA": "Track.1",
            "name": at.name,
            "kind": "Audio",
            "children": children,
            "metadata": {}
        }));
    }

    let markers: Vec<Value> = tl
        .markers
        .iter()
        .map(|m| {
            json!({
                "OTIO_SCHEMA": "Marker.2",
                "name": m.name,
                "comment": m.comment,
                "color": m.color.to_uppercase(),
                "marked_range": {
                    "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": tl.fps,
                        "value": (m.time_sec * tl.fps).round()
                    },
                    "duration": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": tl.fps,
                        "value": 1.0
                    }
                },
                "metadata": {}
            })
        })
        .collect();

    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": tl.name,
        "global_start_time": {
            "OTIO_SCHEMA": "RationalTime.1",
            "rate": tl.fps,
            "value": 0.0
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "children": tracks,
            "markers": markers,
            "metadata": {}
        },
        "metadata": {
            "cutcraft": {
                "width": tl.width,
                "height": tl.height,
                "fps": tl.fps,
                "captions_count": tl.captions.len(),
                "extra": tl.metadata
            }
        }
    });

    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_string())
}

fn build_otio_clip(
    clip: &crate::models::ClipItem,
    asset_map: &HashMap<&str, &MediaAsset>,
    fps: f64,
) -> Value {
    let target_url = asset_map
        .get(clip.asset_id.as_str())
        .map(|a| to_premiere_pathurl(&a.path))
        .unwrap_or_default();
    let asset_dur = asset_map
        .get(clip.asset_id.as_str())
        .map(|a| (a.duration_sec * fps).round())
        .unwrap_or(300.0);

    let start_val = (clip.source_in_sec * fps).round();
    let dur_val = ((clip.source_out_sec - clip.source_in_sec).max(0.05) * fps).round();

    json!({
        "OTIO_SCHEMA": "Clip.2",
        "name": clip.name,
        "source_range": {
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": {
                "OTIO_SCHEMA": "RationalTime.1",
                "rate": fps,
                "value": start_val
            },
            "duration": {
                "OTIO_SCHEMA": "RationalTime.1",
                "rate": fps,
                "value": dur_val
            }
        },
        "media_references": {
            "DEFAULT_MEDIA": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": target_url,
                "available_range": {
                    "OTIO_SCHEMA": "TimeRange.1",
                    "start_time": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": fps,
                        "value": 0.0
                    },
                    "duration": {
                        "OTIO_SCHEMA": "RationalTime.1",
                        "rate": fps,
                        "value": asset_dur
                    }
                }
            }
        },
        "active_media_reference_key": "DEFAULT_MEDIA",
        "metadata": {
            "cutcraft_motion": clip.motion,
            "notes": clip.notes
        }
    })
}
