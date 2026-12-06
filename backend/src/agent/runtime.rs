use crate::config::{AppConfig, IntelligenceMode, ModelPreset, ProviderKind};
use crate::models::{ChatRunRequest, ReferenceAnalysis, SkillManifest};
use crate::usage::{UsageEvent, UsageTracker};
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;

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
    #[serde(default)]
    pub motion_preset: Option<String>,
    #[serde(default)]
    pub start_scale: Option<f64>,
    #[serde(default)]
    pub end_scale: Option<f64>,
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

/// Token-efficient curation plan from a compact ~300-token Rust ClipSheet.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CuratedEditPlan {
    #[serde(default)]
    pub sequence_name: Option<String>,
    #[serde(default)]
    pub selected_indices: Vec<usize>,
    #[serde(default)]
    pub director_notes: Option<String>,
    #[serde(default)]
    pub target_duration_sec: Option<f64>,
    #[serde(default)]
    pub hook_captions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: u128,
    pub reply: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub usage: Option<LlmUsageMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LlmUsageMetrics {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub thinking_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub resolved_model: Option<String>,
}

pub struct LlmCallOutput {
    pub text: String,
    pub usage: LlmUsageMetrics,
}

/// Universal LLM dispatcher supporting:
/// - CLI headless print-mode subscriptions: `agy -p`, `claude -p`, `gemini -p`
/// - HTTP APIs: OpenAI-compatible (OpenAI, OpenRouter, DeepSeek, Groq, Ollama, LM Studio, proxies),
///   Anthropic native (`/v1/messages`), Google Gemini native (`generateContent`).
pub async fn call_llm_tracked(
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
    timeout_secs: u64,
    phase: &str,
    job_id: Option<String>,
    usage_tracker: Option<&UsageTracker>,
) -> anyhow::Result<LlmCallOutput> {
    let t0 = Instant::now();
    let res = call_llm_inner(
        preset,
        api_key,
        system_prompt,
        user_prompt,
        image_paths,
        max_tokens,
        timeout_secs,
    )
    .await;

    let dur_ms = t0.elapsed().as_millis() as u64;
    if let Some(tracker) = usage_tracker {
        let provider_str = format!("{:?}", preset.provider_kind).to_lowercase();
        match &res {
            Ok(out) => {
                tracker
                    .record(UsageEvent {
                        timestamp: Utc::now(),
                        job_id,
                        preset_id: preset.id.clone(),
                        provider_kind: provider_str,
                        model_name: out
                            .usage
                            .resolved_model
                            .clone()
                            .unwrap_or_else(|| preset.model_name.clone()),
                        reasoning_effort: preset.reasoning_effort.clone(),
                        phase: phase.to_string(),
                        input_tokens: out.usage.input_tokens,
                        output_tokens: out.usage.output_tokens,
                        thinking_tokens: out.usage.thinking_tokens,
                        cache_read_tokens: out.usage.cache_read_tokens,
                        cache_write_tokens: out.usage.cache_write_tokens,
                        cost_usd: out.usage.cost_usd,
                        duration_ms: dur_ms,
                        ok: true,
                    })
                    .await;
            }
            Err(_) => {
                tracker
                    .record(UsageEvent {
                        timestamp: Utc::now(),
                        job_id,
                        preset_id: preset.id.clone(),
                        provider_kind: provider_str,
                        model_name: preset.model_name.clone(),
                        reasoning_effort: preset.reasoning_effort.clone(),
                        phase: phase.to_string(),
                        input_tokens: 0,
                        output_tokens: 0,
                        thinking_tokens: 0,
                        cache_read_tokens: 0,
                        cache_write_tokens: 0,
                        cost_usd: 0.0,
                        duration_ms: dur_ms,
                        ok: false,
                    })
                    .await;
            }
        }
    }

    res
}

async fn call_llm_inner(
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    match preset.provider_kind {
        ProviderKind::Deterministic => anyhow::bail!("Deterministic preset makes no LLM calls"),
        ProviderKind::AgyCli => {
            call_agy_cli(preset, system_prompt, user_prompt, timeout_secs).await
        }
        ProviderKind::ClaudeCli => {
            call_claude_cli(preset, system_prompt, user_prompt, timeout_secs).await
        }
        ProviderKind::GeminiCli => {
            call_gemini_cli(preset, system_prompt, user_prompt, timeout_secs).await
        }
        ProviderKind::OpenaiCompatible => {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(timeout_secs))
                .build()?;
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
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(timeout_secs))
                .build()?;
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
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(timeout_secs))
                .build()?;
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

