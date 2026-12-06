use crate::config::{AppConfig, IntelligenceMode, ModelPreset, ProviderKind};
use crate::models::{ChatRunRequest, ReferenceAnalysis, SkillManifest};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct AgentDecision {
    pub skill_id: String,
    pub assistant_intro: String,
    pub plan_json: Option<Value>,
}

/// Rich creative edit plan produced by smart frontier models in `Director` mode.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DirectorEditPlan {
    #[serde(default)]
    pub sequence_name: Option<String>,
    #[serde(default)]
    pub director_notes: Option<String>,
    #[serde(default)]
    pub shot_overrides: Vec<ShotOverride>,
    #[serde(default)]
    pub refined_captions: Vec<DirectorCaption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShotOverride {
    pub shot_index: usize,
    #[serde(default = "default_keep")]
    pub keep: bool,
    #[serde(default)]
    pub clip_label: Option<String>,
    /// "static" | "zoom_in" | "zoom_out" | "punch_in" | "pan_left" | "pan_right"
    #[serde(default)]
    pub motion_preset: Option<String>,
    #[serde(default)]
    pub start_scale: Option<f64>,
    #[serde(default)]
    pub end_scale: Option<f64>,
    /// "none" | "cross_dissolve" | "dip_to_black"
    #[serde(default)]
    pub transition: Option<String>,
    #[serde(default)]
    pub add_v2_accent: bool,
    #[serde(default)]
    pub comment: Option<String>,
}

fn default_keep() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectorCaption {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: u128,
    pub reply: Option<String>,
    pub error: Option<String>,
}

/// Universal LLM dispatcher supporting ANY provider:
/// - OpenAI-compatible (OpenAI, OpenRouter, Groq, DeepSeek, Together, Ollama, LM Studio, vLLM, custom proxies)
/// - Anthropic native Messages API (`x-api-key`, `anthropic-version`)
/// - Google Gemini native `generateContent` API
pub async fn call_llm_raw(
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
    timeout_secs: u64,
) -> anyhow::Result<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()?;

    match preset.provider_kind {
        ProviderKind::Deterministic => anyhow::bail!("Deterministic preset makes no LLM calls"),
        ProviderKind::OpenaiCompatible => {
            call_openai_compat(
                &client,
                preset,
                api_key,
                system_prompt,
                user_prompt,
                image_paths,
                max_tokens,
            )
            .await
        }
        ProviderKind::Anthropic => {
            call_anthropic(
                &client,
                preset,
                api_key,
                system_prompt,
                user_prompt,
                image_paths,
                max_tokens,
            )
            .await
        }
        ProviderKind::Gemini => {
            call_gemini(
                &client,
                preset,
                api_key,
                system_prompt,
                user_prompt,
                image_paths,
                max_tokens,
            )
            .await
        }
    }
}

async fn call_openai_compat(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<String> {
    let base = preset.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        anyhow::bail!("Base URL is empty");
    }
    let url = if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{}/chat/completions", base)
    };

    let user_content = if preset.supports_vision && !image_paths.is_empty() {
        let mut parts = vec![json!({ "type": "text", "text": user_prompt })];
        for path in image_paths.iter().take(6) {
            if let Some(b64) = read_image_base64(path) {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": { "url": format!("data:image/jpeg;base64,{}", b64) }
                }));
            }
        }
        Value::Array(parts)
    } else {
        Value::String(user_prompt.to_string())
    };

    let payload = json!({
        "model": preset.model_name,
        "temperature": 0.25,
        "max_tokens": max_tokens,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_content }
        ]
    });

    let mut req = client.post(&url).json(&payload);
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }
    if base.contains("openrouter.ai") {
        req = req
            .header("HTTP-Referer", "https://github.com/echo-ilovech3ss/cutcraft")
            .header("X-Title", "CutCraft");
    }

    let resp = req.send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("HTTP {}: {}", status, truncate(&text, 240));
    }

    let body: Value = serde_json::from_str(&text)?;
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .or_else(|| {
            body["choices"][0]["message"]["content"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
        })
        .unwrap_or_default();

    Ok(content)
}

