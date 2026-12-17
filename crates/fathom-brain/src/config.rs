//! Where models come from. Model files are never bundled or committed: the path (or URL)
//! comes from `config.json` in the Fathom home folder or from environment variables.
//!
//! config.json (all fields optional):
//! `{"local": {"server": "...\\llama-server.exe", "model": "...\\model.gguf", "ctx": 8192,
//!   "idle_secs": 300}, "openai": {"url": "http://localhost:11434/v1", "model": "qwen3:4b",
//!   "key_env": "OPENAI_API_KEY"}, "claude": {"model": "claude-sonnet-5-5"}}`
//!
//! Environment overrides: FATHOM_LLAMA_SERVER, FATHOM_MODEL_PATH, FATHOM_OPENAI_URL,
//! FATHOM_OPENAI_MODEL, FATHOM_OPENAI_KEY, ANTHROPIC_API_KEY, FATHOM_CLAUDE_MODEL,
//! ANTHROPIC_BASE_URL, ANTHROPIC_VERSION.

use crate::{
    claude::Claude,
    local::{LocalConfig, LocalLlama},
    openai::{Flavor, OpenAiCompat},
};
use fathom_core::{Model, home_dir};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrainKind {
    Local,
    OpenAi,
    Claude,
}

impl BrainKind {
    pub fn parse(s: &str) -> Option<BrainKind> {
        match s.to_ascii_lowercase().as_str() {
            "local" | "llama" => Some(BrainKind::Local),
            "openai" | "ollama" | "lmstudio" | "http" => Some(BrainKind::OpenAi),
            "claude" | "anthropic" => Some(BrainKind::Claude),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BrainConfig {
    raw: Value,
}

impl BrainConfig {
    pub fn load() -> BrainConfig {
        let raw = std::fs::read(home_dir().join("config.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        BrainConfig { raw }
    }

    fn s(&self, path: &[&str], env: &str) -> Option<String> {
        if let Ok(v) = std::env::var(env)
            && !v.is_empty()
        {
            return Some(v);
        }
        let mut v = &self.raw;
        for p in path {
            v = &v[*p];
        }
        v.as_str().map(str::to_string)
    }

    fn n(&self, path: &[&str]) -> Option<u64> {
        let mut v = &self.raw;
        for p in path {
            v = &v[*p];
        }
        v.as_u64()
    }

    /// The Anthropic key: environment first, then config. Never printed.
    pub fn anthropic_key(&self) -> Option<String> {
        self.s(&["claude", "key"], "ANTHROPIC_API_KEY")
    }

    pub fn local(&self) -> Result<LocalConfig, String> {
        let server = self.s(&["local", "server"], "FATHOM_LLAMA_SERVER").ok_or(
            "no llama-server configured: set FATHOM_LLAMA_SERVER or local.server in config.json",
        )?;
        let model = self.s(&["local", "model"], "FATHOM_MODEL_PATH").ok_or(
            "no model file configured: set FATHOM_MODEL_PATH or local.model in config.json",
        )?;
        let model_path = PathBuf::from(model);
        let label = format!(
            "local:{}",
            model_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("model")
        );
        Ok(LocalConfig {
            server_exe: server.into(),
            model_path,
            ctx: self.n(&["local", "ctx"]).unwrap_or(8192) as u32,
            gpu_layers: self.n(&["local", "gpu_layers"]).unwrap_or(99) as u32,
            idle_timeout: Duration::from_secs(self.n(&["local", "idle_secs"]).unwrap_or(300)),
            wait_ready: Duration::from_secs(60),
            log_path: Some(home_dir().join("llama-server.log")),
            label,
        })
    }
}

/// Build the requested backend. `model_override` replaces the default model name where the
/// backend has one (Claude, OpenAI-compatible).
pub fn build_model(
    kind: BrainKind,
    cfg: &BrainConfig,
    model_override: Option<&str>,
) -> Result<Box<dyn Model>, String> {
    match kind {
        BrainKind::Local => Ok(Box::new(LocalLlama::new(cfg.local()?))),
        BrainKind::OpenAi => {
            let url = cfg
                .s(&["openai", "url"], "FATHOM_OPENAI_URL")
                .unwrap_or_else(|| "http://localhost:11434/v1".into());
            let model = model_override
                .map(str::to_string)
                .or_else(|| cfg.s(&["openai", "model"], "FATHOM_OPENAI_MODEL"))
                .ok_or("no model name: set FATHOM_OPENAI_MODEL, openai.model in config.json or pass --model-name")?;
            let key = cfg.s(&["openai", "key"], "FATHOM_OPENAI_KEY").or_else(|| {
                cfg.s(&["openai", "key_env"], "FATHOM_OPENAI_KEY_ENV")
                    .and_then(|name| std::env::var(name).ok())
            });
            Ok(Box::new(OpenAiCompat::new(
                &url,
                &model,
                key,
                Flavor::Generic,
            )))
        }
        BrainKind::Claude => {
            let key = cfg
                .anthropic_key()
                .ok_or("no Anthropic API key: set ANTHROPIC_API_KEY (live Claude not available)")?;
            let model = model_override
                .map(str::to_string)
                .or_else(|| cfg.s(&["claude", "model"], "FATHOM_CLAUDE_MODEL"));
            let base = cfg.s(&["claude", "base_url"], "ANTHROPIC_BASE_URL");
            let ver = cfg.s(&["claude", "version"], "ANTHROPIC_VERSION");
            Ok(Box::new(Claude::new(
                &key,
                model.as_deref(),
                base.as_deref(),
                ver.as_deref(),
            )))
        }
    }
}