// =========================================================================
// CLI Headless Print-Mode Providers (`agy -p`, `claude -p`, `gemini -p`)
// =========================================================================

async fn call_agy_cli(
    preset: &ModelPreset,
    system_prompt: &str,
    user_prompt: &str,
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    let combined = format!("{}\n\nUSER REQUEST:\n{}", system_prompt, user_prompt);
    let effort = normalize_agy_effort(&preset.reasoning_effort);

    let mut cmd = Command::new("agy");
    scrub_t3_sandbox_env(&mut cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-p")
        .arg(&combined)
        .arg("--output-format")
        .arg("json")
        .arg("--disable-slash-commands")
        .arg("--effort")
        .arg(effort);

    let model = preset.model_name.trim();
    if !model.is_empty() && model != "default" && model != "auto" {
        cmd.arg("--model").arg(model);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("agy -p timed out after {}s", timeout_secs))??;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        anyhow::bail!("agy -p failed: {}", truncate(&msg, 240));
    }

    // Parse agy JSON output if structured, else treat as plain text
    if let Ok(v) = serde_json::from_str::<Value>(&stdout) {
        let text = v["result"]
            .as_str()
            .or_else(|| v["response"].as_str())
            .or_else(|| v["text"].as_str())
            .or_else(|| v["content"].as_str())
            .unwrap_or(&stdout)
            .to_string();
        let in_tok = v["usage"]["input_tokens"]
            .as_u64()
            .or_else(|| v["usage"]["prompt_tokens"].as_u64())
            .unwrap_or_else(|| estimate_tokens(&combined));
        let out_tok = v["usage"]["output_tokens"]
            .as_u64()
            .or_else(|| v["usage"]["completion_tokens"].as_u64())
            .unwrap_or_else(|| estimate_tokens(&text));
        let think_tok = v["usage"]["thinking_tokens"]
            .as_u64()
            .or_else(|| v["usage"]["thoughts_tokens"].as_u64())
            .unwrap_or(0);
        let cost = v["total_cost_usd"].as_f64().unwrap_or(0.0);
        return Ok(LlmCallOutput {
            text,
            usage: LlmUsageMetrics {
                input_tokens: in_tok,
                output_tokens: out_tok,
                thinking_tokens: think_tok,
                cache_read_tokens: v["usage"]["cache_read_tokens"]
                    .as_u64()
                    .or_else(|| v["usage"]["cache_read_input_tokens"].as_u64())
                    .unwrap_or(0),
                cache_write_tokens: 0,
                cost_usd: cost,
                resolved_model: Some(preset.model_name.clone()),
            },
        });
    }

    Ok(LlmCallOutput {
        usage: LlmUsageMetrics {
            input_tokens: estimate_tokens(&combined),
            output_tokens: estimate_tokens(&stdout),
            resolved_model: Some(preset.model_name.clone()),
            ..Default::default()
        },
        text: stdout,
    })
}

async fn call_claude_cli(
    preset: &ModelPreset,
    system_prompt: &str,
    user_prompt: &str,
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    let effort = match preset.reasoning_effort.to_lowercase().as_str() {
        "low" => "low",
        "medium" => "medium",
        "max" | "xhigh" => "max",
        _ => "high",
    };

    let mut cmd = Command::new("claude");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-p")
        .arg(user_prompt)
        .arg("--append-system-prompt")
        .arg(system_prompt)
        .arg("--output-format")
        .arg("json")
        .arg("--effort")
        .arg(effort);

    let model = preset.model_name.trim();
    if !model.is_empty() && model != "default" && model != "auto" {
        cmd.arg("--model").arg(model);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("claude -p timed out after {}s", timeout_secs))??;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        anyhow::bail!("claude -p failed: {}", truncate(&msg, 240));
    }

    let v: Value = serde_json::from_str(&stdout)
        .map_err(|_| anyhow::anyhow!("claude -p non-JSON output: {}", truncate(&stdout, 180)))?;

    if v["is_error"].as_bool().unwrap_or(false) {
        anyhow::bail!(
            "claude -p error: {}",
            v["result"].as_str().unwrap_or("unknown error")
        );
    }

    let text = v["result"].as_str().unwrap_or("").to_string();
    let u = &v["usage"];
    let resolved_model = v["modelUsage"]
        .as_object()
        .and_then(|m| {
            // Prefer primary non-haiku model if present
            m.keys()
                .find(|k| !k.contains("haiku"))
                .or_else(|| m.keys().next())
                .cloned()
        })
        .or_else(|| Some(preset.model_name.clone()));

    let usage = LlmUsageMetrics {
        input_tokens: u["input_tokens"].as_u64().unwrap_or(0)
            + u["cache_read_input_tokens"].as_u64().unwrap_or(0)
            + u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        output_tokens: u["output_tokens"].as_u64().unwrap_or(0),
        thinking_tokens: u["output_tokens_details"]["thinking_tokens"]
            .as_u64()
            .unwrap_or(0),
        cache_read_tokens: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
        cache_write_tokens: u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        cost_usd: v["total_cost_usd"].as_f64().unwrap_or(0.0),
        resolved_model,
    };

    Ok(LlmCallOutput { text, usage })
}

