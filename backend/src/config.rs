use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    AgyCli,
    ClaudeCli,
    GeminiCli,
    /// `opencode run`, which reaches every provider configured in the user's OpenCode (DeepSeek, GPT-OSS, any open model).
    OpencodeCli,
    OpenaiCompatible,
    Anthropic,
    Gemini,
    Deterministic,
}

impl Default for ProviderKind {
    fn default() -> Self {
        Self::OpenaiCompatible
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IntelligenceMode {
    /// Smart frontier models: receive full shot/beat/caption telemetry (+ keyframes if vision)
    /// and architect per-shot motion curves, transitions, V2 accents, and captions.
    Director,
    /// Small/cheap/local models: thin JSON router & sequence naming only.
    Router,
    /// Zero LLM calls — 100% deterministic Rust DSP + CV pipeline.
    Off,
}

impl Default for IntelligenceMode {
    fn default() -> Self {
        Self::Director
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPreset {
    pub id: String,
    pub label: String,
    pub provider: String,
    #[serde(default)]
    pub provider_kind: ProviderKind,
    pub base_url: String,
    pub model_name: String,
    #[serde(default)]
    pub api_key: String,
    /// Reasoning effort: "low" | "medium" | "high" | "xhigh" | "max"
    #[serde(default = "default_effort")]
    pub reasoning_effort: String,
    #[serde(default)]
    pub intelligence_mode: IntelligenceMode,
    #[serde(default)]
    pub supports_vision: bool,
    #[serde(default = "default_true")]
    pub supports_tools: bool,
    #[serde(default)]
    pub note: String,
}

fn default_true() -> bool {
    true
}

fn default_effort() -> String {
    "high".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub active_model_id: String,
    /// Global fallback API key when a preset's own `api_key` is empty.
    pub api_key: String,
    pub whisper_base_url: String,
    pub whisper_api_key: String,
    pub whisper_model: String,
    pub extra_skill_dirs: Vec<String>,
    pub models: Vec<ModelPreset>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 8420,
            active_model_id: "agy-hydrogen-high".to_string(),
            api_key: std::env::var("OPENAI_API_KEY")
                .or_else(|_| std::env::var("OPENROUTER_API_KEY"))
                .unwrap_or_default(),
            whisper_base_url: std::env::var("WHISPER_BASE_URL").unwrap_or_default(),
            whisper_api_key: std::env::var("WHISPER_API_KEY").unwrap_or_default(),
            whisper_model: "whisper-1".to_string(),
            extra_skill_dirs: Vec::new(),
            models: vec![
                ModelPreset {
                    id: "agy-hydrogen-high".to_string(),
                    label: "Antigravity CLI — Gemini 4 Hydrogen (High)".to_string(),
                    provider: "agy -p".to_string(),
                    provider_kind: ProviderKind::AgyCli,
                    base_url: "cli://agy".to_string(),
                    model_name: "gemini-4-hydrogen-high".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Calls `agy -p --model gemini-4-hydrogen-high --effort high` using your CLI login".to_string(),
                },
                ModelPreset {
                    id: "agy-hydrogen-xhigh".to_string(),
                    label: "Antigravity CLI — Gemini 4 Hydrogen (XHigh)".to_string(),
                    provider: "agy -p".to_string(),
                    provider_kind: ProviderKind::AgyCli,
                    base_url: "cli://agy".to_string(),
                    model_name: "gemini-4-hydrogen-xhigh".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "xhigh".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Calls `agy -p --model gemini-4-hydrogen-xhigh --effort xhigh` for deep creative edits".to_string(),
                },
                ModelPreset {
                    id: "claude-cli-high".to_string(),
                    label: "Claude Code CLI (claude -p · High)".to_string(),
                    provider: "claude -p".to_string(),
                    provider_kind: ProviderKind::ClaudeCli,
                    base_url: "cli://claude".to_string(),
                    model_name: "default".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Uses your active `claude -p` login with exact token & USD usage tracking".to_string(),
                },
                ModelPreset {
                    id: "gemini-cli-hydrogen".to_string(),
                    label: "Gemini CLI — Gemini 4 Hydrogen (gemini -p)".to_string(),
                    provider: "gemini -p".to_string(),
                    provider_kind: ProviderKind::GeminiCli,
                    base_url: "cli://gemini".to_string(),
                    model_name: "gemini-4-hydrogen".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Calls `gemini -p -m gemini-4-hydrogen -o json` via your Gemini CLI login".to_string(),
                },
                ModelPreset {
                    id: "openrouter-any".to_string(),
                    label: "OpenRouter (Any Frontier Model)".to_string(),
                    provider: "OpenRouter".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "https://openrouter.ai/api/v1".to_string(),
                    model_name: "anthropic/claude-sonnet-4".to_string(),
                    api_key: std::env::var("OPENROUTER_API_KEY").unwrap_or_default(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Director mode — inspects keyframes, beats & cuts to architect the Premiere timeline".to_string(),
                },
                ModelPreset {
                    id: "anthropic-claude".to_string(),
                    label: "Claude Sonnet 4 (Anthropic API)".to_string(),
                    provider: "Anthropic".to_string(),
                    provider_kind: ProviderKind::Anthropic,
                    base_url: "https://api.anthropic.com".to_string(),
                    model_name: "claude-sonnet-4-20250514".to_string(),
                    api_key: std::env::var("ANTHROPIC_API_KEY").unwrap_or_default(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Native Anthropic Messages API with keyframe vision & Director editing".to_string(),
                },
                ModelPreset {
                    id: "google-gemini".to_string(),
                    label: "Gemini 2.5 Pro (Google API)".to_string(),
                    provider: "Google AI".to_string(),
                    provider_kind: ProviderKind::Gemini,
                    base_url: "https://generativelanguage.googleapis.com".to_string(),
                    model_name: "gemini-2.5-pro".to_string(),
                    api_key: std::env::var("GEMINI_API_KEY").unwrap_or_default(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Native Google Gemini API with multimodal keyframe inspection".to_string(),
                },
                ModelPreset {
                    id: "opencode".to_string(),
                    label: "OpenCode (any model you have set up)".to_string(),
                    provider: "opencode run".to_string(),
                    provider_kind: ProviderKind::OpencodeCli,
                    base_url: "cli://opencode".to_string(),
                    model_name: "default".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "high".to_string(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Runs `opencode run` with your OpenCode providers. Choose Fetch available models to list the `provider/model` ids from `opencode models`, then pick DeepSeek Flash, GPT-OSS or any other. `default` uses OpenCode's own default.".to_string(),
                },
                ModelPreset {
                    id: "deepseek-api".to_string(),
                    label: "DeepSeek (OpenAI-compatible API)".to_string(),
                    provider: "DeepSeek".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "https://api.deepseek.com/v1".to_string(),
                    model_name: "deepseek-chat".to_string(),
                    api_key: std::env::var("DEEPSEEK_API_KEY").unwrap_or_default(),
                    reasoning_effort: "medium".to_string(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Set your DeepSeek key, choose Fetch available models and pick the Flash model your account lists.".to_string(),
                },
                ModelPreset {
                    id: "gpt-oss-local".to_string(),
                    label: "GPT-OSS (local Ollama)".to_string(),
                    provider: "Ollama".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    model_name: "gpt-oss:20b".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "medium".to_string(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Run `ollama pull gpt-oss:20b` first. Works the same with LM Studio, vLLM or a llama.cpp server: change the base URL.".to_string(),
                },
                ModelPreset {
                    id: "openai-compatible-custom".to_string(),
                    label: "Custom OpenAI-compatible endpoint".to_string(),
                    provider: "Custom".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: String::new(),
                    model_name: String::new(),
                    api_key: String::new(),
                    reasoning_effort: "medium".to_string(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Any server that answers POST /chat/completions: Groq, Together, Fireworks, a proxy, or your own. Fill in the base URL, key and model.".to_string(),
                },
                ModelPreset {
                    id: "qwen4-35b-a3b-local".to_string(),
                    label: "Qwen 4 35B A3B (Local Ollama)".to_string(),
                    provider: "Ollama / llama.cpp".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    model_name: "qwen4:35b-a3b".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "medium".to_string(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Compact router mode optimized for local MoE models".to_string(),
                },
                ModelPreset {
                    id: "deterministic-rust".to_string(),
                    label: "Deterministic Rust Engine (Zero LLM)".to_string(),
                    provider: "Built-in".to_string(),
                    provider_kind: ProviderKind::Deterministic,
                    base_url: String::new(),
                    model_name: "deterministic".to_string(),
                    api_key: String::new(),
                    reasoning_effort: "low".to_string(),
                    intelligence_mode: IntelligenceMode::Off,
                    supports_vision: false,
                    supports_tools: false,
                    note: "Pure Rust CV + FFT DSP + Skill pipeline, zero API calls".to_string(),
                },
            ],
        }
    }
}

impl AppConfig {
    pub fn config_path(root: &Path) -> PathBuf {
        root.join("data").join("config.json")
    }

    pub fn load_or_default(root: &Path) -> Self {
        let path = Self::config_path(root);
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                cfg.add_new_builtin_presets();
                return cfg;
            }
        }
        Self::default()
    }

    /// A saved config predates presets added later. Adds the missing built-in ones and leaves every preset the
    /// user already has, edited or not, exactly as it is.
    pub fn add_new_builtin_presets(&mut self) {
        let have: std::collections::HashSet<String> = self.models.iter().map(|m| m.id.clone()).collect();
        let fresh: Vec<ModelPreset> = Self::default().models.into_iter().filter(|m| !have.contains(&m.id)).collect();
        self.models.extend(fresh);
    }

    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        let path = Self::config_path(root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn active_preset(&self, override_id: Option<&str>) -> ModelPreset {
        let target = override_id.unwrap_or(&self.active_model_id);
        self.models
            .iter()
            .find(|m| m.id == target || m.model_name == target)
            .cloned()
            .unwrap_or_else(|| self.models[0].clone())
    }

    pub fn resolve_api_key<'a>(&'a self, preset: &'a ModelPreset) -> &'a str {
        if !preset.api_key.trim().is_empty() {
            preset.api_key.trim()
        } else {
            self.api_key.trim()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_models_are_available_out_of_the_box() {
        let c = AppConfig::default();
        for id in ["opencode", "deepseek-api", "gpt-oss-local", "openai-compatible-custom"] {
            assert!(c.models.iter().any(|m| m.id == id), "{id}");
        }
        let oc = c.models.iter().find(|m| m.id == "opencode").unwrap();
        assert_eq!(oc.provider_kind, ProviderKind::OpencodeCli);
        let ids: std::collections::HashSet<_> = c.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids.len(), c.models.len(), "preset ids are unique");
    }

    #[test]
    fn an_older_saved_config_gains_the_new_presets_and_keeps_its_own_edits() {
        let mut old = AppConfig::default();
        old.models.retain(|m| m.id != "opencode" && m.id != "gpt-oss-local");
        old.models.iter_mut().find(|m| m.id == "deepseek-api").unwrap().model_name = "my-flash".into();
        old.add_new_builtin_presets();
        assert!(old.models.iter().any(|m| m.id == "opencode"));
        assert!(old.models.iter().any(|m| m.id == "gpt-oss-local"));
        assert_eq!(old.models.iter().find(|m| m.id == "deepseek-api").unwrap().model_name, "my-flash");
        let n = old.models.len();
        old.add_new_builtin_presets();
        assert_eq!(old.models.len(), n, "running it twice adds nothing");
    }

    #[test]
    fn the_provider_kind_serialises_as_a_snake_case_word() {
        assert_eq!(serde_json::to_string(&ProviderKind::OpencodeCli).unwrap(), "\"opencode_cli\"");
    }
}
