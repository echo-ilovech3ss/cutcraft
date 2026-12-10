use crate::agent::prompts::PromptKnowledge;
use crate::config::{AppConfig, IntelligenceMode, ModelPreset, ProviderKind};
use crate::models::{ChatRunRequest, ReferenceAnalysis, SkillManifest};
use crate::usage::{UsageEvent, UsageTracker};
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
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
    #[serde(default)]
    pub shot_breakdowns: Vec<crate::dna::breakdown::ShotLayerBreakdown>,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CuratedStoryBeat {
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CuratedEditPlan {
    #[serde(default)]
    pub sequence_name: Option<String>,
    #[serde(default)]
    pub selected_indices: Vec<usize>,
    #[serde(default)]
    pub story_beats: Vec<CuratedStoryBeat>,
    #[serde(default)]
    pub story_logline: Option<String>,
    #[serde(default)]
    pub director_notes: Option<String>,
    #[serde(default)]
    pub target_duration_sec: Option<f64>,
    #[serde(default)]
    pub hook_captions: Vec<String>,
    #[serde(default)]
    pub top_title: Option<String>,
    #[serde(default)]
    pub bottom_tag: Option<String>,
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
            call_agy_cli(preset, system_prompt, user_prompt, image_paths, timeout_secs).await
        }
        ProviderKind::ClaudeCli => {
            call_claude_cli(preset, system_prompt, user_prompt, timeout_secs).await
        }
        ProviderKind::GeminiCli => {
            call_gemini_cli(preset, system_prompt, user_prompt, timeout_secs).await
        }
        ProviderKind::OpencodeCli => {
            call_opencode_cli(preset, system_prompt, user_prompt, timeout_secs).await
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
    media_paths: &[String],
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    // `agy` is an agent with file tools: grant read access to each attachment's folder and ask it
    // to open/watch them (Gemini sees images and hears/watches mp4 natively this way).
    let media: Vec<&String> = media_paths.iter().filter(|p| Path::new(p.as_str()).is_file()).take(6).collect();
    let mut combined = format!("{}\n\nUSER REQUEST:\n{}", system_prompt, user_prompt);
    if !media.is_empty() {
        combined.push_str("\n\nATTACHED MEDIA - open and look at (or watch and listen to) EVERY file below before answering; do not modify anything:\n");
        for m in &media {
            combined.push_str(&format!("- {}\n", m));
        }
    }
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
    let mut dirs: Vec<PathBuf> = Vec::new();
    for m in &media {
        if let Some(d) = Path::new(m.as_str()).parent() {
            if !dirs.iter().any(|x| x == d) {
                dirs.push(d.to_path_buf());
            }
        }
    }
    for d in &dirs {
        cmd.arg("--add-dir").arg(d);
    }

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

// =========================================================================
// OpenCode (`opencode run`): DeepSeek Flash, GPT-OSS or any model the user has set up
// =========================================================================

/// What the stream of `opencode run --format json` says. One JSON object per line.
///
/// Event shapes seen on a real run: `step_start`, and `retry` with `attempt` and `error.message`. The text and
/// `step_finish` shapes follow OpenCode's documented stream (`part.text`, `part.tokens`, `part.cost`). The
/// parser reads fields leniently and ignores events it does not know, so a new event type cannot break a call.
#[derive(Default)]
pub(crate) struct OpencodeStream {
    parts: Vec<(String, String)>,
    input: u64,
    output: u64,
    reasoning: u64,
    cache_read: u64,
    cache_write: u64,
    cost: f64,
}

pub(crate) enum Feed {
    Continue,
    /// The provider is failing. Stop now instead of waiting for OpenCode's own retries, which run for minutes.
    Fail(String),
}

/// OpenCode retries a failing provider with growing waits. Three attempts is enough to call it down.
const OPENCODE_MAX_ATTEMPTS: u64 = 3;

impl OpencodeStream {
    pub(crate) fn feed(&mut self, line: &str) -> Feed {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return Feed::Continue;
        };
        let message = |e: &Value| -> String {
            let m = e["data"]["message"].as_str().or_else(|| e["message"].as_str()).or_else(|| e["name"].as_str()).unwrap_or("unknown error");
            match e["status"].as_u64() {
                Some(s) => format!("{} (HTTP {})", truncate(m, 200), s),
                None => truncate(m, 200),
            }
        };
        match v["type"].as_str().unwrap_or("") {
            "text" => {
                let id = v["part"]["id"].as_str().unwrap_or("").to_string();
                let text = v["part"]["text"].as_str().unwrap_or("").to_string();
                match self.parts.iter_mut().find(|(i, _)| !id.is_empty() && *i == id) {
                    Some(slot) => slot.1 = text,
                    None => self.parts.push((id, text)),
                }
                Feed::Continue
            }
            "step_finish" => {
                let t = &v["part"]["tokens"];
                self.input += t["input"].as_u64().unwrap_or(0);
                self.output += t["output"].as_u64().unwrap_or(0);
                self.reasoning += t["reasoning"].as_u64().unwrap_or(0);
                self.cache_read += t["cache"]["read"].as_u64().unwrap_or(0);
                self.cache_write += t["cache"]["write"].as_u64().unwrap_or(0);
                self.cost += v["part"]["cost"].as_f64().unwrap_or(0.0);
                Feed::Continue
            }
            "error" => Feed::Fail(message(&v["error"])),
            "retry" if v["attempt"].as_u64().unwrap_or(0) >= OPENCODE_MAX_ATTEMPTS => Feed::Fail(message(&v["error"])),
            _ => Feed::Continue,
        }
    }

    pub(crate) fn finish(self, model: &str) -> anyhow::Result<LlmCallOutput> {
        let text: String = self.parts.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n").trim().to_string();
        if text.is_empty() {
            anyhow::bail!("opencode returned no text");
        }
        Ok(LlmCallOutput {
            text,
            usage: LlmUsageMetrics {
                input_tokens: self.input + self.cache_read,
                output_tokens: self.output,
                thinking_tokens: self.reasoning,
                cache_read_tokens: self.cache_read,
                cache_write_tokens: self.cache_write,
                cost_usd: self.cost,
                resolved_model: Some(model.to_string()),
            },
        })
    }
}

async fn call_opencode_cli(
    preset: &ModelPreset,
    system_prompt: &str,
    user_prompt: &str,
    timeout_secs: u64,
) -> anyhow::Result<LlmCallOutput> {
    use tokio::io::AsyncBufReadExt;
    let model = preset.model_name.trim();
    // OpenCode has no system prompt flag, so the instructions lead the message. The message must not start
    // with a dash or OpenCode would read it as a flag.
    let message = format!("Instructions:\n{system_prompt}\n\n---\n\n{user_prompt}");
    // A scratch working directory keeps the model away from the project's files.
    let cwd = std::env::temp_dir().join("cutcraft-opencode");
    let _ = tokio::fs::create_dir_all(&cwd).await;

    let mut cmd = Command::new("opencode");
    scrub_t3_sandbox_env(&mut cmd);
    cmd.args(["run", "--archived", "--format", "json"]);
    if !model.is_empty() && model != "default" && model != "auto" {
        cmd.arg("--model").arg(model);
    }
    cmd.arg(message).current_dir(&cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("cannot start opencode: {e}. Install it from opencode.ai and sign in."))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no stdout from opencode"))?;
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let mut stream = OpencodeStream::default();

    let read = async {
        while let Some(line) = lines.next_line().await? {
            if let Feed::Fail(why) = stream.feed(&line) {
                return Err(anyhow::anyhow!("opencode: {why}"));
            }
        }
        Ok::<(), anyhow::Error>(())
    };
    let outcome = tokio::time::timeout(Duration::from_secs(timeout_secs), read).await;
    let _ = child.start_kill();
    match outcome {
        Err(_) => anyhow::bail!("opencode timed out after {timeout_secs}s"),
        Ok(Err(e)) => Err(e),
        Ok(Ok(())) => stream.finish(if model.is_empty() { "default" } else { model }),
    }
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
        for path in image_paths.iter().filter(|p| !p.to_ascii_lowercase().ends_with(".mp4")).take(6) {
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
        for path in image_paths.iter().filter(|p| !p.to_ascii_lowercase().ends_with(".mp4")).take(6) {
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
            let is_video = path.to_ascii_lowercase().ends_with(".mp4");
            // inline video must stay under the ~20 MB request cap
            if is_video && std::fs::metadata(path).map(|m| m.len() > 18_000_000).unwrap_or(true) {
                continue;
            }
            if let Some(b64) = read_image_base64(path) {
                parts.push(json!({
                    "inline_data": {
                        "mime_type": if is_video { "video/mp4" } else { "image/jpeg" },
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
        ProviderKind::OpencodeCli => {
            let mut cmd = Command::new("opencode");
            scrub_t3_sandbox_env(&mut cmd);
            let out = tokio::time::timeout(Duration::from_secs(40), cmd.arg("models").stdin(Stdio::null()).output())
                .await
                .map_err(|_| anyhow::anyhow!("opencode models timed out"))?
                .map_err(|e| anyhow::anyhow!("cannot start opencode: {e}"))?;
            if !out.status.success() {
                anyhow::bail!("opencode models failed: {}", truncate(String::from_utf8_lossy(&out.stderr).trim(), 160));
            }
            Ok(parse_opencode_models(&String::from_utf8_lossy(&out.stdout)))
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

/// `opencode models` prints one `provider/model` per line. Lines without a slash are noise.
pub(crate) fn parse_opencode_models(out: &str) -> Vec<String> {
    let mut ids: Vec<String> = out.lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(' ')).map(String::from).collect();
    ids.sort();
    ids.dedup();
    ids.truncate(500);
    ids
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
        .filter(|s| s.is_entry_point())
        .map(|s| format!("- {} ({}): {}", s.id, s.slash_command, s.description))
        .collect::<Vec<_>>()
        .join("\n");

    let knowledge = PromptKnowledge::from_skills(skills);
    let active_skill_notes = explicit_skill
        .map(|s| knowledge.active_skill_notes(s, 4500))
        .unwrap_or_default();
    let house_rules = knowledge.block(&["Mission", "Originality", "Perception rules"], &[], 4500);

    let system_prompt = format!(
        "You are CutCraft's editing planner driving a frame-accurate Rust Premiere Pro engine.\n\
         Available skills:\n{skill_catalog}\n{active_skill_notes}{house_rules}\n\
         Never describe edits or references with vague generic summaries (such as 'fast-paced edit with zoom' or 'cool transitions').\n\
         Respond ONLY with valid JSON (no markdown fences):\n\
         {{\"skill_id\":\"...\",\"sequence_name\":\"Short_Safe_Name\",\"assistant_intro\":\"1 concise sentence\",\"scenes\":[\"optional storyboard beats with concrete camera/grade/FX/beat anchors\"]}}"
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
                            .find(|s| s.is_entry_point() && (s.id == chosen || s.slash_command == chosen))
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

/// Builds the strict VLM/LLM system and user prompts for Layer-by-Layer / Shot-by-Shot reference
/// video deconstruction (`ReferenceBreakdown`).
pub fn build_reference_breakdown_prompts(
    dna: &crate::dna::EditDna,
    knowledge: &PromptKnowledge,
) -> (String, String) {
    let house_rules = knowledge.block(
        &["Perception rules", "Effects vocabulary", "Originality"],
        &["deconstruct", "reference-edit"],
        9000,
    );
    let fx_list = crate::dna::breakdown::ALL_FX_TYPES.join(", ");
    let system_prompt = format!(
        "You are CutCraft's Reference Deconstructor VLM.\n\
         You MUST break down EVERY shot/beat of the reference video into a hyper-granular, numbered, layer-by-layer effect stack.\n\
         NEVER output vague summaries like 'fast-paced edit with zoom', 'cool transitions', 'cinematic look', or 'dynamic cuts'. Any vague or empty summary will be REJECTED.\n\
         \n\
         MANDATORY 6-CATEGORY LAYER CONTRACT PER SHOT:\n\
         Every shot MUST have an ordered `layers` array (`order: 1, 2, 3, ...`, strictly sequential from bottom/back to top/front) covering ALL 6 categories (each category must appear in `layers` OR be explicitly explained in `absent_categories`):\n\
         1. `background_compositing`: rotoscope cut-out (`rotoscope_cutout`), luma matte (`luma_matte_flash`), depth/behind-subject layer order (`rotoscope_mask`, `luma_matte`, `depth_order`, `base_plate`).\n\
         2. `color_grade`: duotone palette (`duotone_grade` with `shadow_color`, `highlight_color`), lift/crush, saturation, LUT (`grade`, `lut`).\n\
         3. `camera_motion`: 3D camera fly-through (`camera_3d_flythrough`), zoom blur push (`zoom_blur_push`), directional blur whip (`directional_blur_whip`), shake (`shake`), zoom punch (`zoom_punch`), blur-in (`blur_in`), speed curve (`speed_curve`).\n\
         4. `typography_strokes`: 3D extruded text (`text_3d_extruded`), 3D text plane light burst (`text_3d_plane_burst`), masked text glow stroke (`masked_text_glow_stroke`), neon write-on stroke (`neon_write_on_stroke`), subtitle captions (`subtitle_captions`), text behind subject (`text_behind_subject`).\n\
         5. `overlays_bursts_tracking`: shape layer burst (`shape_layer_burst`), shatter particle burst (`shatter_particle_burst`), light streak flare (`light_streak_flare`), graffiti sticker overlay (`graffiti_sticker_overlay`), motion-tracked doodle/eye glow (`motion_tracked_doodle`), glow (`glow`), film burn (`film_burn`), flicker (`flicker`), impact frame (`impact_frame`).\n\
         6. `transitions_beat_sfx`: REQUIRED on every shot (cannot be absent). Must specify exact `frame`, `timestamp_ms`, and `beat_sfx_anchor` (`{{\"frame\":N,\"timestamp_ms\":M,\"trigger_sound\":\"bass drop|snare hit|whoosh|riser|cut impact\",\"beat_role\":\"drop|downbeat|snare|riser|cut\"}}`).\n\
         \n\
         MAPPING RULE:\n\
         - Every named visual technique MUST set `target` to one of: `\"fx\"`, `\"layers\"`, or `\"unmatched\"`.\n\
         - If `target` is `\"fx\"`, `fx_type` MUST be one of: [{fx_list}].\n\
         - If `target` is `\"layers\"`, `layer_kind` MUST be non-empty (e.g. `base_plate`, `rotoscope_mask`, `luma_matte`, `depth_order`, `grade`, `lut`, `speed_curve`, `text_layer`).\n\
         - If `target` is `\"unmatched\"`, `unmatched_reason` MUST concretely describe what was observed; NEVER hide one of the 28 typed `fx_type` effects inside `unmatched`.\n\
         \n\
         Respond ONLY with valid JSON matching this exact shape:\n\
         {{\n\
           \"shots\": [\n\
             {{\n\
               \"shot_index\": 0,\n\
               \"start_frame\": 0,\n\
               \"end_frame\": 45,\n\
               \"start_ms\": 0,\n\
               \"end_ms\": 1500,\n\
               \"layers\": [\n\
                 {{\"order\":1,\"category\":\"background_compositing\",\"technique\":\"Rotoscope cut-out\",\"target\":\"fx\",\"fx_type\":\"rotoscope_cutout\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"bg_color\":\"#1b0029\",\"outline_color\":\"#ff2a6d\",\"outline_px\":0.006}},\"notes\":\"Subject isolated over #1b0029 backdrop with #ff2a6d 0.006 rim\"}},\n\
                 {{\"order\":2,\"category\":\"color_grade\",\"technique\":\"Duotone grade\",\"target\":\"fx\",\"fx_type\":\"duotone_grade\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"shadow_color\":\"#09040a\",\"highlight_color\":\"#ff1e6e\",\"mix\":0.85}},\"notes\":\"High-contrast shadow #09040a to highlight #ff1e6e\"}},\n\
                 {{\"order\":3,\"category\":\"camera_motion\",\"technique\":\"Zoom blur push\",\"target\":\"fx\",\"fx_type\":\"zoom_blur_push\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"dur\":0.3,\"strength\":0.7,\"flash_alpha\":0.65}},\"notes\":\"Radial zoom push into beat impact\"}},\n\
                 {{\"order\":4,\"category\":\"typography_strokes\",\"technique\":\"Text behind subject\",\"target\":\"fx\",\"fx_type\":\"text_behind_subject\",\"frame\":4,\"timestamp_ms\":133,\"params\":{{\"text\":\"DROP\",\"dur\":1.2,\"color\":\"#ffffff\",\"size_frac\":0.16,\"y_frac\":0.42}},\"notes\":\"White sans-bold DROP masked behind foreground torso\"}},\n\
                 {{\"order\":5,\"category\":\"overlays_bursts_tracking\",\"technique\":\"Shape layer burst\",\"target\":\"fx\",\"fx_type\":\"shape_layer_burst\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"dur\":0.4,\"count\":12,\"color\":\"#ff2a6d\",\"alpha\":0.85}},\"notes\":\"12-ray #ff2a6d radial burst behind subject\"}},\n\
                 {{\"order\":6,\"category\":\"transitions_beat_sfx\",\"technique\":\"Directional blur whip\",\"target\":\"fx\",\"fx_type\":\"directional_blur_whip\",\"frame\":38,\"timestamp_ms\":1267,\"beat_sfx_anchor\":{{\"frame\":38,\"timestamp_ms\":1267,\"trigger_sound\":\"whoosh\",\"beat_role\":\"cut\"}},\"params\":{{\"dur\":0.23,\"angle_deg\":0.0,\"strength\":0.06}},\"notes\":\"Horizontal whip blur out on whoosh peak\"}}\n\
               ],\n\
               \"absent_categories\": {{}}\n\
             }}\n\
           ]\n\
         }}{house_rules}"
    );

    let fps = dna.source.fps.max(1.0);
    let shot_rows: Vec<Value> = dna
        .shots
        .iter()
        .map(|s| {
            let start_ms = ((s.start_frame as f64 / fps) * 1000.0).round() as u64;
            let end_ms = ((s.end_frame as f64 / fps) * 1000.0).round() as u64;
            let measured_fx: Vec<Value> = dna
                .events
                .iter()
                .filter(|e| e.shot == Some(s.index) || (e.frame >= s.start_frame && e.frame < s.end_frame))
                .map(|e| {
                    json!({
                        "type": e.effect.kind(),
                        "frame": e.frame,
                        "timestamp_ms": ((e.frame as f64 / fps) * 1000.0).round() as u64
                    })
                })
                .collect();
            json!({
                "shot_index": s.index,
                "start_frame": s.start_frame,
                "end_frame": s.end_frame,
                "start_ms": start_ms,
                "end_ms": end_ms,
                "transition_in": s.transition_in,
                "motion": s.motion,
                "measured_events": measured_fx
            })
        })
        .collect();
    let user_prompt = format!(
        "Break down EVERY shot below at {:.3} fps ({}x{}, {} frames). Return one ordered, numbered layer-by-layer stack for EVERY shot_index 0..{}:\n{}",
        fps,
        dna.source.width,
        dna.source.height,
        dna.source.frame_count,
        dna.shots.len().saturating_sub(1),
        serde_json::to_string(&shot_rows).unwrap_or_default()
    );
    (system_prompt, user_prompt)
}

/// Calls the configured VLM/LLM to produce a validated `ReferenceBreakdown` for a reference Edit DNA.
/// Retries once with exact validation diagnostics if a small model outputs a vague summary or skips a category.
pub async fn analyze_reference_breakdown(
    preset: &ModelPreset,
    api_key: &str,
    dna: &crate::dna::EditDna,
    media: &[String],
    knowledge: &PromptKnowledge,
    job_id: Option<String>,
    usage_tracker: Option<&UsageTracker>,
) -> anyhow::Result<crate::dna::breakdown::ReferenceBreakdown> {
    if preset.provider_kind == ProviderKind::Deterministic
        || preset.intelligence_mode == IntelligenceMode::Off
    {
        anyhow::bail!("Deterministic preset makes no VLM breakdown calls");
    }
    let (system_prompt, user_prompt) = build_reference_breakdown_prompts(dna, knowledge);
    let first = call_llm_tracked(
        preset,
        api_key,
        &system_prompt,
        &user_prompt,
        media,
        4096,
        120,
        "deconstruct_breakdown",
        job_id.clone(),
        usage_tracker,
    )
    .await?;

    match crate::dna::breakdown::parse_and_validate_breakdown(
        &first.text,
        Some(&dna.shots),
        Some(dna.source.fps),
    ) {
        Ok(rb) => Ok(rb),
        Err(errs) => {
            let retry_prompt = format!(
                "{user_prompt}\n\nPREVIOUS OUTPUT REJECTED FOR SCHEMA/GRANULARITY VIOLATIONS:\n- {}\n\nFix EVERY violation above. Provide numbered layers 1..N per shot, cover all 6 categories, include beat_sfx_anchor (frame, timestamp_ms, trigger_sound), and remove all vague generic summaries.",
                errs.join("\n- ")
            );
            let second = call_llm_tracked(
                preset,
                api_key,
                &system_prompt,
                &retry_prompt,
                media,
                4096,
                120,
                "deconstruct_breakdown_retry",
                job_id,
                usage_tracker,
            )
            .await?;
            crate::dna::breakdown::parse_and_validate_breakdown(
                &second.text,
                Some(&dna.shots),
                Some(dna.source.fps),
            )
            .map_err(|e2| anyhow::anyhow!("Reference breakdown rejected: {}", e2.join("; ")))
        }
    }
}

/// Builds the system and user prompts for `direct_timeline`, enforcing the Layer-by-Layer /
/// Shot-by-Shot breakdown contract alongside `shot_overrides`.
pub fn build_director_timeline_prompts(
    req: &ChatRunRequest,
    analysis: &ReferenceAnalysis,
    knowledge: &PromptKnowledge,
) -> (String, String) {
    let fps = if analysis.probe.fps > 0.0 { analysis.probe.fps } else { 30.0 };
    let shots_summary: Vec<Value> = analysis
        .shots
        .iter()
        .take(36)
        .map(|s| {
            let sf = (s.start_sec * fps).round() as u32;
            let ef = ((s.end_sec * fps).round() as u32).max(sf + 1);
            json!({
                "shot_index": s.index,
                "start_frame": sf,
                "end_frame": ef,
                "start_ms": (s.start_sec * 1000.0).round() as u64,
                "end_ms": (s.end_sec * 1000.0).round() as u64,
                "start_sec": s.start_sec,
                "end_sec": s.end_sec,
                "duration_sec": s.duration_sec,
                "detected_motion": s.motion_type,
                "framing": s.framing
            })
        })
        .collect();

    let house_rules = knowledge.block(
        &["Taste", "Pacing and cuts", "Effects vocabulary", "Perception rules", "Text and captions", "Originality"],
        &["cast-compile", "deconstruct"],
        8500,
    );
    let fx_list = crate::dna::breakdown::ALL_FX_TYPES.join(", ");
    let system_prompt = format!(
        "You are a senior Premiere Pro / After Effects short-form film editor and creative director.\n\
         You are given frame-accurate Rust telemetry (shots with start_frame/end_frame/start_ms/end_ms, BPM, beats, captions), sample shot keyframes, and when present a 4x4 multi-frame motion filmstrip (`motion_sheet.jpg`, showing 4 consecutive frames spaced 100ms apart per cut so you can see animations and camera motion).\n\
         MANDATORY LAYER-BY-LAYER BREAKDOWN CONTRACT:\n\
         - NEVER output vague summaries such as 'fast-paced edit with zoom', 'cool transitions', 'cinematic look', or 'dynamic cuts' in `director_notes`, `comment`, or `shot_breakdowns`.\n\
         - Every shot MUST have BOTH a `shot_overrides` entry AND a `shot_breakdowns` entry with an ordered, numbered `layers` stack (`order: 1..N`) covering all 6 categories (`background_compositing`, `color_grade`, `camera_motion`, `typography_strokes`, `overlays_bursts_tracking`, `transitions_beat_sfx`, with absent categories explicitly noted in `absent_categories`).\n\
         - Every `transitions_beat_sfx` layer MUST include `beat_sfx_anchor` (`frame`, `timestamp_ms`, `trigger_sound`).\n\
         - Every named technique MUST map `target` to `fx` (`fx_type` in [{fx_list}]), `layers` (`layer_kind`), or `unmatched` (`unmatched_reason`).\n\
         Return ONLY valid JSON matching:\n\
         {{\n\
           \"sequence_name\": \"Descriptive_Sequence_Name\",\n\
           \"director_notes\": \"Specific grade palette, beat drop timestamp_ms, camera moves, and typed FX stack\",\n\
           \"shot_overrides\": [\n\
             {{\n\
               \"shot_index\": 0,\n\
               \"keep\": true,\n\
               \"clip_label\": \"Hook_Opener\",\n\
               \"motion_preset\": \"zoom_in | zoom_out | punch_in | pan_left | pan_right | static\",\n\
               \"start_scale\": 100.0,\n\
               \"end_scale\": 110.0,\n\
               \"transition\": \"none | cross_dissolve | dip_to_black\",\n\
               \"add_v2_accent\": false,\n\
               \"comment\": \"concrete technique + beat motivation\"\n\
             }}\n\
           ],\n\
           \"shot_breakdowns\": [\n\
             {{\n\
               \"shot_index\": 0,\n\
               \"start_frame\": 0,\n\
               \"end_frame\": 45,\n\
               \"start_ms\": 0,\n\
               \"end_ms\": 1500,\n\
               \"layers\": [\n\
                 {{\"order\":1,\"category\":\"background_compositing\",\"technique\":\"Base full-bleed plate\",\"target\":\"layers\",\"layer_kind\":\"base_plate\",\"frame\":0,\"timestamp_ms\":0,\"notes\":\"9:16 subject-centered fill\"}},\n\
                 {{\"order\":2,\"category\":\"color_grade\",\"technique\":\"Duotone grade\",\"target\":\"fx\",\"fx_type\":\"duotone_grade\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"shadow_color\":\"#09040a\",\"highlight_color\":\"#ff1e6e\",\"mix\":0.85}},\"notes\":\"Shadow #09040a highlight #ff1e6e\"}},\n\
                 {{\"order\":3,\"category\":\"camera_motion\",\"technique\":\"Zoom blur push\",\"target\":\"fx\",\"fx_type\":\"zoom_blur_push\",\"frame\":0,\"timestamp_ms\":0,\"params\":{{\"dur\":0.3,\"strength\":0.7,\"flash_alpha\":0.65}},\"notes\":\"Radial zoom push on beat 1\"}},\n\
                 {{\"order\":4,\"category\":\"transitions_beat_sfx\",\"technique\":\"Directional blur whip\",\"target\":\"fx\",\"fx_type\":\"directional_blur_whip\",\"frame\":38,\"timestamp_ms\":1267,\"beat_sfx_anchor\":{{\"frame\":38,\"timestamp_ms\":1267,\"trigger_sound\":\"whoosh\",\"beat_role\":\"cut\"}},\"params\":{{\"dur\":0.23,\"angle_deg\":0.0,\"strength\":0.06}},\"notes\":\"Whip out on whoosh\"}}\n\
               ],\n\
               \"absent_categories\": {{\"typography_strokes\":\"none\",\"overlays_bursts_tracking\":\"none\"}}\n\
             }}\n\
           ]\n\
         }}{house_rules}"
    );

    let user_prompt = format!(
        "User direction: {}\n\nVideo: {}x{} @ {:.2}fps, duration {:.2}s, BPM {:.1}, {} beats, {} captions.\nDetected shots (return shot_overrides and shot_breakdowns for EVERY shot):\n{}",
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
    (system_prompt, user_prompt)
}

/// Validates a `DirectorEditPlan`, rejecting vague generic notes and invalid/missing shot breakdowns.
pub fn validate_director_plan(plan: &DirectorEditPlan, analysis: &ReferenceAnalysis) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    if let Some(notes) = plan.director_notes.as_deref() {
        if let Some(v) = crate::dna::breakdown::detect_vague_summary(notes) {
            errs.push(format!("director_notes rejected ({v})"));
        }
    } else {
        errs.push("director_notes is required and must describe concrete layers/FX".to_string());
    }
    if plan.shot_breakdowns.is_empty() {
        errs.push("shot_breakdowns cannot be empty; every shot must have a numbered layer stack".to_string());
        return Err(errs);
    }
    let fps = if analysis.probe.fps > 0.0 { Some(analysis.probe.fps) } else { None };
    let expected_indices: Vec<usize> = analysis.shots.iter().take(36).map(|s| s.index).collect();
    let mut seen = std::collections::HashSet::new();
    for sb in &plan.shot_breakdowns {
        if !seen.insert(sb.shot_index) {
            errs.push(format!("duplicate shot_breakdowns entry for shot {}", sb.shot_index));
        }
        errs.extend(crate::dna::breakdown::validate_shot_breakdown(sb, fps));
    }
    for idx in expected_indices {
        if !seen.contains(&idx) {
            errs.push(format!("missing shot_breakdowns entry for shot {idx}"));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Phase 2 Smart Director pass (for frontier models & high-reasoning CLI providers).
pub async fn direct_timeline(
    req: &ChatRunRequest,
    analysis: &ReferenceAnalysis,
    knowledge: &PromptKnowledge,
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
    let mut keyframes: Vec<String> = Vec::new();
    if let Some(first_kf) = analysis.shots.iter().find_map(|s| s.keyframe_path.as_deref()) {
        if let Some(parent) = Path::new(first_kf).parent() {
            let motion_sheet = parent.join("motion_sheet.jpg");
            if motion_sheet.exists() {
                keyframes.push(motion_sheet.to_string_lossy().to_string());
            }
        }
    }
    for kf in analysis.shots.iter().filter_map(|s| s.keyframe_path.clone()).take(5) {
        keyframes.push(kf);
    }

    let (system_prompt, user_prompt) = build_director_timeline_prompts(req, analysis, knowledge);

    match call_llm_tracked(
        &preset,
        api_key,
        &system_prompt,
        &user_prompt,
        &keyframes,
        3200,
        90,
        "director",
        Some(job_id.to_string()),
        usage_tracker,
    )
    .await
    {
        Ok(out) => match extract_json_object(&out.text) {
            Ok(val) => match serde_json::from_value::<DirectorEditPlan>(val) {
                Ok(plan) => match validate_director_plan(&plan, analysis) {
                    Ok(()) => Some(plan),
                    Err(errs) => {
                        tracing::warn!("DirectorEditPlan failed layer breakdown validation: {}", errs.join("; "));
                        None
                    }
                },
                Err(e) => {
                    tracing::warn!("DirectorEditPlan schema parse error: {}", e);
                    None
                }
            },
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
/// (plus optional multi-frame `contact_sheet.jpg` / `motion_sheet.jpg` for vision models)
/// and picks exact hero shot indices, order, pacing, and animated hook captions.
#[allow(clippy::too_many_arguments)]
pub async fn curate_clip_sheet(
    req: &ChatRunRequest,
    shot_sheet_text: &str,
    style_preset: &str,
    bpm: f64,
    duration_hint: f64,
    sheet_images: &[String],
    knowledge: &PromptKnowledge,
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
    let has_motion_images = !sheet_images.is_empty() && preset.supports_vision;
    let vision_note = if has_motion_images {
        " Attached contact/motion sheets show 16 hero shots plus 4x4 consecutive-frame motion bursts so you can read the animation & energy within each shot."
    } else {
        ""
    };
    let house_rules = knowledge.block(
        &["Taste", "Pacing and cuts", "Effects vocabulary", "Originality"],
        &["source-clips", "cast-compile"],
        6500,
    );
    let system_prompt = format!(
        "You are an elite viral film/TV After Effects editor architecting a high-retention `{style_preset}` Scene-to-Drop Short/Reel.{vision_note}\n\
         You are given a chronological SCENE_SCRIPT (spoken episode lines with exact `[start-end]` timestamps) and a visual HERO SHOT SHEET (`#00..#35`).\n\
         VIRAL REEL ARCHITECTURE (exact proven Shorts structure):\n\
         1. ONE CONTINUOUS ICONIC SCENE (`0:00` -> Beat Drop): Pick ONE unbroken, high-drama / emotional / badass dialogue scene from SCENE_SCRIPT (`14s` to `34s` continuous, `role: \"scene_to_drop\"`) that starts cleanly on a complete thought and ends RIGHT ON a devastating mic-drop line, threat, punchline, or emotional revelation (NEVER mundane breakfast/homework/small-talk!).\n\
         2. HARD BEAT DROP -> PURE HERO VELOCITY MONTAGE: Right after that final mic-drop line, the music slams at full volume and the rest of the edit (`14s` to `22s`) is pure rapid-fire beat-locked character hero close-ups with ZERO dialogue interruptions!\n\
         STRICT RULES:\n\
         - In `story_beats`, return ONLY 1 continuous entry (`role: \"scene_to_drop\"`, 14s-34s) covering that unbroken buildup scene up to the exact mic-drop sentence.\n\
         - Every beat MUST start at the beginning of a sentence (never `...`) and end cleanly on complete punctuation (`.`, `?`, `!`).\n\
         - For `selected_indices`: pick 16 to 26 intense CHARACTER CLOSE-UP / HERO ACTION shots for the post-drop beat montage. STRICTLY REJECT any studio logos (HBO/Max/Netflix), opening credit title cards, empty hallways, or tabletop/food B-roll.\n\
         - Set `target_duration_sec` to roughly `scene_duration + 18.0` (42.0 to 58.0s).\n\
         - Leave `top_title`, `bottom_tag`, and `hook_captions` empty (center-chest glowing neon captions auto-sync verbatim to the actor's speech).\n\
         - In `director_notes`, name concrete grade palette, drop timestamp, camera motion, and typed FX stack (never vague phrases like 'fast-paced edit with zoom').\n\
         Respond ONLY with valid JSON:\n\
         {{\"sequence_name\":\"Safe_Name\",\"story_logline\":\"1 sentence scene-to-drop arc\",\"story_beats\":[{{\"start_sec\":122.5,\"end_sec\":146.1,\"role\":\"scene_to_drop\"}}],\"selected_indices\":[0,2,5,8,11,14,17,19,22],\"target_duration_sec\":46.0,\"director_notes\":\"Concrete layer stack: grade palette, drop ms anchor, camera motion, and typed FX\",\"top_title\":\"\",\"bottom_tag\":\"\",\"hook_captions\":[]}}{house_rules}"
    );

    let user_prompt = format!(
        "User brief: {}\nStyle: {} | Audio BPM: {:.1} | Target length: ~{:.0}s\n\n{}",
        req.message, style_preset, bpm, duration_hint, shot_sheet_text
    );

    match call_llm_tracked(
        &preset,
        api_key,
        &system_prompt,
        &user_prompt,
        sheet_images,
        1400,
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

/// Perception-only Director pass for channel edits. The model watches the labelled proxy reel
/// (and contact sheets), reads the show brief + scene script, and reports WHAT happens WHERE and
/// WHO matters. It never chooses cuts, speeds or effects: `edit_grammar.rs` does the editing.
#[allow(clippy::too_many_arguments)]
pub async fn perceive_for_edit(
    req: &ChatRunRequest,
    brief_block: &str,
    shot_sheet_text: &str,
    archetype_label: &str,
    media: &[String],
    src_dur: f64,
    n_cands: usize,
    knowledge: &PromptKnowledge,
    config: &AppConfig,
    job_id: &str,
    usage_tracker: Option<&UsageTracker>,
) -> Option<crate::pipeline::edit_grammar::Perception> {
    let preset = config.active_preset(req.model.as_deref());
    if preset.provider_kind == ProviderKind::Deterministic || preset.intelligence_mode == IntelligenceMode::Off {
        return None;
    }
    let api_key = config.resolve_api_key(&preset);
    let kinds = crate::pipeline::edit_grammar::MOMENT_KINDS.join("|");
    let house_rules = knowledge.block(&["Perception rules", "Effects vocabulary", "Originality"], &["deconstruct"], 6500);
    let system_prompt = format!(
        "You are the PERCEPTION stage of a professional fan-edit pipeline (anime / film / TV character edits like the big edit channels).\n\
         You do NOT edit. Deterministic code owns cuts, beat sync, speed ramps and effects. Your only job is to understand the story and report facts precisely.\n\
         Inputs: a SHOW BRIEF (title, synopsis, cast found in the subtitles, candidate defining lines), a SCENE_SCRIPT with timestamps, a HERO SHOT SHEET (#00..#NN with source times), and media: a proxy reel where every segment is labelled `#NN t=SSSs` (watch it WITH audio) plus contact sheets.\n\
         Think like an editor who knows this show: who is the character this edit should be about, what is their arc in this footage, which shots show them at their most intense / transformed / vulnerable, which single line defines them.\n\
         Requested edit archetype: {archetype_label}.\n\
         RULES:\n\
         - focus_character: one name from the cast (the protagonist of this footage unless the user brief names someone).\n\
         - edit_thesis: ONE concrete sentence stating the exact character turn (who they are -> what happens -> what they become). NEVER use vague generic summaries or hype words.\n\
         - hook: start/end seconds (source time) of ONE complete line spoken by or about the focus character that defines them; must start at a sentence start and end on . ! or ?; 1-7 s. Prefer the brief's candidate lines.\n\
         - shot_tags: for EVERY shot index you can see in the reel, give kind ({kinds}), intensity 0..1 (1 = fight peak / transformation / breakdown), focus=true only if the focus character is clearly on screen; reject=true for opening/closing credits, ANY burned-in on-screen text or names, logos, title cards, screens, black/near-black frames and shots with no person.\n\
         - climax_index: the single most intense / iconic shot of the focus character (the drop). outro_index: a quiet close-up of their face that lands the thesis.\n\
         - moments: up to 12 additional source-time spans (not necessarily in the sheet) that matter to the character, with kind, intensity, character, face_visible and a specific 6-12 word concrete visual/dialogue why.\n\
         - Never invent timestamps outside the media; never quote lines that are not in SCENE_SCRIPT.\n\
         Respond ONLY with JSON:\n\
         {{\"focus_character\":\"Name\",\"edit_thesis\":\"...\",\"hook\":{{\"start_sec\":0.0,\"end_sec\":0.0}},\"shot_tags\":[{{\"index\":0,\"kind\":\"fight\",\"intensity\":0.8,\"focus\":true,\"reject\":false}}],\"climax_index\":0,\"outro_index\":0,\"moments\":[{{\"start_sec\":0.0,\"end_sec\":0.0,\"kind\":\"fight\",\"intensity\":0.9,\"character\":\"Name\",\"face_visible\":true,\"why\":\"...\"}}]}}{house_rules}"
    );
    let user_prompt = format!(
        "User brief: {}\n\n{}\n{}\n\nThere are {} hero shots (#00..#{:02}). Return a shot_tags entry for EVERY one of them.",
        req.message,
        brief_block,
        shot_sheet_text,
        n_cands,
        n_cands.saturating_sub(1)
    );
    match call_llm_tracked(&preset, api_key, &system_prompt, &user_prompt, media, 3000, 240, "perception", Some(job_id.to_string()), usage_tracker).await {
        Ok(out) => match extract_json_object(&out.text) {
            Ok(v) => serde_json::from_value::<crate::pipeline::edit_grammar::Perception>(v)
                .ok()
                .map(|p| p.validated(src_dur, n_cands)),
            Err(e) => {
                tracing::warn!("perception non-JSON: {}", e);
                None
            }
        },
        Err(e) => {
            tracing::info!("perception skipped ({}) - deterministic CV features only", e);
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
        if let Some(s) = skills
            .iter()
            .find(|s| s.is_entry_point() && (&s.id == id || &s.slash_command == id))
        {
            return Some(s);
        }
    }
    // A style picked in the UI always means the universal seamless pipeline.
    if req.options.get("style").and_then(|v| v.as_str()).is_some() {
        if let Some(s) = skills.iter().find(|s| s.builtin_pipeline.as_deref() == Some("edit")) {
            return Some(s);
        }
    }
    let lower = req.message.to_lowercase();
    for s in skills {
        if s.is_entry_point() && !s.slash_command.is_empty() && lower.contains(&s.slash_command.to_lowercase()) {
            return Some(s);
        }
    }
    // Retired style commands such as `/horror-edit` now run the seamless edit in that style.
    let retired = lower
        .split_whitespace()
        .any(|t| crate::pipeline::style_registry::registry().style_for_slash(t).is_some());
    if retired {
        return skills.iter().find(|s| s.builtin_pipeline.as_deref() == Some("edit"));
    }
    None
}

fn heuristic_pick_skill<'a>(
    req: &ChatRunRequest,
    skills: &'a [SkillManifest],
) -> &'a SkillManifest {
    let lower = req.message.to_lowercase();
    let has_files = !req.local_files.is_empty();
    let has_reference = req
        .options
        .get("reference_id")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    // Every look (horror, dark psych, story, cinematic and so on) is a style of the seamless
    // edit. The style is resolved later from the options or the message.
    let target = if has_reference {
        "reference-edit"
    } else if req.options.contains_key("style") {
        "edit"
    } else if lower.contains("silence") || lower.contains("dead air") || lower.contains("smart clean") {
        "smart-clean"
    } else if lower.contains("caption") || lower.contains("subtitle") || lower.contains("srt") {
        "auto-captions"
    } else if lower.contains("match cut") || lower.contains("match-cut") {
        "match-cut"
    } else if lower.contains("craftee") || lower.contains("roblox") {
        "craftee-flims"
    } else if crate::pipeline::edit_planner::infer_style(&lower).is_some() {
        "edit"
    } else if lower.contains("recreate") || lower.contains("like this reel") || (!has_files && lower.contains("http")) {
        "reel-recreate"
    } else if has_files || lower.contains("edit") {
        "edit"
    } else {
        "reel-recreate"
    };

    skills
        .iter()
        .find(|s| s.id == target && s.is_entry_point())
        .or_else(|| skills.iter().find(|s| s.is_entry_point()))
        .expect("At least one built-in skill must exist")
}

/// Skill the deterministic router picks for a request. Exposed so tests can check routing.
#[cfg(test)]
pub fn pick_skill_for_tests(req: &ChatRunRequest, skills: &[SkillManifest]) -> String {
    resolve_explicit_skill(req, skills)
        .unwrap_or_else(|| heuristic_pick_skill(req, skills))
        .id
        .clone()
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

// =========================================================================
// Conversational Director Thread Turn (T3-Code-style Questions + Blueprint)
// =========================================================================

#[derive(Debug, Clone)]
pub enum DirectorTurnOutcome {
    Ask {
        reply: String,
        questions: Vec<crate::threads::DirectorQuestion>,
    },
    Build {
        reply: String,
        blueprint: crate::threads::EditBlueprint,
    },
    RenderFinal {
        reply: String,
    },
    Chat {
        reply: String,
    },
}

pub async fn run_director_turn(
    thread: &crate::threads::DirectorThread,
    req: &crate::threads::ThreadMessageRequest,
    media: &crate::threads::MediaInspection,
    knowledge: &PromptKnowledge,
    config: &AppConfig,
    usage_tracker: Option<&UsageTracker>,
) -> DirectorTurnOutcome {
    let lower = req.text.trim().to_lowercase();

    // 1. Direct 1080p export command on an active job
    if thread.active_job_id.is_some()
        && (lower.contains("1080") || lower.contains("final render") || lower.contains("export hd"))
        && !lower.contains("velocity")
        && !lower.contains("cinematic")
        && !lower.contains("dark")
    {
        return DirectorTurnOutcome::RenderFinal {
            reply: "Rendering your edit at full **1080×1920 @ 60fps** now.".to_string(),
        };
    }

    // 2. Determine if media exists at all
    let has_media = !media.probes.is_empty() || !thread.media_urls.is_empty() || !req.media_urls.is_empty();
    if !has_media && req.answers.is_none() {
        let reply = if thread.reference_id.is_some() || req.reference_id.as_deref().is_some_and(|r| !r.is_empty()) {
            "Your reference is loaded. I will copy how it is cut and never use its footage, audio or branding. Now drop your own clips, paste a YouTube or Instagram link, or grab a scene from **MovieBox**."
        } else {
            "Drop a clip, paste a YouTube or Instagram link, or grab a scene from **MovieBox** first. Then tell me what vibe you want."
        };
        return DirectorTurnOutcome::Ask {
            reply: reply.to_string(),
            questions: vec![],
        };
    }

    let style_inferred = req
        .style_id
        .as_deref()
        .or_else(|| crate::pipeline::edit_planner::infer_style(&req.text))
        .map(|s| s.to_string())
        .or_else(|| thread.selected_style.clone());

    let answers_style = req
        .answers
        .as_ref()
        .and_then(|a| a.get("style"))
        .and_then(|v| v.first())
        .cloned();
    let answers_music = req
        .answers
        .as_ref()
        .and_then(|a| a.get("music"))
        .and_then(|v| v.first())
        .cloned();
    let answers_captions = req
        .answers
        .as_ref()
        .and_then(|a| a.get("captions"))
        .and_then(|v| v.first())
        .cloned();
    let answers_anim = req
        .answers
        .as_ref()
        .and_then(|a| a.get("animation"))
        .and_then(|v| v.first())
        .cloned();
    let resolved_anim = answers_anim
        .clone()
        .or_else(|| req.animation_level.clone())
        .or_else(|| thread.animation_level.clone())
        .unwrap_or_else(|| "hyper".to_string());

    let resolved_style = answers_style
        .clone()
        .or(style_inferred.clone())
        .unwrap_or_else(|| "velocity".to_string());

    let has_answered_before = thread.messages.iter().any(|m| m.answered);
    let has_music_input = req.music_url.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false)
        || thread.music_url.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false)
        || media.has_audio_file
        || lower.contains("original audio")
        || lower.contains("phonk")
        || lower.contains("beat");

    let explicit_style_picked = req.style_id.is_some()
        || crate::pipeline::edit_planner::infer_style(&req.text).is_some();
    let is_revision = thread.active_job_id.is_some()
        && (!req.text.trim().is_empty() || req.answers.is_some());

    let should_consider_questions = !req.auto_build
        && req.answers.is_none()
        && !has_answered_before
        && !is_revision
        && (!explicit_style_picked || (!has_music_input && req.text.split_whitespace().count() <= 8));

    let preset = config.active_preset(req.model.as_deref());
    let api_key = config.resolve_api_key(&preset);

    // If deterministic/off or we already have answers/auto_build, build fast without unnecessary wait
    if preset.provider_kind == ProviderKind::Deterministic
        || preset.intelligence_mode == IntelligenceMode::Off
    {
        return fallback_director_turn(
            thread,
            req,
            media,
            should_consider_questions,
            &resolved_style,
            answers_music.as_deref(),
            answers_captions.as_deref(),
            Some(&resolved_anim),
        );
    }

    let clips_summary: Vec<String> = media
        .probes
        .iter()
        .map(|p| format!("{} ({}x{}, {:.1}s, audio={})", p.filename, p.width, p.height, p.duration_sec, p.has_audio))
        .collect();
    let quotes_summary = if media.subtitle_quotes.is_empty() {
        "none".to_string()
    } else {
        media.subtitle_quotes.join(" | ")
    };
    let history: Vec<String> = thread
        .messages
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| format!("{}: {}", m.role, truncate(&m.text, 160)))
        .collect();

    let house_rules = knowledge.block(
        &["Mission", "Taste", "Effects vocabulary", "Interview rules", "Originality"],
        &["brief"],
        6500,
    );
    let reference_note = if thread.reference_id.is_some() {
        "Reference video attached: yes. The reference sets aspect ratio, length and cut rhythm, so do not ask about them."
    } else {
        "Reference video attached: no. Rules that mention the reference apply only when one is attached."
    };
    let system_prompt = format!(
        "You are CutCraft's interactive AI Video Director (like T3 Code for short-form edits).\n\
         All 10 styles use full-bleed 9:16 CapCut-style cuts (rebound swing, liquid wave ripple, bloom flash, radial zoom-blur, whip mirror), ghost beat trails, real studio SFX/music, and borderless kinetic captions:\n\
         Styles: velocity (Phonk Speed-Ramp), cinematic (Cinema Hook full-bleed), dark_psych (Dark Psych/Sigma), anime (AMV B&W impact frames), smooth (Smooth Flow transitions), aesthetic (Sad/Dreamy halation), hype (Hype/Sports punches), horror (Horror Dread), story (Story/POV animated cuts), meme (Meme/Brainrot).\n\
         Attached clips: [{}]\n\
         Subtitle hook quotes found: {}\n\
         Music attached/URL: {}\n\
         Recent thread: {}\n\
         {reference_note}\n\
         Should ask clarifying questions if creative direction is open? {}\n\
         RULES:\n\
         - If creative direction is open (and should_ask=true), return ONLY JSON with action='ask' and 1-3 crisp multiple-choice questions tailored to the actual clips/quotes (e.g. style, audio/dialogue vs beat, kinetic captions). Put the best option first with recommended=true.\n\
         - Otherwise (user answered questions, gave clear style+direction, or asked for a revision), return ONLY JSON with action='build' and the exact resolved blueprint. Never put vague generic filler like 'fast-paced edit with zoom' in `director_notes`; name specific grade, transitions, beat anchors, and typed effects.\n\
         JSON schemas:\n\
         ASK: {{\"action\":\"ask\",\"reply\":\"1-2 crisp sentences\",\"questions\":[{{\"id\":\"style\",\"header\":\"Edit Style\",\"question\":\"...\",\"multi_select\":false,\"options\":[{{\"label\":\"...\",\"value\":\"velocity\",\"description\":\"...\",\"recommended\":true}}]}}]}}\n\
         BUILD: {{\"action\":\"build\",\"reply\":\"1-2 crisp sentences\",\"style_id\":\"velocity\",\"music_mode\":\"dialogue_drop|beat|original\",\"dialogue_hook\":true,\"captions_mode\":\"kinetic|hook_only|none\",\"animation_level\":\"hyper|dynamic|classic\",\"top_title\":\"\",\"bottom_tag\":\"\",\"hook_captions\":[],\"duration_sec\":18.0,\"bw_post_drop\":false,\"director_notes\":\"Concrete layer notes: grade palette, beat drop timing, camera moves, and typed FX\",\"sequence_name\":\"Short_Safe_Name\"}}{house_rules}",
        clips_summary.join("; "),
        quotes_summary,
        if has_music_input { "yes" } else { "no" },
        if history.is_empty() { "start of thread".to_string() } else { history.join(" || ") },
        should_consider_questions
    );

    let user_msg = format!(
        "User message: {}\nSelected style chip: {:?}\nQuestion answers: {:?}\nMusic URL: {:?}\nCustom captions: {:?}\nDuration hint: {:?}",
        req.text, req.style_id, req.answers, req.music_url, req.captions_text, req.duration_sec
    );

    match call_llm_tracked(
        &preset,
        api_key,
        &system_prompt,
        &user_msg,
        &[],
        900,
        28,
        "director_chat",
        None,
        usage_tracker,
    )
    .await
    {
        Ok(out) => match extract_json_object(&out.text) {
            Ok(v) => {
                let action = v["action"].as_str().unwrap_or("build");
                if action == "ask" && should_consider_questions {
                    if let Ok(qs) = serde_json::from_value::<Vec<crate::threads::DirectorQuestion>>(
                        v["questions"].clone(),
                    ) {
                        if !qs.is_empty() {
                            let reply = v["reply"]
                                .as_str()
                                .unwrap_or("Let's dial in the direction before I start cutting:")
                                .to_string();
                            return DirectorTurnOutcome::Ask { reply, questions: qs };
                        }
                    }
                }
                let st_id = answers_style
                    .as_deref()
                    .or_else(|| v["style_id"].as_str())
                    .unwrap_or(&resolved_style);
                let style = crate::pipeline::edit_planner::style_by_id(st_id);
                let music_mode = answers_music
                    .as_deref()
                    .or_else(|| v["music_mode"].as_str())
                    .unwrap_or_else(|| {
                        if !media.subtitle_quotes.is_empty() && matches!(style.id, "cinematic" | "dark_psych" | "story") {
                            "dialogue_drop"
                        } else {
                            "beat"
                        }
                    });
                let dlg_hook = v["dialogue_hook"]
                    .as_bool()
                    .unwrap_or(music_mode == "dialogue_drop");
                let cap_mode = answers_captions
                    .as_deref()
                    .or_else(|| v["captions_mode"].as_str())
                    .unwrap_or_else(|| {
                        if matches!(style.id, "horror") { "none" }
                        else if matches!(style.id, "dark_psych" | "story" | "meme" | "cinematic" | "anime" | "hype" | "velocity") { "kinetic" }
                        else { "hook_only" }
                    });
                let anim_level = answers_anim
                    .as_deref()
                    .or(req.animation_level.as_deref())
                    .or_else(|| v["animation_level"].as_str())
                    .unwrap_or(&resolved_anim);
                let top_title = v["top_title"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let bottom_tag = v["bottom_tag"].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let mut cap_preview: Vec<String> = req
                    .captions_text
                    .as_deref()
                    .or(thread.captions_text.as_deref())
                    .map(|s| s.split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                    .unwrap_or_default();
                if cap_preview.is_empty() {
                    if let Some(arr) = v["hook_captions"].as_array() {
                        cap_preview = arr.iter().filter_map(|x| x.as_str().map(String::from)).collect();
                    }
                }
                if cap_preview.is_empty() && cap_mode != "none" {
                    cap_preview = media.subtitle_quotes.iter().take(2).cloned().collect();
                }
                let dur = req
                    .duration_sec
                    .or(thread.duration_sec)
                    .or_else(|| v["duration_sec"].as_f64())
                    .unwrap_or(style.target_sec)
                    .clamp(6.0, 180.0);
                let bw_drop = v["bw_post_drop"].as_bool().unwrap_or(false);
                let notes = v["director_notes"].as_str().map(String::from);
                let seq_name = v["sequence_name"].as_str().map(String::from);
                let music_url = req
                    .music_url
                    .as_deref()
                    .or(thread.music_url.as_deref())
                    .filter(|s| !s.trim().is_empty());

                let bp = crate::threads::build_blueprint(
                    style.id,
                    music_mode,
                    music_url,
                    media.has_audio_file,
                    dlg_hook,
                    cap_mode,
                    cap_preview,
                    Some(dur),
                    bw_drop,
                    notes,
                    seq_name,
                    Some(anim_level),
                    top_title,
                    bottom_tag,
                );
                let reply = v["reply"]
                    .as_str()
                    .unwrap_or("Locked the blueprint — building and rendering your edit now.")
                    .to_string();
                DirectorTurnOutcome::Build { reply, blueprint: bp }
            }
            Err(_) => fallback_director_turn(
                thread,
                req,
                media,
                should_consider_questions,
                &resolved_style,
                answers_music.as_deref(),
                answers_captions.as_deref(),
                Some(&resolved_anim),
            ),
        },
        Err(_) => fallback_director_turn(
            thread,
            req,
            media,
            should_consider_questions,
            &resolved_style,
            answers_music.as_deref(),
            answers_captions.as_deref(),
            Some(&resolved_anim),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn fallback_director_turn(
    thread: &crate::threads::DirectorThread,
    req: &crate::threads::ThreadMessageRequest,
    media: &crate::threads::MediaInspection,
    ask: bool,
    resolved_style: &str,
    ans_music: Option<&str>,
    ans_captions: Option<&str>,
    ans_anim: Option<&str>,
) -> DirectorTurnOutcome {
    use crate::threads::{DirectorQuestion, QuestionOption, build_blueprint};

    if ask {
        let clip_label = media
            .probes
            .first()
            .map(|p| p.filename.as_str())
            .unwrap_or("your clip");
        let has_subs = !media.subtitle_quotes.is_empty();
        let has_audio = media.probes.iter().any(|p| p.has_audio);
        let mut qs = Vec::new();

        if req.style_id.is_none() && crate::pipeline::edit_planner::infer_style(&req.text).is_none() {
            qs.push(DirectorQuestion {
                id: "style".to_string(),
                header: "Edit Style".to_string(),
                question: format!("What kind of viral edit should I build from {}?", clip_label),
                multi_select: false,
                options: vec![
                    QuestionOption {
                        label: "Phonk Velocity".to_string(),
                        value: "velocity".to_string(),
                        description: Some("Full 9:16 · slow-mo buildup → white flash drop → speed ramps & whip blur".to_string()),
                        recommended: !has_subs,
                    },
                    QuestionOption {
                        label: "Cinema Hook (Movie / TV)".to_string(),
                        value: "cinematic".to_string(),
                        description: Some("21:9 cinema bars · spoken quote buildup → bass drop + top-bar hook".to_string()),
                        recommended: has_subs,
                    },
                    QuestionOption {
                        label: "Dark Psych / Sigma".to_string(),
                        value: "dark_psych".to_string(),
                        description: Some("#000 canvas · 4:3 dark frame · white+red title & black dips".to_string()),
                        recommended: false,
                    },
                    QuestionOption {
                        label: "AMV Impact".to_string(),
                        value: "anime".to_string(),
                        description: Some("B&W 2-frame impact flashes · fast beat cuts & chroma hits".to_string()),
                        recommended: false,
                    },
                    QuestionOption {
                        label: "Sad / Aesthetic".to_string(),
                        value: "aesthetic".to_string(),
                        description: Some("Dreamy glow · 35mm grain · slow floating cuts".to_string()),
                        recommended: false,
                    },
                ],
            });
        }

        if req.music_url.as_deref().unwrap_or("").trim().is_empty() && !media.has_audio_file {
            let mut m_opts = Vec::new();
            if has_audio {
                m_opts.push(QuestionOption {
                    label: "Dialogue hook + built-in beat drop".to_string(),
                    value: "dialogue_drop".to_string(),
                    description: Some("Keeps the clip's opening spoken line, then slams into a beat drop".to_string()),
                    recommended: has_subs,
                });
            }
            m_opts.push(QuestionOption {
                label: "Built-in style beat + SFX".to_string(),
                value: "beat".to_string(),
                description: Some("Synthesized Phonk / Cinema / Dark beat bed with risers & bass hits".to_string()),
                recommended: !has_subs,
            });
            if has_audio {
                m_opts.push(QuestionOption {
                    label: "Original clip audio only".to_string(),
                    value: "original".to_string(),
                    description: Some("Uses the clip's own audio without adding a beat".to_string()),
                    recommended: false,
                });
            }
            qs.push(DirectorQuestion {
                id: "music".to_string(),
                header: "Audio & Beat".to_string(),
                question: "How should I drive the soundtrack and beat drop?".to_string(),
                multi_select: false,
                options: m_opts,
            });
        }

        if req.captions_text.as_deref().unwrap_or("").trim().is_empty() {
            let quote_hint = media
                .subtitle_quotes
                .first()
                .map(|q| format!("Uses \"{}\" cleanly above faces", q))
                .unwrap_or_else(|| "Short hook line at top without covering faces".to_string());
            qs.push(DirectorQuestion {
                id: "captions".to_string(),
                header: "Captions".to_string(),
                question: "How should on-screen text look?".to_string(),
                multi_select: false,
                options: vec![
                    QuestionOption {
                        label: "Top hook bar only".to_string(),
                        value: "hook_only".to_string(),
                        description: Some(quote_hint),
                        recommended: true,
                    },
                    QuestionOption {
                        label: "Kinetic beat captions".to_string(),
                        value: "kinetic".to_string(),
                        description: Some("Multiple punchy lines timed across the edit".to_string()),
                        recommended: false,
                    },
                    QuestionOption {
                        label: "No text — clean frame".to_string(),
                        value: "none".to_string(),
                        description: Some("Zero captions, pure visuals".to_string()),
                        recommended: false,
                    },
                ],
            });
        }

        if !qs.is_empty() {
            let intro = if let Some(q) = media.subtitle_quotes.first() {
                format!(
                    "Loaded **{}** ({:.0}s) with subtitles (e.g. *\"{}\"*). Pick how you want this cut:",
                    clip_label, media.total_duration_sec, q
                )
            } else {
                format!(
                    "Loaded **{}** ({:.0}s). Tell me the direction before I cut:",
                    clip_label, media.total_duration_sec
                )
            };
            return DirectorTurnOutcome::Ask {
                reply: intro,
                questions: qs,
            };
        }
    }

    let style = crate::pipeline::edit_planner::style_by_id(resolved_style);
    let music_mode = ans_music.unwrap_or_else(|| {
        if !media.subtitle_quotes.is_empty() && matches!(style.id, "cinematic" | "dark_psych" | "story") {
            "dialogue_drop"
        } else {
            "beat"
        }
    });
    let dlg_hook = music_mode == "dialogue_drop";
    let cap_mode = ans_captions.unwrap_or_else(|| {
        if matches!(style.id, "horror") { "none" }
        else if matches!(style.id, "dark_psych" | "story" | "meme" | "cinematic" | "anime" | "hype" | "velocity") { "kinetic" }
        else { "hook_only" }
    });
    let cap_preview: Vec<String> = req
        .captions_text
        .as_deref()
        .or(thread.captions_text.as_deref())
        .map(|s| s.split('|').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            if cap_mode == "none" {
                vec![]
            } else {
                media.subtitle_quotes.iter().take(2).cloned().collect()
            }
        });
    let music_url = req
        .music_url
        .as_deref()
        .or(thread.music_url.as_deref())
        .filter(|s| !s.trim().is_empty());
    let dur = req.duration_sec.or(thread.duration_sec).unwrap_or(style.target_sec);

    let bp = build_blueprint(
        style.id,
        music_mode,
        music_url,
        media.has_audio_file,
        dlg_hook,
        cap_mode,
        cap_preview,
        Some(dur),
        req.text.to_lowercase().contains("b&w") || req.text.to_lowercase().contains("black and white"),
        None,
        None,
        ans_anim,
        None,
        None,
    );
    DirectorTurnOutcome::Build {
        reply: format!("Locked **{}** — mining hero moments and rendering your edit now.", style.label),
        blueprint: bp,
    }
}


#[cfg(test)]
mod opencode_tests {
    use super::*;

    /// Lines copied from a real `opencode run --format json` against a route that returned 503.
    const STEP_START: &str = r#"{"type":"step_start","timestamp":1796830506756,"sessionID":"ses_x","part":{"id":"prt_1","sessionID":"ses_x","messageID":"msg_1","type":"step-start"}}"#;
    fn retry(attempt: u64) -> String {
        format!(
            r#"{{"type":"retry","timestamp":1796830506758,"sessionID":"ses_x","messageID":"msg_1","attempt":{attempt},"nextRetryAt":1796830509058,"error":{{"type":"provider.internal","message":"no channel for model deepseek-v4-flash","status":503}}}}"#
        )
    }

    fn feed_all(lines: &[String]) -> (OpencodeStream, Option<String>) {
        let mut s = OpencodeStream::default();
        for l in lines {
            if let Feed::Fail(why) = s.feed(l) {
                return (s, Some(why));
            }
        }
        (s, None)
    }

    #[test]
    fn a_provider_that_keeps_failing_is_stopped_at_the_third_attempt_with_its_message() {
        let (_, fail) = feed_all(&[STEP_START.into(), retry(2)]);
        assert!(fail.is_none(), "two attempts are still a retry");
        let (_, fail) = feed_all(&[STEP_START.into(), retry(2), retry(3)]);
        let why = fail.expect("stops at attempt 3");
        assert!(why.contains("no channel for model") && why.contains("HTTP 503"), "{why}");
    }

    #[test]
    fn the_reply_is_the_text_parts_and_the_usage_is_summed() {
        let lines: Vec<String> = vec![
            STEP_START.into(),
            r#"{"type":"text","part":{"id":"prt_2","type":"text","text":"{\"ok\":"}}"#.into(),
            r#"{"type":"text","part":{"id":"prt_2","type":"text","text":"{\"ok\": true}"}}"#.into(),
            r#"{"type":"step_finish","part":{"type":"step-finish","cost":0.0021,"tokens":{"input":120,"output":14,"reasoning":30,"cache":{"read":40,"write":5}}}}"#.into(),
        ];
        let (s, fail) = feed_all(&lines);
        assert!(fail.is_none());
        let out = s.finish("provider/model").unwrap();
        assert_eq!(out.text, "{\"ok\": true}", "a part that updates replaces its earlier text");
        assert_eq!(out.usage.input_tokens, 160);
        assert_eq!(out.usage.output_tokens, 14);
        assert_eq!(out.usage.thinking_tokens, 30);
        assert!((out.usage.cost_usd - 0.0021).abs() < 1e-9);
        assert_eq!(out.usage.resolved_model.as_deref(), Some("provider/model"));
    }

    #[test]
    fn an_error_event_fails_the_call_and_noise_is_ignored() {
        let (_, fail) = feed_all(&["not json".into(), r#"{"type":"tool_use","part":{}}"#.into(), r#"{"type":"error","error":{"name":"APIError","data":{"message":"bad key"}}}"#.into()]);
        assert_eq!(fail.as_deref(), Some("bad key"));
    }

    #[test]
    fn a_stream_with_no_text_is_an_error_not_an_empty_reply() {
        let (s, _) = feed_all(&[STEP_START.into()]);
        assert!(s.finish("m").err().expect("an error").to_string().contains("no text"));
    }

    #[test]
    fn model_ids_are_read_from_the_models_listing() {
        let out = "agentrouter/deepseek-v4-flash\nollama/gpt-oss:20b\nsome warning text\n\nagentrouter/deepseek-v4-flash\n";
        assert_eq!(parse_opencode_models(out), vec!["agentrouter/deepseek-v4-flash", "ollama/gpt-oss:20b"]);
    }

    #[test]
    fn reference_breakdown_prompt_and_director_validator_enforce_layer_contract() {
        use crate::dna::{Grade, GradeFit, GradeParams, Letterbox, Shot, ShotLabels, ShotMotion, Source, Transition};
        use crate::models::{AudioAnalysis, ShotSegment, VideoProbe};

        let root = crate::resolve_project_root();
        let skills = crate::skills::loader::discover_skills(&root, &[]);
        let k = PromptKnowledge::from_skills(&skills);

        let dna = crate::dna::EditDna {
            dna_version: "1".into(),
            generator: None,
            source: Source {
                fps: 30.0, width: 1080, height: 1920, analysis_width: Some(360),
                aspect: "9:16".into(), duration_sec: 2.0, frame_count: 60, vfr: false, has_audio: true,
            },
            cut_stats: None,
            shots: vec![Shot {
                index: 0, start_frame: 0, end_frame: 60, start_sec: 0.0, end_sec: 2.0, duration_sec: 2.0,
                transition_in: Transition::Start, dissolve_frames: None, motion: ShotMotion::default(),
                speed: json!({"mean": 1.0}), labels: ShotLabels::default(), layer_breakdown: None, reject: false,
            }],
            events: vec![], text_layers: vec![], overlays: vec![], branding: vec![],
            grade: Grade {
                graded: false, params: GradeParams::default(), fit: GradeFit::default(), stats: json!({}), lut: None,
            },
            letterbox: Letterbox::default(), audio: json!({}), unmatched: vec![], analysis: json!({}),
        };

        let (sys, usr) = build_reference_breakdown_prompts(&dna, &k);
        for token in [
            "background_compositing", "color_grade", "camera_motion",
            "typography_strokes", "overlays_bursts_tracking", "transitions_beat_sfx",
            "shape_layer_burst", "text_3d_plane_burst", "beat_sfx_anchor",
        ] {
            assert!(sys.contains(token), "system prompt missing {token}");
        }
        assert!(usr.contains("\"shot_index\":0") && usr.contains("\"end_ms\":2000"));

        let req = ChatRunRequest {
            message: "match edit".into(),
            skill_id: None,
            model: None,
            media_urls: vec![],
            local_files: vec![],
            options: Default::default(),
        };
        let analysis = ReferenceAnalysis {
            probe: VideoProbe {
                path: "/tmp/a.mp4".into(), filename: "a.mp4".into(), width: 1080, height: 1920,
                fps: 30.0, duration_sec: 2.0, has_audio: true, sample_rate: 48000, audio_channels: 2, codec: "h264".into(),
            },
            shots: vec![ShotSegment {
                index: 0, start_sec: 0.0, end_sec: 2.0, duration_sec: 2.0,
                motion_type: "static".into(), avg_motion: 0.1, framing: "full_9x16".into(), keyframe_path: None, description: None,
            }],
            audio: AudioAnalysis {
                bpm: 120.0, beats_sec: vec![0.0, 0.5], strong_onsets_sec: vec![],
                speech_segments: vec![], silence_segments: vec![], duration_sec: 2.0,
            },
            captions: vec![],
        };
        let (dir_sys, _) = build_director_timeline_prompts(&req, &analysis, &k);
        assert!(dir_sys.contains("shot_breakdowns") && dir_sys.contains("transitions_beat_sfx"));

        let vague_plan = DirectorEditPlan {
            sequence_name: Some("Edit".into()),
            director_notes: Some("fast-paced edit with zoom".into()),
            shot_overrides: vec![],
            refined_captions: vec![],
            shot_breakdowns: vec![],
        };
        let errs = validate_director_plan(&vague_plan, &analysis).unwrap_err();
        assert!(errs.iter().any(|e| e.contains("director_notes rejected")), "{errs:?}");
        assert!(errs.iter().any(|e| e.contains("shot_breakdowns cannot be empty")), "{errs:?}");
    }
}