async fn call_gemini_cli(
    preset: &ModelPreset,
    system_prompt: &str,
    user_prompt: &str,
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    let combined = format!("{}\n\nUSER REQUEST:\n{}", system_prompt, user_prompt);
    let model = preset.model_name.trim();

    // On Windows npm installs `gemini.cmd` / `gemini.ps1`, so invoke via cmd /C for reliability
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "gemini"]);
        c
    } else {
        Command::new("gemini")
    };

    scrub_t3_sandbox_env(&mut cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-p")
        .arg(&combined)
        .arg("-o")
        .arg("json");

    if !model.is_empty() && model != "default" && model != "auto" {
        cmd.arg("-m").arg(model);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| anyhow::anyhow!("gemini -p timed out after {}s", timeout_secs))??;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        let msg = if !stderr.is_empty() { stderr } else { stdout };
        anyhow::bail!("gemini -p failed: {}", truncate(&msg, 240));
    }

    if let Ok(v) = extract_json_object(&stdout) {
        let text = v["response"]
            .as_str()
            .or_else(|| v["result"].as_str())
            .unwrap_or(&stdout)
            .to_string();
        let mut in_tok = 0u64;
        let mut out_tok = 0u64;
        let mut think_tok = 0u64;
        if let Some(models_obj) = v["stats"]["models"].as_object() {
            for (_k, mv) in models_obj {
                in_tok += mv["tokens"]["input"].as_u64().unwrap_or(0);
                out_tok += mv["tokens"]["candidates"].as_u64().unwrap_or(0);
                think_tok += mv["tokens"]["thoughts"].as_u64().unwrap_or(0);
            }
        }
        return Ok(LlmCallOutput {
            text,
            usage: LlmUsageMetrics {
                input_tokens: if in_tok > 0 { in_tok } else { estimate_tokens(&combined) },
                output_tokens: if out_tok > 0 { out_tok } else { estimate_tokens(&stdout) },
                thinking_tokens: think_tok,
                resolved_model: Some(preset.model_name.clone()),
                ..Default::default()
            },
        });
    }

    Ok(LlmCallOutput {
        usage: LlmUsageMetrics {
            input_tokens: estimate_tokens(&combined),
            output_tokens: estimate_tokens(&stdout),
            resolved_model: Some(preset.model_name.clone()),
            ..Default::default()
        },
        text: stdout,
    })
}

fn normalize_agy_effort(s: &str) -> &'static str {
    match s.to_lowercase().as_str() {
        "low" => "low",
        "medium" => "medium",
        "xhigh" => "xhigh",
        "max" => "max",
        _ => "high",
    }
}

