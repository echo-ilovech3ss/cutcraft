use crate::config::AppConfig;
use crate::models::{ChatRunRequest, SkillManifest};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct AgentDecision {
    pub skill_id: String,
    pub assistant_intro: String,
    pub plan_json: Option<Value>,
}

/// Thin, small-model-friendly agent orchestrator designed specifically for local MoEs
/// like Qwen 4 35B A3B, GPT-OSS 120B, Ollama, and LM Studio.
///
/// Design principle:
/// 1. Explicit `/skill` or `skill_id` ALWAYS wins (zero hallucinated tool routing).
/// 2. Small LLM receives a compact prompt (<600 tokens) and returns strict JSON only
///    (sequence_name, skill_id, scenes, pacing_notes) — NEVER raw XML or frame numbers.
/// 3. If the local LLM server isn't running or times out, seamlessly degrades to deterministic
///    Rust routing so the user's edit never stalls.
pub async fn plan_request(
    req: &ChatRunRequest,
    skills: &[SkillManifest],
    config: &AppConfig,
) -> AgentDecision {
    let explicit_skill = resolve_explicit_skill(req, skills);
    let preset = config.active_preset(req.model.as_deref());

    // Deterministic-only mode or empty base_url
    if preset.base_url.trim().is_empty() || preset.id == "deterministic-rust" {
        let skill = explicit_skill.unwrap_or_else(|| heuristic_pick_skill(req, skills));
        return AgentDecision {
            skill_id: skill.id.clone(),
            assistant_intro: format!(
                "Running **{}** (`{}`) with the deterministic Rust media engine.",
                skill.name, skill.slash_command
            ),
            plan_json: None,
        };
    }

    // Attempt lightweight JSON planning call against local/hosted OpenAI-compatible model
    match call_compact_llm(req, explicit_skill, skills, &preset, &config.api_key).await {
        Ok((chosen_id, intro, plan_json)) => {
            let final_id = explicit_skill
                .map(|s| s.id.clone())
                .or_else(|| {
                    skills
                        .iter()
                        .find(|s| s.id == chosen_id || s.slash_command == chosen_id)
                        .map(|s| s.id.clone())
                })
                .unwrap_or_else(|| heuristic_pick_skill(req, skills).id.clone());

            AgentDecision {
                skill_id: final_id,
                assistant_intro: intro,
                plan_json: Some(plan_json),
            }
        }
        Err(err) => {
            tracing::info!(
                "LLM '{}' unavailable ({}) — falling back to deterministic Rust engine",
                preset.label,
                err
            );
            let skill = explicit_skill.unwrap_or_else(|| heuristic_pick_skill(req, skills));
            AgentDecision {
                skill_id: skill.id.clone(),
                assistant_intro: format!(
                    "Model `{}` offline — running **{}** directly on the deterministic Rust pipeline.",
                    preset.label, skill.name
                ),
                plan_json: None,
            }
        }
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

async fn call_compact_llm(
    req: &ChatRunRequest,
    explicit_skill: Option<&SkillManifest>,
    skills: &[SkillManifest],
    preset: &crate::config::ModelPreset,
    api_key: &str,
) -> anyhow::Result<(String, String, Value)> {
    let skill_catalog: String = skills
        .iter()
        .map(|s| format!("- {} ({}): {}", s.id, s.slash_command, s.description))
        .collect::<Vec<_>>()
        .join("\n");

    let active_skill_notes = explicit_skill
        .map(|s| {
            let truncated: String = s.instructions_markdown.chars().take(1200).collect();
            format!("\nACTIVE SKILL INSTRUCTIONS ({}):\n{}\n", s.name, truncated)
        })
        .unwrap_or_default();

    let system_prompt = format!(
        "You are CutCraft, a concise video-editing planner driving a deterministic Rust Premiere Pro engine.\n\
         Available skills:\n{skill_catalog}\n{active_skill_notes}\n\
         Respond ONLY with valid JSON (no markdown fences) matching:\n\
         {{\"skill_id\":\"...\",\"sequence_name\":\"Short_Safe_Name\",\"assistant_intro\":\"1 short sentence\",\"scenes\":[\"optional scene beats\"]}}"
    );

    let url = format!("{}/chat/completions", preset.base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()?;

    let payload = json!({
        "model": preset.model_name,
        "temperature": 0.2,
        "max_tokens": 350,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": req.message }
        ]
    });

    let mut http = client.post(&url).json(&payload);
    if !api_key.trim().is_empty() {
        http = http.bearer_auth(api_key);
    }

    let resp = http.send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {}", resp.status());
    }

    let body: Value = resp.json().await?;
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("{}");

    let parsed = extract_json_object(content)?;
    let skill_id = parsed["skill_id"]
        .as_str()
        .unwrap_or("reel-recreate")
        .to_string();
    let intro = parsed["assistant_intro"]
        .as_str()
        .unwrap_or("Starting your video edit workflow.")
        .to_string();

    Ok((skill_id, intro, parsed))
}

/// Resilient JSON extractor for small/local models that occasionally wrap JSON in ```json fences.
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
