use crate::config::AppConfig;
use crate::models::{AudioAnalysis, CaptionCue};
use anyhow::Result;
use serde_json::Value;
use std::path::Path;

/// Transcribes audio into punchy word-grouped reel captions.
/// Tier 1: OpenAI-compatible Whisper API (local whisper.cpp, Faster-Whisper server, Groq, OpenAI)
/// Tier 2: Offline VAD energy speech-segment cues (always succeeds with zero external dependencies)
pub async fn transcribe_captions(
    wav_path: &Path,
    audio: &AudioAnalysis,
    config: &AppConfig,
) -> Result<Vec<CaptionCue>> {
    if !config.whisper_base_url.trim().is_empty() && wav_path.exists() {
        match call_whisper_api(wav_path, config).await {
            Ok(cues) if !cues.is_empty() => return Ok(cues),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("Whisper API failed ({}), falling back to VAD cues", e);
            }
        }
    }

    // Offline VAD speech-segment caption placeholders
    let mut cues = Vec::new();
    for (idx, seg) in audio.speech_segments.iter().enumerate() {
        let dur = seg.end_sec - seg.start_sec;
        if dur < 0.25 {
            continue;
        }
        // Split long speech intervals into ~2.4s reel caption chunks
        let chunk_len = 2.4f64;
        let mut t = seg.start_sec;
        while t < seg.end_sec - 0.15 {
            let end = (t + chunk_len).min(seg.end_sec);
            cues.push(CaptionCue {
                index: cues.len() + 1,
                start_sec: (t * 1000.0).round() / 1000.0,
                end_sec: (end * 1000.0).round() / 1000.0,
                text: format!("[Caption {} — Beat/Speech Slot {}]", cues.len() + 1, idx + 1),
                style: Some("reel_bold_center".to_string()),
            });
            t = end;
        }
    }

    Ok(cues)
}

async fn call_whisper_api(wav_path: &Path, config: &AppConfig) -> Result<Vec<CaptionCue>> {
    let bytes = tokio::fs::read(wav_path).await?;
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("model", config.whisper_model.clone())
        .text("response_format", "verbose_json")
        .text("timestamp_granularities[]", "word");

    let url = format!(
        "{}/audio/transcriptions",
        config.whisper_base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::new();
    let mut req = client.post(&url).multipart(form);
    if !config.whisper_api_key.trim().is_empty() {
        req = req.bearer_auth(&config.whisper_api_key);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("Whisper HTTP {}", resp.status());
    }
    let body: Value = resp.json().await?;

    // Prefer word-level timestamps grouped into 3-word viral captions
    if let Some(words) = body["words"].as_array() {
        let mut cues = Vec::new();
        for chunk in words.chunks(3) {
            let start = chunk.first().and_then(|w| w["start"].as_f64()).unwrap_or(0.0);
            let end = chunk
                .last()
                .and_then(|w| w["end"].as_f64())
                .unwrap_or(start + 0.5);
            let text = chunk
                .iter()
                .filter_map(|w| w["word"].as_str())
                .map(|s| s.trim())
                .collect::<Vec<_>>()
                .join(" ");
            if !text.is_empty() {
                cues.push(CaptionCue {
                    index: cues.len() + 1,
                    start_sec: start,
                    end_sec: end.max(start + 0.15),
                    text,
                    style: Some("reel_bold_center".to_string()),
                });
            }
        }
        return Ok(cues);
    }

    // Fallback to segment-level timestamps
    let mut cues = Vec::new();
    if let Some(segs) = body["segments"].as_array() {
        for s in segs {
            let start = s["start"].as_f64().unwrap_or(0.0);
            let end = s["end"].as_f64().unwrap_or(start + 1.0);
            let text = s["text"].as_str().unwrap_or("").trim().to_string();
            if !text.is_empty() {
                cues.push(CaptionCue {
                    index: cues.len() + 1,
                    start_sec: start,
                    end_sec: end.max(start + 0.2),
                    text,
                    style: Some("reel_bold_center".to_string()),
                });
            }
        }
    }

    Ok(cues)
}