/// If CutCraft was launched from inside a T3 Code agent shell, scrub the inherited
/// T3 sandbox env vars so `agy -p` and `gemini -p` use the user's real CLI login.
fn scrub_t3_sandbox_env(cmd: &mut Command) {
    let is_t3_sandbox = std::env::var("GEMINI_HOME")
        .map(|v| v.contains(".t3"))
        .unwrap_or(false)
        || std::env::var("ANTIGRAVITY_APP_DATA_DIR")
            .map(|v| v.contains(".t3"))
            .unwrap_or(false);

    if is_t3_sandbox {
        for key in [
            "GEMINI_HOME",
            "ANTIGRAVITY_APP_DATA_DIR",
            "ANTIGRAVITY_AGENT",
            "ANTIGRAVITY_LS_ADDRESS",
            "ANTIGRAVITY_LS_VERSION",
            "ANTIGRAVITY_CSRF_TOKEN",
            "ANTIGRAVITY_CONVERSATION_ID",
            "ANTIGRAVITY_TRAJECTORY_ID",
            "ANTIGRAVITY_SOURCE_METADATA",
            "ANTIGRAVITY_AGENTAPI_EXE",
            "AGY_ACP_FORCE_FILE_STORAGE",
            "SSH_CONNECTION",
        ] {
            cmd.env_remove(key);
        }
    }
}

// =========================================================================
// HTTP API Providers (OpenAI-compatible, Anthropic Native, Gemini Native)
// =========================================================================

async fn call_openai_compat(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<LlmCallOutput> {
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

    let mut payload = json!({
        "model": preset.model_name,
        "temperature": 0.25,
        "max_tokens": max_tokens,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_content }
        ]
    });

    if base.contains("openrouter.ai") {
        payload["reasoning"] = json!({ "effort": preset.reasoning_effort });
    }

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

    let u = &body["usage"];
    let in_tok = u["prompt_tokens"].as_u64().unwrap_or(0);
    let out_tok = u["completion_tokens"].as_u64().unwrap_or(0);
    let think_tok = u["completion_tokens_details"]["reasoning_tokens"]
        .as_u64()
        .unwrap_or(0);
    let cost = u["cost"].as_f64().unwrap_or_else(|| estimate_cost_usd(&preset.model_name, in_tok, out_tok));

    Ok(LlmCallOutput {
        text: content,
        usage: LlmUsageMetrics {
            input_tokens: in_tok,
            output_tokens: out_tok,
            thinking_tokens: think_tok,
            cache_read_tokens: u["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0),
            cache_write_tokens: 0,
            cost_usd: cost,
            resolved_model: body["model"].as_str().map(|s| s.to_string()),
        },
    })
}

async fn call_anthropic(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<LlmCallOutput> {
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

    let u = &body["usage"];
    let in_tok = u["input_tokens"].as_u64().unwrap_or(0);
    let out_tok = u["output_tokens"].as_u64().unwrap_or(0);
    Ok(LlmCallOutput {
        text: out,
        usage: LlmUsageMetrics {
            input_tokens: in_tok,
            output_tokens: out_tok,
            thinking_tokens: 0,
            cache_read_tokens: u["cache_read_input_tokens"].as_u64().unwrap_or(0),
            cache_write_tokens: u["cache_creation_input_tokens"].as_u64().unwrap_or(0),
            cost_usd: estimate_cost_usd(&preset.model_name, in_tok, out_tok),
            resolved_model: body["model"].as_str().map(|s| s.to_string()),
        },
    })
}

async fn call_gemini(
    client: &reqwest::Client,
    preset: &ModelPreset,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_paths: &[String],
    max_tokens: u32,
) -> anyhow::Result<LlmCallOutput> {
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

    let meta = &body["usageMetadata"];
    let in_tok = meta["promptTokenCount"].as_u64().unwrap_or(0);
    let out_tok = meta["candidatesTokenCount"].as_u64().unwrap_or(0);
    let think_tok = meta["thoughtsTokenCount"].as_u64().unwrap_or(0);
    Ok(LlmCallOutput {
        text: out,
        usage: LlmUsageMetrics {
            input_tokens: in_tok,
            output_tokens: out_tok,
            thinking_tokens: think_tok,
            cost_usd: estimate_cost_usd(&preset.model_name, in_tok, out_tok + think_tok),
            resolved_model: Some(preset.model_name.clone()),
            ..Default::default()
        },
    })
}

/// Tests connectivity to any user-configured HTTP or CLI model/endpoint and records usage.
pub async fn test_model_connection(
    preset: &ModelPreset,
    api_key: &str,
    usage_tracker: Option<&UsageTracker>,
) -> ConnectionTestResult {
    let t0 = Instant::now();
    if preset.provider_kind == ProviderKind::Deterministic {
        return ConnectionTestResult {
            ok: true,
            latency_ms: 0,
            reply: Some("Deterministic Rust engine is always ready offline.".into()),
            error: None,
            usage: None,
        };
    }

    match call_llm_tracked(
        preset,
        api_key,
        "Reply with exactly: OK",
        "ping",
        &[],
        24,
        35,
        "test",
        None,
        usage_tracker,
    )
    .await
    {
        Ok(out) => ConnectionTestResult {
            ok: true,
            latency_ms: t0.elapsed().as_millis(),
            reply: Some(truncate(out.text.trim(), 80)),
            error: None,
            usage: Some(out.usage),
        },
        Err(e) => ConnectionTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_millis(),
            reply: None,
            error: Some(e.to_string()),
            usage: None,
        },
    }
}

