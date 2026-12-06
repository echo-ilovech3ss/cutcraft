use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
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
            active_model_id: "openrouter-any".to_string(),
            api_key: std::env::var("OPENAI_API_KEY")
                .or_else(|_| std::env::var("OPENROUTER_API_KEY"))
                .unwrap_or_default(),
            whisper_base_url: std::env::var("WHISPER_BASE_URL").unwrap_or_default(),
            whisper_api_key: std::env::var("WHISPER_API_KEY").unwrap_or_default(),
            whisper_model: "whisper-1".to_string(),
            extra_skill_dirs: Vec::new(),
            models: vec![
                ModelPreset {
                    id: "openrouter-any".to_string(),
                    label: "OpenRouter (Any Frontier Model)".to_string(),
                    provider: "OpenRouter".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "https://openrouter.ai/api/v1".to_string(),
                    model_name: "anthropic/claude-sonnet-4".to_string(),
                    api_key: std::env::var("OPENROUTER_API_KEY").unwrap_or_default(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Director mode — inspects keyframes, beats & cuts to architect the Premiere timeline".to_string(),
                },
                ModelPreset {
                    id: "anthropic-claude".to_string(),
                    label: "Claude Sonnet 4 (Anthropic Direct)".to_string(),
                    provider: "Anthropic".to_string(),
                    provider_kind: ProviderKind::Anthropic,
                    base_url: "https://api.anthropic.com".to_string(),
                    model_name: "claude-sonnet-4-20250514".to_string(),
                    api_key: std::env::var("ANTHROPIC_API_KEY").unwrap_or_default(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Native Anthropic Messages API with keyframe vision & Director editing".to_string(),
                },
                ModelPreset {
                    id: "google-gemini".to_string(),
                    label: "Gemini 2.5 Pro (Google Direct)".to_string(),
                    provider: "Google AI".to_string(),
                    provider_kind: ProviderKind::Gemini,
                    base_url: "https://generativelanguage.googleapis.com".to_string(),
                    model_name: "gemini-2.5-pro".to_string(),
                    api_key: std::env::var("GEMINI_API_KEY").unwrap_or_default(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "Native Google Gemini API with multimodal keyframe inspection".to_string(),
                },
                ModelPreset {
                    id: "openai-direct".to_string(),
                    label: "GPT-4.1 / GPT-5 (OpenAI Direct)".to_string(),
                    provider: "OpenAI".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "https://api.openai.com/v1".to_string(),
                    model_name: "gpt-4.1".to_string(),
                    api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
                    intelligence_mode: IntelligenceMode::Director,
                    supports_vision: true,
                    supports_tools: true,
                    note: "OpenAI direct API in full Director mode".to_string(),
                },
                ModelPreset {
                    id: "qwen4-35b-a3b-local".to_string(),
                    label: "Qwen 4 35B A3B (Local Ollama)".to_string(),
                    provider: "Ollama / llama.cpp".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    model_name: "qwen4:35b-a3b".to_string(),
                    api_key: String::new(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Compact router mode optimized for local MoE models".to_string(),
                },
                ModelPreset {
                    id: "lmstudio-local".to_string(),
                    label: "LM Studio / Custom Local Endpoint".to_string(),
                    provider: "LM Studio".to_string(),
                    provider_kind: ProviderKind::OpenaiCompatible,
                    base_url: "http://127.0.0.1:1234/v1".to_string(),
                    model_name: "local-model".to_string(),
                    api_key: String::new(),
                    intelligence_mode: IntelligenceMode::Router,
                    supports_vision: false,
                    supports_tools: true,
                    note: "Any OpenAI-compatible local server on port 1234".to_string(),
                },
                ModelPreset {
                    id: "deterministic-rust".to_string(),
                    label: "Deterministic Rust Engine (Zero LLM)".to_string(),
                    provider: "Built-in".to_string(),
                    provider_kind: ProviderKind::Deterministic,
                    base_url: String::new(),
                    model_name: "deterministic".to_string(),
                    api_key: String::new(),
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
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
                return cfg;
            }
        }
        Self::default()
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