async fn call_anthropic(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<String> {
    if api_key.is_empty() {
        anyhow::bail!("Anthropic API key is required");
    }
    let base = preset.base_url.trim().trim_end_matches('/');
    let url = if base.ends_with("/messages") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{}/messages", base)
    } else {
        format!("{}/v1/messages", base)
    };

    let mut content_blocks = Vec::new();
    if preset.supports_vision {
        for path in image_paths.iter().take(6) {
            if let Some(b64) = read_image_base64(path) {
                content_blocks.push(json!({
                    "type": "image",
                    "source": {
                        "type": "base64",
                        "media_type": "image/jpeg",
                        "data": b64
                    }
                }));
            }
        }
    }
    content_blocks.push(json!({ "type": "text", "text": user_prompt }));

    let payload = json!({
        "model": preset.model_name,
        "max_tokens": max_tokens,
        "temperature": 0.25,
        "system": system_prompt,
        "messages": [
            { "role": "user", "content": content_blocks }
        ]
    });

    let resp = client
        .post(&url)
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&payload)
        .send()
        .await?;

    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("Anthropic HTTP {}: {}", status, truncate(&text, 240));
    }

    let body: Value = serde_json::from_str(&text)?;
    let out = body["content"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    Ok(out)
}

async fn call_gemini(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<String> {
    if api_key.is_empty() {
        anyhow::bail!("Gemini API key is required");
    }
    let base = preset.base_url.trim().trim_end_matches('/');
    let url = format!(
        "{}/v1beta/models/{}:generateContent?key={}",
        base,
        preset.model_name.trim_start_matches("models/"),
        urlencoding::encode(api_key)
    );

    let mut parts = vec![json!({ "text": user_prompt })];
    if preset.supports_vision {
        for path in image_paths.iter().take(6) {
            if let Some(b64) = read_image_base64(path) {
                parts.push(json!({
                    "inline_data": {
                        "mime_type": "image/jpeg",
                        "data": b64
                    }
                }));
            }
        }
    }

    let payload = json!({
        "system_instruction": { "parts": [{ "text": system_prompt }] },
        "contents": [{ "role": "user", "parts": parts }],
        "generationConfig": {
            "temperature": 0.25,
            "maxOutputTokens": max_tokens
        }
    });

    let resp = client.post(&url).json(&payload).send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("Gemini HTTP {}: {}", status, truncate(&text, 240));
    }

    let body: Value = serde_json::from_str(&text)?;
    let out = body["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    Ok(out)
}

/// Tests connectivity to any user-configured model/endpoint.
pub async fn test_model_connection(preset: &ModelPreset, api_key: &str) -> ConnectionTestResult {
    let t0 = Instant::now();
    if preset.provider_kind == ProviderKind::Deterministic {
        return ConnectionTestResult {
            ok: true,
            latency_ms: 0,
            reply: Some("Deterministic Rust engine is always ready offline.".into()),
            error: None,
        };
    }

    match call_llm_raw(
        preset,
        api_key,
        "Reply with exactly: OK",
        "ping",
        &[],
        16,
        15,
    )
    .await
    {
        Ok(reply) => ConnectionTestResult {
            ok: true,
            latency_ms: t0.elapsed().as_millis(),
            reply: Some(truncate(reply.trim(), 80)),
            error: None,
        },
        Err(e) => ConnectionTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_millis(),
            reply: None,
            error: Some(e.to_string()),
        },
    }
}

/// Fetches available model IDs from any OpenAI-compatible or Gemini endpoint.
pub async fn discover_remote_models(
    provider_kind: &ProviderKind,
    base_url: &str,
    api_key: &str,
) -> anyhow::Result<Vec<String>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()?;
    let base = base_url.trim().trim_end_matches('/');

    match provider_kind {
        ProviderKind::Deterministic => Ok(vec!["deterministic".into()]),
        ProviderKind::Anthropic => Ok(vec![
            "claude-opus-4-1-20250805".into(),
            "claude-sonnet-4-20250514".into(),
            "claude-3-7-sonnet-20250219".into(),
            "claude-3-5-haiku-20241022".into(),
        ]),
        ProviderKind::Gemini => {
            let url = format!("{}/v1beta/models?key={}", base, urlencoding::encode(api_key));
            let resp = client.get(&url).send().await?;
            if !resp.status().is_success() {
                anyhow::bail!("Gemini list models HTTP {}", resp.status());
            }
            let body: Value = resp.json().await?;
            let list = body["models"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m["name"].as_str())
                        .map(|n| n.trim_start_matches("models/").to_string())
                        .filter(|n| n.contains("gemini"))
                        .take(40)
                        .collect()
                })
                .unwrap_or_default();
            Ok(list)
        }
        ProviderKind::OpenaiCompatible => {
            let url = format!("{}/models", base);
            let mut req = client.get(&url);
            if !api_key.trim().is_empty() {
                req = req.bearer_auth(api_key.trim());
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                anyhow::bail!("Models endpoint HTTP {}", resp.status());
            }
            let body: Value = resp.json().await?;
            let mut ids: Vec<String> = body["data"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m["id"].as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            ids.sort();
            ids.truncate(80);
            Ok(ids)
        }
    }
}

