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
    catalog,
    claude::Claude,
    local::{LocalConfig, LocalLlama},
    openai::{Flavor, OpenAiCompat},
    parallel::{Parallel, RaceTuning},
};
use fathom_core::{Model, home_dir};
use serde_json::Value;
use std::sync::Arc;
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
        let server = self.server()?;
        let model = self
            .s(&["local", "model"], "FATHOM_MODEL_PATH")
            .or_else(|| discover_model().map(|p| p.to_string_lossy().into_owned()))
            .ok_or(
                "no model file found: set FATHOM_MODEL_PATH or local.model in config.json, \
                 or put a .gguf in the Fathom data folder's `models` folder",
            )?;
        Ok(self.local_cfg(
            "local",
            server,
            PathBuf::from(model),
            300,
            "llama-server.log",
        ))
    }

    fn server(&self) -> Result<PathBuf, String> {
        self.s(&["local", "server"], "FATHOM_LLAMA_SERVER")
            .map(PathBuf::from)
            .or_else(discover_server)
            .ok_or_else(|| {
                "no llama-server found: set FATHOM_LLAMA_SERVER or local.server in config.json, \
                 or put llama-server.exe in the Fathom data folder's `llama` folder"
                    .to_string()
            })
    }

    fn local_cfg(
        &self,
        section: &str,
        server_exe: PathBuf,
        model_path: PathBuf,
        default_idle: u64,
        log: &str,
    ) -> LocalConfig {
        let label = format!(
            "{}:{}",
            section,
            model_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("model")
        );
        // The model's own needs first (Qwen4 MoE offload ...), then the user's `args`.
        let mut extra_args = catalog::extra_args_for(&model_path);
        if let Some(a) = self.raw[section]["args"].as_array() {
            extra_args.extend(a.iter().filter_map(|v| v.as_str().map(str::to_string)));
        }
        LocalConfig {
            server_exe,
            model_path,
            ctx: self.n(&[section, "ctx"]).unwrap_or(8192) as u32,
            gpu_layers: self.n(&[section, "gpu_layers"]).unwrap_or(99) as u32,
            idle_timeout: Duration::from_secs(
                self.n(&[section, "idle_secs"]).unwrap_or(default_idle),
            ),
            wait_ready: Duration::from_secs(60),
            log_path: Some(home_dir().join(log)),
            label,
            extra_args,
        }
    }

    /// How the second, stronger model runs beside the fast one. `off` turns it off,
    /// `race` (default when a backup model exists) runs both and lets the first valid
    /// answer win while the other one checks it.
    pub fn backup_mode(&self) -> BackupMode {
        match self
            .s(&["backup", "mode"], "FATHOM_BACKUP_MODE")
            .map(|m| m.to_ascii_lowercase())
            .as_deref()
        {
            Some("off" | "none" | "false" | "0") => BackupMode::Off,
            _ => BackupMode::Race,
        }
    }

    /// The backup model's launch settings, or `None` if there is none (or it is turned off).
    /// Order: FATHOM_BACKUP_MODEL / backup.model, then a Qwen4 file, then a Qwen3.5 9B, then
    /// a Gemma 4 E4B in the models folder. It never picks the fast model's own file.
    pub fn backup_local(&self, fast: &LocalConfig) -> Option<LocalConfig> {
        if self.backup_mode() == BackupMode::Off {
            return None;
        }
        let path = self
            .s(&["backup", "model"], "FATHOM_BACKUP_MODEL")
            .map(PathBuf::from)
            .or_else(|| discover_backup(&fast.model_path))?;
        if path == fast.model_path || !path.is_file() {
            return None;
        }
        // A backup that is idle for two minutes is unloaded, so its RAM/VRAM comes back.
        Some(self.local_cfg(
            "backup",
            fast.server_exe.clone(),
            path,
            120,
            "llama-server-backup.log",
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupMode {
    Off,
    Race,
}

fn gguf_files() -> Vec<(PathBuf, u64)> {
    let mut found = Vec::new();
    for root in search_roots() {
        if let Ok(rd) = std::fs::read_dir(root.join("models")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
                    && let Ok(m) = e.metadata()
                {
                    found.push((p, m.len()));
                }
            }
        }
    }
    found
}

/// Pick the backup among the downloaded models: Qwen4, then Qwen3.5 9B, then Gemma 4 E4B.
fn discover_backup(fast: &std::path::Path) -> Option<PathBuf> {
    let name = |p: &PathBuf| {
        p.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let rank = |p: &PathBuf| {
        let n = name(p);
        if n.contains("mmproj") || n.contains("engram") || n.contains("uncensored") {
            None
        } else if n.contains("qwen4") {
            Some(0)
        } else if n.contains("qwen3.5-9b") {
            Some(1)
        } else if n.contains("e4b") && n.contains("gemma") {
            Some(2)
        } else {
            None
        }
    };
    let mut c: Vec<(u8, PathBuf)> = gguf_files()
        .into_iter()
        .filter(|(p, _)| p != fast)
        .filter_map(|(p, _)| rank(&p).map(|r| (r, p)))
        .collect();
    c.sort();
    c.into_iter().next().map(|(_, p)| p)
}

/// Folders searched, in order, when nothing is configured: the Fathom data folder, then
/// the benchmark folder this project was developed with (`~/fathom-bench`).
fn search_roots() -> Vec<PathBuf> {
    let mut v = vec![home_dir()];
    if let Some(u) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        v.push(PathBuf::from(u).join("fathom-bench"));
    }
    v
}

/// A llama-server binary (CUDA build preferred, then any) in a known place.
fn discover_server() -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    for root in search_roots() {
        for sub in ["llama", "cuda", "vulkan", "."] {
            let p = root.join(sub).join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// A .gguf in a known `models` folder; the 4B Qwen3.5 the benchmark settled on wins,
/// then any other Qwen, then the smallest file.
fn discover_model() -> Option<PathBuf> {
    let mut found = gguf_files();
    let rank = |p: &PathBuf| {
        let n = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if n.contains("uncensored") || n.contains("mmproj") {
            3
        } else if n.contains("qwen3.5-4b") {
            0
        } else if n.contains("qwen") {
            1
        } else {
            2
        }
    };
    found.sort_by_key(|(p, len)| (rank(p), *len));
    found.into_iter().next().map(|(p, _)| p)
}

/// Build the requested backend. `model_override` replaces the default model name where the
/// backend has one (Claude, OpenAI-compatible).
pub fn build_model(
    kind: BrainKind,
    cfg: &BrainConfig,
    model_override: Option<&str>,
) -> Result<Box<dyn Model>, String> {
    match kind {
        BrainKind::Local => {
            let fast_cfg = cfg.local()?;
            // A second, stronger model beside the fast one when one is installed.
            let backup = cfg.backup_local(&fast_cfg);
            let fast: Arc<dyn Model> = Arc::new(LocalLlama::new(fast_cfg));
            Ok(match backup {
                Some(b) => Box::new(Parallel::new(
                    fast,
                    Arc::new(LocalLlama::new(b)),
                    RaceTuning::default(),
                )),
                None => Box::new(ArcModel(fast)),
            })
        }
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

/// `Box<dyn Model>` view of a shared model (when no backup wraps it).
struct ArcModel(Arc<dyn Model>);

impl Model for ArcModel {
    fn name(&self) -> String {
        self.0.name()
    }
    fn state(&self) -> fathom_core::ModelState {
        self.0.state()
    }
    fn warm_up(&self) {
        self.0.warm_up()
    }
    fn step(
        &self,
        req: &fathom_core::StepRequest<'_>,
    ) -> Result<fathom_core::StepReply, fathom_core::ModelError> {
        self.0.step(req)
    }
    fn pick_app(&self, q: &str, c: &[String]) -> Result<Option<usize>, fathom_core::ModelError> {
        self.0.pick_app(q, c)
    }
    fn reset(&self) {
        self.0.reset()
    }
}