/// Fetches available model IDs from any OpenAI-compatible, Gemini, Anthropic, or CLI provider.
pub async fn discover_remote_models(
    provider_kind: &ProviderKind,
    base_url: &str,
    api_key: &str,
) -> anyhow::Result<Vec<String>> {
    match provider_kind {
        ProviderKind::Deterministic => Ok(vec!["deterministic".into()]),
        ProviderKind::AgyCli => {
            // Try `agy models` live; fallback to known Antigravity model IDs if not signed in yet
            let mut cmd = Command::new("agy");
            scrub_t3_sandbox_env(&mut cmd);
            if let Ok(out) = cmd
                .arg("models")
                .stdin(Stdio::null())
                .output()
                .await
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout);
                    let parsed: Vec<String> = s
                        .lines()
                        .filter_map(|l| l.split_whitespace().next())
                        .filter(|tok| tok.contains('-') && !tok.starts_with('-'))
                        .map(|t| t.to_string())
                        .collect();
                    if !parsed.is_empty() {
                        return Ok(parsed);
                    }
                }
            }
            Ok(vec![
                "gemini-4-hydrogen-high".into(),
                "gemini-4-hydrogen-xhigh".into(),
                "gemini-4-hydrogen-medium".into(),
                "gemini-4-hydrogen-low".into(),
            ])
        }
        ProviderKind::ClaudeCli => Ok(vec![
            "default".into(),
            "opus".into(),
            "sonnet".into(),
            "haiku".into(),
        ]),
        ProviderKind::GeminiCli => Ok(vec![
            "gemini-4-hydrogen".into(),
            "gemini-4-neon".into(),
            "gemini-2.5-pro".into(),
            "gemini-2.5-flash".into(),
            "auto".into(),
        ]),
        ProviderKind::Anthropic => Ok(vec![
            "claude-opus-4-1-20250805".into(),
            "claude-sonnet-4-20250514".into(),
            "claude-3-7-sonnet-20250219".into(),
            "claude-3-5-haiku-20241022".into(),
        ]),
        ProviderKind::Gemini => {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .build()?;
            let base = base_url.trim().trim_end_matches('/');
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
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .build()?;
            let base = base_url.trim().trim_end_matches('/');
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
    usage_tracker: Option<&UsageTracker>,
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

    match call_llm_tracked(
        &preset,
        api_key,
        &system_prompt,
        &req.message,
        &[],
        500,
        35,
        "plan",
        None,
        usage_tracker,
    )
    .await
    {
        Ok(out) => match extract_json_object(&out.text) {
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

/// Phase 2 Smart Director pass (for frontier models & high-reasoning CLI providers).
pub async fn direct_timeline(
    req: &ChatRunRequest,
    analysis: &ReferenceAnalysis,
    config: &AppConfig,
    job_id: &str,
    usage_tracker: Option<&UsageTracker>,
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

    match call_llm_tracked(
        &preset,
        api_key,
        system_prompt,
        &user_prompt,
        &keyframes,
        1800,
        60,
        "director",
        Some(job_id.to_string()),
        usage_tracker,
    )
    .await
    {
        Ok(out) => match extract_json_object(&out.text) {
            Ok(val) => serde_json::from_value::<DirectorEditPlan>(val).ok(),
            Err(e) => {
                tracing::warn!("Director LLM returned non-JSON ({})", e);
                None
            }
        },
        Err(e) => {
            tracing::info!(
                "Director LLM skipped ({}) — using deterministic Rust assembly",
                e
            );
            None
        }
    }
}

/// Ultra-token-efficient human-style edit curator:
/// Receives ONLY the compact ~300-token Rust ClipSheet + audio BPM/beat-drop map
/// and picks exact hero shot indices, order, pacing, and hook captions for
/// movie edits (e.g. Lanterns), horror edits, dark psychology, and AI POV Shorts.
pub async fn curate_clip_sheet(
    req: &ChatRunRequest,
    shot_sheet_text: &str,
    style_preset: &str,
    bpm: f64,
    duration_hint: f64,
    config: &AppConfig,
    job_id: &str,
    usage_tracker: Option<&UsageTracker>,
) -> Option<CuratedEditPlan> {
    let preset = config.active_preset(req.model.as_deref());
    if preset.provider_kind == ProviderKind::Deterministic
        || preset.intelligence_mode == IntelligenceMode::Off
    {
        return None;
    }

    let api_key = config.resolve_api_key(&preset);
    let system_prompt = format!(
        "You are an elite viral short-form video editor specializing in `{style_preset}` edits for Premiere Pro + After Effects.\n\
         You are given a compact Rust-mined Hero Shot Sheet (zero wasted tokens). Pick the best 6–14 shot indices in narrative/hype order: slow moody buildup -> hard beat drop peak action/flash -> punchy outro.\n\
         Respond ONLY with valid JSON:\n\
         {{\"sequence_name\":\"Safe_Name\",\"selected_indices\":[0,2,5,1,4],\"target_duration_sec\":22.0,\"director_notes\":\"1-2 crisp sentences on cut rhythm, speed-ramp peaks, and color/filter mood\",\"hook_captions\":[\"2-4 word viral hook line\",\"second punchy line\"]}}"
    );

    let user_prompt = format!(
        "User brief: {}\nStyle: {} | Audio BPM: {:.1} | Target length: ~{:.0}s\n\nHERO SHOT SHEET:\n{}",
        req.message, style_preset, bpm, duration_hint, shot_sheet_text
    );

    match call_llm_tracked(
        &preset,
        api_key,
        &system_prompt,
        &user_prompt,
        &[],
        700,
        45,
        "director",
        Some(job_id.to_string()),
        usage_tracker,
    )
    .await
    {
        Ok(out) => match extract_json_object(&out.text) {
            Ok(v) => serde_json::from_value::<CuratedEditPlan>(v).ok(),
            Err(e) => {
                tracing::warn!("CuratedEditPlan non-JSON: {}", e);
                None
            }
        },
        Err(e) => {
            tracing::info!("curate_clip_sheet skipped ({}) — using Rust drama ranking", e);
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
            truncate(reason, 80),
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
    let target = if lower.contains("horror") || lower.contains("scary") || lower.contains("creepy") {
        "horror-edit"
    } else if lower.contains("dark psych") || lower.contains("stoic") || lower.contains("manipulat") {
        "dark-psychology"
    } else if lower.contains("lantern") || lower.contains("movie") || lower.contains("cinema") || lower.contains("velocity") {
        "movie-edit"
    } else if lower.contains("pov") || lower.contains("history") || lower.contains("mythology") {
        "ai-pov-story"
    } else if lower.contains("silence") || lower.contains("clean") || lower.contains("dead air") {
        "smart-clean"
    } else if lower.contains("caption") || lower.contains("subtitle") || lower.contains("srt") {
        "auto-captions"
    } else if lower.contains("match cut") || lower.contains("match-cut") {
        "match-cut"
    } else if lower.contains("craftee") || lower.contains("roblox") {
        "craftee-flims"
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

fn estimate_tokens(text: &str) -> u64 {
    ((text.len() as f64) / 4.0).ceil() as u64
}

fn estimate_cost_usd(model: &str, in_tok: u64, out_tok: u64) -> f64 {
    let m = model.to_lowercase();
    let (in_per_m, out_per_m) = if m.contains("opus") {
        (15.0, 75.0)
    } else if m.contains("sonnet") {
        (3.0, 15.0)
    } else if m.contains("gemini-2.5-pro") || m.contains("neon") {
        (1.25, 10.0)
    } else if m.contains("flash") || m.contains("hydrogen") || m.contains("haiku") {
        (0.30, 1.50)
    } else if m.contains("gpt-4.1") || m.contains("gpt-5") {
        (2.0, 8.0)
    } else if m.contains("local") || m.contains("qwen") || m.contains("oss") {
        (0.0, 0.0)
    } else {
        (1.0, 4.0)
    };
    (in_tok as f64 / 1_000_000.0) * in_per_m + (out_tok as f64 / 1_000_000.0) * out_per_m
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}