/// Phase 1 planner: picks the skill + initial sequence plan before media execution.
pub async fn plan_request(
    req: &ChatRunRequest,
    skills: &[SkillManifest],
    config: &AppConfig,
) -> AgentDecision {
    let explicit_skill = resolve_explicit_skill(req, skills);
    let preset = config.active_preset(req.model.as_deref());
    let api_key = config.resolve_api_key(&preset);

    if preset.provider_kind == ProviderKind::Deterministic
        || preset.intelligence_mode == IntelligenceMode::Off
    {
        let skill = explicit_skill.unwrap_or_else(|| heuristic_pick_skill(req, skills));
        return AgentDecision {
            skill_id: skill.id.clone(),
            assistant_intro: format!(
                "Running {} on the deterministic Rust media engine.",
                skill.name
            ),
            plan_json: None,
        };
    }

    let skill_catalog: String = skills
        .iter()
        .map(|s| format!("- {} ({}): {}", s.id, s.slash_command, s.description))
        .collect::<Vec<_>>()
        .join("\n");

    let active_skill_notes = explicit_skill
        .map(|s| {
            let truncated: String = s.instructions_markdown.chars().take(1200).collect();
            format!("\nActive skill instructions ({}):\n{}\n", s.name, truncated)
        })
        .unwrap_or_default();

    let system_prompt = format!(
        "You are CutCraft's editing planner driving a frame-accurate Rust Premiere Pro engine.\n\
         Available skills:\n{skill_catalog}\n{active_skill_notes}\n\
         Respond ONLY with valid JSON (no markdown fences):\n\
         {{\"skill_id\":\"...\",\"sequence_name\":\"Short_Safe_Name\",\"assistant_intro\":\"1 concise sentence\",\"scenes\":[\"optional storyboard beats\"]}}"
    );

    match call_llm_raw(&preset, api_key, &system_prompt, &req.message, &[], 500, 18).await {
        Ok(raw) => match extract_json_object(&raw) {
            Ok(parsed) => {
                let chosen = parsed["skill_id"].as_str().unwrap_or("");
                let final_id = explicit_skill
                    .map(|s| s.id.clone())
                    .or_else(|| {
                        skills
                            .iter()
                            .find(|s| s.id == chosen || s.slash_command == chosen)
                            .map(|s| s.id.clone())
                    })
                    .unwrap_or_else(|| heuristic_pick_skill(req, skills).id.clone());

                let intro = parsed["assistant_intro"]
                    .as_str()
                    .unwrap_or("Starting timeline pipeline.")
                    .to_string();

                AgentDecision {
                    skill_id: final_id,
                    assistant_intro: intro,
                    plan_json: Some(parsed),
                }
            }
            Err(_) => fallback_decision(explicit_skill, req, skills, &preset, "non-JSON reply"),
        },
        Err(err) => fallback_decision(explicit_skill, req, skills, &preset, &err.to_string()),
    }
}

