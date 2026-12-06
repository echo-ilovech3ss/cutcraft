use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPreset {
    pub id: String,
    pub label: String,
    pub provider: String,
    pub base_url: String,
    pub model_name: String,
    pub supports_tools: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub active_model_id: String,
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
            active_model_id: "qwen4-35b-a3b-local".to_string(),
            api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
            whisper_base_url: std::env::var("WHISPER_BASE_URL").unwrap_or_default(),
            whisper_api_key: std::env::var("WHISPER_API_KEY").unwrap_or_default(),
            whisper_model: "whisper-1".to_string(),
            extra_skill_dirs: Vec::new(),
            models: vec![
                ModelPreset {
                    id: "qwen4-35b-a3b-local".to_string(),
                    label: "Qwen 4 35B A3B (Local)".to_string(),
                    provider: "llama.cpp / Ollama".to_string(),
                    base_url: "http://127.0.0.1:11434/v1".to_string(),
                    model_name: "qwen4:35b-a3b".to_string(),
                    supports_tools: true,
                    note: "Fast local MoE — falls back to deterministic pipeline if offline".to_string(),
                },
                ModelPreset {
                    id: "lmstudio-local".to_string(),
                    label: "LM Studio Local (Qwen / OSS)".to_string(),
                    provider: "LM Studio".to_string(),
                    base_url: "http://127.0.0.1:1234/v1".to_string(),
                    model_name: "local-model".to_string(),
                    supports_tools: true,
                    note: "Connects to LM Studio server on port 1234".to_string(),
                },
                ModelPreset {
                    id: "gpt-oss-120b".to_string(),
                    label: "GPT-OSS 120B (OpenRouter / vLLM)".to_string(),
                    provider: "OpenAI-compatible".to_string(),
                    base_url: "https://openrouter.ai/api/v1".to_string(),
                    model_name: "openai/gpt-oss-120b".to_string(),
                    supports_tools: true,
                    note: "Cheap hosted MoE via OpenRouter or self-hosted vLLM".to_string(),
                },
                ModelPreset {
                    id: "deterministic-rust".to_string(),
                    label: "Deterministic Rust Engine (Zero LLM)".to_string(),
                    provider: "Built-in".to_string(),
                    base_url: "".to_string(),
                    model_name: "deterministic".to_string(),
                    supports_tools: false,
                    note: "Pure Rust CV + DSP + Skill pipeline, 0 API cost".to_string(),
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
}
