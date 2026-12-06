use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageEvent {
    pub timestamp: DateTime<Utc>,
    pub job_id: Option<String>,
    pub preset_id: String,
    pub provider_kind: String,
    pub model_name: String,
    pub reasoning_effort: String,
    pub phase: String, // "plan" | "director" | "test"
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub thinking_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: u64,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageBudget {
    pub daily_budget_usd: f64,
    pub daily_token_limit: u64,
}

impl Default for UsageBudget {
    fn default() -> Self {
        Self {
            daily_budget_usd: 10.0,
            daily_token_limit: 500_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedUsage {
    #[serde(default)]
    budget: UsageBudget,
    #[serde(default)]
    events: Vec<UsageEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelUsageBreakdown {
    pub model_name: String,
    pub provider_kind: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub thinking_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliToolStatus {
    pub name: String,
    pub binary: String,
    pub installed: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSnapshot {
    pub budget: UsageBudget,
    pub today_requests: u64,
    pub today_input_tokens: u64,
    pub today_output_tokens: u64,
    pub today_thinking_tokens: u64,
    pub today_total_tokens: u64,
    pub today_cost_usd: f64,
    pub all_time_requests: u64,
    pub all_time_total_tokens: u64,
    pub all_time_cost_usd: f64,
    pub by_model: Vec<ModelUsageBreakdown>,
    pub recent_events: Vec<UsageEvent>,
    pub cli_tools: Vec<CliToolStatus>,
}

#[derive(Clone)]
pub struct UsageTracker {
    root: PathBuf,
    inner: Arc<RwLock<PersistedUsage>>,
}

impl UsageTracker {
    pub fn load_or_default(root: &Path) -> Self {
        let path = Self::file_path(root);
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedUsage>(&s).ok())
            .unwrap_or_default();
        Self {
            root: root.to_path_buf(),
            inner: Arc::new(RwLock::new(data)),
        }
    }

    fn file_path(root: &Path) -> PathBuf {
        root.join("data").join("usage.json")
    }

    pub async fn record(&self, event: UsageEvent) {
        let mut guard = self.inner.write().await;
        guard.events.push(event);
        if guard.events.len() > 500 {
            let drain_count = guard.events.len() - 500;
            guard.events.drain(0..drain_count);
        }
        self.persist_locked(&guard);
    }

    pub async fn set_budget(&self, budget: UsageBudget) -> UsageSnapshot {
        {
            let mut guard = self.inner.write().await;
            guard.budget = UsageBudget {
                daily_budget_usd: budget.daily_budget_usd.max(0.1),
                daily_token_limit: budget.daily_token_limit.max(10_000),
            };
            self.persist_locked(&guard);
        }
        self.snapshot().await
    }

    pub async fn reset(&self) -> UsageSnapshot {
        {
            let mut guard = self.inner.write().await;
            guard.events.clear();
            self.persist_locked(&guard);
        }
        self.snapshot().await
    }

    fn persist_locked(&self, data: &PersistedUsage) {
        let path = Self::file_path(&self.root);
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if let Ok(json) = serde_json::to_string_pretty(data) {
            let _ = std::fs::write(path, json);
        }
    }

    pub async fn snapshot(&self) -> UsageSnapshot {
        let guard = self.inner.read().await;
        let today = Utc::now().date_naive();

        let mut today_requests = 0u64;
        let mut today_input = 0u64;
        let mut today_output = 0u64;
        let mut today_thinking = 0u64;
        let mut today_cost = 0.0f64;

        let mut all_requests = 0u64;
        let mut all_tokens = 0u64;
        let mut all_cost = 0.0f64;

        let mut map: HashMap<String, ModelUsageBreakdown> = HashMap::new();

        for ev in &guard.events {
            let ev_tokens = ev.input_tokens + ev.output_tokens + ev.thinking_tokens;
            all_requests += 1;
            all_tokens += ev_tokens;
            all_cost += ev.cost_usd;

            if ev.timestamp.date_naive() == today {
                today_requests += 1;
                today_input += ev.input_tokens;
                today_output += ev.output_tokens;
                today_thinking += ev.thinking_tokens;
                today_cost += ev.cost_usd;
            }

            let key = format!("{}::{}", ev.provider_kind, ev.model_name);
            let entry = map.entry(key).or_insert_with(|| ModelUsageBreakdown {
                model_name: ev.model_name.clone(),
                provider_kind: ev.provider_kind.clone(),
                requests: 0,
                input_tokens: 0,
                output_tokens: 0,
                thinking_tokens: 0,
                total_tokens: 0,
                cost_usd: 0.0,
            });
            entry.requests += 1;
            entry.input_tokens += ev.input_tokens;
            entry.output_tokens += ev.output_tokens;
            entry.thinking_tokens += ev.thinking_tokens;
            entry.total_tokens += ev_tokens;
            entry.cost_usd += ev.cost_usd;
        }

        let mut by_model: Vec<ModelUsageBreakdown> = map.into_values().collect();
        by_model.sort_by(|a, b| b.total_tokens.cmp(&a.total_tokens));

        let recent_events: Vec<UsageEvent> = guard
            .events
            .iter()
            .rev()
            .take(30)
            .cloned()
            .collect();

        UsageSnapshot {
            budget: guard.budget.clone(),
            today_requests,
            today_input_tokens: today_input,
            today_output_tokens: today_output,
            today_thinking_tokens: today_thinking,
            today_total_tokens: today_input + today_output + today_thinking,
            today_cost_usd: (today_cost * 10_000.0).round() / 10_000.0,
            all_time_requests: all_requests,
            all_time_total_tokens: all_tokens,
            all_time_cost_usd: (all_cost * 10_000.0).round() / 10_000.0,
            by_model,
            recent_events,
            cli_tools: detect_cli_tools(),
        }
    }
}

pub fn detect_cli_tools() -> Vec<CliToolStatus> {
    vec![
        probe_cli(
            "Antigravity CLI (agy -p)",
            "agy",
            "Run `agy` once in terminal to sign in for gemini-4-hydrogen / neon",
        ),
        probe_cli(
            "Claude Code CLI (claude -p)",
            "claude",
            "Uses your active Claude Code CLI login with --effort & exact JSON usage",
        ),
        probe_cli(
            "Gemini CLI (gemini -p)",
            "gemini",
            "Run `gemini` once in terminal to OAuth sign in (or set GEMINI_API_KEY)",
        ),
    ]
}

fn probe_cli(name: &str, bin: &str, note: &str) -> CliToolStatus {
    let installed = find_in_path(bin);
    CliToolStatus {
        name: name.to_string(),
        binary: bin.to_string(),
        installed,
        note: if installed {
            note.to_string()
        } else {
            format!("`{}` not found on PATH", bin)
        },
    }
}

fn find_in_path(bin: &str) -> bool {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let exts = if cfg!(windows) {
        vec!["", ".exe", ".cmd", ".ps1", ".bat"]
    } else {
        vec![""]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in &exts {
            if dir.join(format!("{}{}", bin, ext)).is_file() {
                return true;
            }
        }
    }
    false
}