/// Phase 2 Smart Director pass (for smart frontier models like Claude / Gemini / GPT / DeepSeek):
/// Feeds the real Rust shot/beat/caption telemetry + extracted shot keyframes to the LLM so the
/// model actively architects per-shot motion curves, transitions, V2 accents, and captions!
pub async fn direct_timeline(
    req: &ChatRunRequest,
    analysis: &ReferenceAnalysis,
    config: &AppConfig,
) -> Option<DirectorEditPlan> {
    let preset = config.active_preset(req.model.as_deref());
    if preset.provider_kind == ProviderKind::Deterministic
        || preset.intelligence_mode != IntelligenceMode::Director
    {
        return None;
    }

    let api_key = config.resolve_api_key(&preset);
    let shots_summary: Vec<Value> = analysis
        .shots
        .iter()
        .take(36)
        .map(|s| {
            json!({
                "shot_index": s.index,
                "start_sec": s.start_sec,
                "end_sec": s.end_sec,
                "duration_sec": s.duration_sec,
                "detected_motion": s.motion_type,
                "framing": s.framing
            })
        })
        .collect();

    let keyframes: Vec<String> = analysis
        .shots
        .iter()
        .filter_map(|s| s.keyframe_path.clone())
        .take(6)
        .collect();

    let system_prompt = "You are a senior Premiere Pro short-form film editor and creative director.\n\
        You are given frame-accurate Rust telemetry (shots, BPM, beats, captions) and sample shot keyframes.\n\
        Design an intentional, high-retention edit by returning ONLY valid JSON matching:\n\
        {\n\
          \"sequence_name\": \"Descriptive_Sequence_Name\",\n\
          \"director_notes\": \"1-2 sentences describing pacing and visual direction\",\n\
          \"shot_overrides\": [\n\
            {\n\
              \"shot_index\": 0,\n\
              \"keep\": true,\n\
              \"clip_label\": \"Hook_Opener\",\n\
              \"motion_preset\": \"zoom_in | zoom_out | punch_in | pan_left | pan_right | static\",\n\
              \"start_scale\": 100.0,\n\
              \"end_scale\": 110.0,\n\
              \"transition\": \"none | cross_dissolve | dip_to_black\",\n\
              \"add_v2_accent\": false,\n\
              \"comment\": \"why this cut works\"\n\
            }\n\
          ]\n\
        }";

    let user_prompt = format!(
        "User direction: {}\n\nVideo: {}x{} @ {:.2}fps, duration {:.2}s, BPM {:.1}, {} beats, {} captions.\nDetected shots:\n{}",
        req.message,
        analysis.probe.width,
        analysis.probe.height,
        analysis.probe.fps,
        analysis.probe.duration_sec,
        analysis.audio.bpm,
        analysis.audio.beats_sec.len(),
        analysis.captions.len(),
        serde_json::to_string(&shots_summary).unwrap_or_default()
    );

    match call_llm_raw(
        &preset,
        api_key,
        system_prompt,
        &user_prompt,
        &keyframes,
        1600,
        35,
    )
    .await
    {
        Ok(raw) => match extract_json_object(&raw) {
            Ok(val) => serde_json::from_value::<DirectorEditPlan>(val).ok(),
            Err(e) => {
                tracing::warn!("Director LLM returned non-JSON ({})", e);
                None
            }
        },
        Err(e) => {
            tracing::info!("Director LLM skipped ({}) — using deterministic Rust assembly", e);
            None
        }
    }
}

fn fallback_decision(
    explicit_skill: Option<&SkillManifest>,
    req: &ChatRunRequest,
    skills: &[SkillManifest],
    preset: &ModelPreset,
    reason: &str,
) -> AgentDecision {
    let skill = explicit_skill.unwrap_or_else(|| heuristic_pick_skill(req, skills));
    AgentDecision {
        skill_id: skill.id.clone(),
        assistant_intro: format!(
            "{} unavailable ({}) — executing {} on the deterministic Rust pipeline.",
            preset.label,
            truncate(reason, 60),
            skill.name
        ),
        plan_json: None,
    }
}

fn resolve_explicit_skill<'a>(
    req: &ChatRunRequest,
    skills: &'a [SkillManifest],
) -> Option<&'a SkillManifest> {
    if let Some(id) = &req.skill_id {
        if let Some(s) = skills.iter().find(|s| &s.id == id || &s.slash_command == id) {
            return Some(s);
        }
    }
    let lower = req.message.to_lowercase();
    for s in skills {
        if lower.contains(&s.slash_command.to_lowercase()) {
            return Some(s);
        }
    }
    None
}

fn heuristic_pick_skill<'a>(
    req: &ChatRunRequest,
    skills: &'a [SkillManifest],
) -> &'a SkillManifest {
    let lower = req.message.to_lowercase();
    let target = if lower.contains("silence") || lower.contains("clean") || lower.contains("dead air") {
        "smart-clean"
    } else if lower.contains("caption") || lower.contains("subtitle") || lower.contains("srt") {
        "auto-captions"
    } else if lower.contains("match cut") || lower.contains("match-cut") {
        "match-cut"
    } else if lower.contains("craftee") || lower.contains("roblox") || lower.contains("story") {
        "craftee-flims-template"
    } else {
        "reel-recreate"
    };

    skills
        .iter()
        .find(|s| s.id == target)
        .or_else(|| skills.first())
        .expect("At least one built-in skill must exist")
}

fn read_image_base64(path: &str) -> Option<String> {
    let bytes = std::fs::read(Path::new(path)).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn extract_json_object(raw: &str) -> anyhow::Result<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
        return Ok(v);
    }
    if let (Some(start), Some(end)) = (raw.find('{'), raw.rfind('}')) {
        if end > start {
            return Ok(serde_json::from_str::<Value>(&raw[start..=end])?);
        }
    }
    anyhow::bail!("Model did not return parseable JSON")
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}
