//! The default local brain: a llama.cpp `llama-server` child process on localhost.
//!
//! Why not in-process (the `llama-cpp-2` crate): it compiles llama.cpp from source and this
//! PC has no CMake and no CUDA toolkit (see docs/FEATURES.md for the exact check). The server
//! runs the same engine, takes the same strict JSON schema, keeps the prompt prefix cached
//! and can use the official CUDA/Vulkan builds, so M3 ships with it and in-process stays a
//! follow-up behind the same `Model` trait.
//!
//! Behaviour: loads in a background thread (`warm_up`) with a Loading state while rule-based
//! commands already work; shuts the server down after an idle timeout and reloads on the next
//! request; the child dies with Fathom (Windows job object), even if Fathom is killed.

use crate::openai::{Flavor, OpenAiCompat};
use fathom_core::{Model, ModelError, ModelState, StepReply, StepRequest};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct LocalConfig {
    pub server_exe: PathBuf,
    pub model_path: PathBuf,
    pub ctx: u32,
    pub gpu_layers: u32,
    /// Stop the server after this long without a request.
    pub idle_timeout: Duration,
    /// How long `step` waits for a model that is still loading.
    pub wait_ready: Duration,
    pub log_path: Option<PathBuf>,
    pub label: String,
}

enum State {
    Unloaded,
    Loading,
    Ready {
        port: u16,
        child: Child,
        load_ms: u64,
    },
    Failed(String),
}

struct Inner {
    state: State,
    last_used: Instant,
}

pub struct LocalLlama {
    cfg: LocalConfig,
    inner: Arc<Mutex<Inner>>,
}

/// True when the server has been idle longer than the timeout.
pub fn idle_expired(last_used: Instant, now: Instant, timeout: Duration) -> bool {
    now.saturating_duration_since(last_used) >= timeout
}

#[cfg(windows)]
fn bind_to_our_lifetime(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // SAFETY: plain Win32 calls on handles we own. The job handle is deliberately never
    // closed: when this process exits for any reason Windows closes it, and
    // KILL_ON_JOB_CLOSE then terminates the model server, so no GPU memory is left behind.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
    }
}

#[cfg(not(windows))]
fn bind_to_our_lifetime(_: &Child) {}

fn free_port() -> std::io::Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

fn healthy(port: u16) -> bool {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(800)))
        .build()
        .new_agent()
        .get(format!("http://127.0.0.1:{port}/health"))
        .call()
        .map(|r| r.status().as_u16() == 200)
        .unwrap_or(false)
}

impl LocalLlama {
    pub fn new(cfg: LocalConfig) -> Self {
        let inner = Arc::new(Mutex::new(Inner {
            state: State::Unloaded,
            last_used: Instant::now(),
        }));
        // Idle watcher: unloads the server (frees VRAM) when nobody has asked for a while.
        let weak = Arc::downgrade(&inner);
        let timeout = cfg.idle_timeout;
        std::thread::spawn(move || {
            while let Some(inner) = weak.upgrade() {
                {
                    let mut g = inner.lock().unwrap();
                    if matches!(g.state, State::Ready { .. })
                        && idle_expired(g.last_used, Instant::now(), timeout)
                        && let State::Ready { mut child, .. } =
                            std::mem::replace(&mut g.state, State::Unloaded)
                    {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
                drop(inner);
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        LocalLlama { cfg, inner }
    }

    fn spawn_server(cfg: &LocalConfig) -> Result<(u16, Child, u64), String> {
        if !cfg.server_exe.is_file() {
            return Err(format!(
                "llama-server not found at {}",
                cfg.server_exe.display()
            ));
        }
        if !cfg.model_path.is_file() {
            return Err(format!(
                "model file not found at {}",
                cfg.model_path.display()
            ));
        }
        let port = free_port().map_err(|e| e.to_string())?;
        let started = Instant::now();
        let log = |p: &Option<PathBuf>| -> Stdio {
            p.as_ref()
                .and_then(|p| std::fs::File::create(p).ok())
                .map(Stdio::from)
                .unwrap_or_else(Stdio::null)
        };
        let mut cmd = Command::new(&cfg.server_exe);
        cmd.args(["-m"])
            .arg(&cfg.model_path)
            .args([
                "-ngl",
                &cfg.gpu_layers.to_string(),
                "-fa",
                "on",
                "--port",
                &port.to_string(),
            ])
            .args([
                "--host",
                "127.0.0.1",
                "-c",
                &cfg.ctx.to_string(),
                "--cache-prompt",
                "--jinja",
                "--no-webui",
            ])
            .stdin(Stdio::null())
            .stdout(log(&cfg.log_path))
            .stderr(log(&cfg
                .log_path
                .as_ref()
                .map(|p| p.with_extension("err.log"))));
        // The CUDA/Vulkan DLLs sit next to the exe.
        if let Some(dir) = cfg.server_exe.parent() {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not start llama-server: {e}"))?;
        bind_to_our_lifetime(&child);
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("llama-server exited early ({status}); see its log"));
            }
            if healthy(port) {
                return Ok((port, child, started.elapsed().as_millis() as u64));
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                return Err("llama-server did not become ready in 180 s".into());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    /// Milliseconds the last load took, if the model is loaded.
    pub fn load_ms(&self) -> Option<u64> {
        match &self.inner.lock().unwrap().state {
            State::Ready { load_ms, .. } => Some(*load_ms),
            _ => None,
        }
    }

    fn start_loading(&self) {
        {
            let mut g = self.inner.lock().unwrap();
            if matches!(g.state, State::Loading | State::Ready { .. }) {
                return;
            }
            g.state = State::Loading;
        }
        let inner = Arc::clone(&self.inner);
        let cfg = self.cfg.clone();
        std::thread::spawn(move || {
            let r = LocalLlama::spawn_server(&cfg);
            let mut g = inner.lock().unwrap();
            g.last_used = Instant::now();
            g.state = match r {
                Ok((port, child, load_ms)) => State::Ready {
                    port,
                    child,
                    load_ms,
                },
                Err(e) => State::Failed(e),
            };
        });
    }

    /// Block until loaded (or failed / timed out); returns the port.
    fn ready_port(&self) -> Result<u16, ModelError> {
        self.start_loading();
        let deadline = Instant::now() + self.cfg.wait_ready;
        loop {
            {
                let mut g = self.inner.lock().unwrap();
                match &g.state {
                    State::Ready { port, .. } => {
                        let p = *port;
                        g.last_used = Instant::now();
                        return Ok(p);
                    }
                    State::Failed(e) => return Err(ModelError::NotReady(e.clone())),
                    State::Unloaded => {
                        drop(g);
                        self.start_loading();
                    }
                    State::Loading => {}
                }
            }
            if Instant::now() > deadline {
                return Err(ModelError::NotReady("still getting ready".into()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn client(&self, port: u16) -> OpenAiCompat {
        OpenAiCompat::new(
            &format!("http://127.0.0.1:{port}/v1"),
            "local",
            None,
            Flavor::LlamaServer,
        )
        .with_label(&self.cfg.label)
    }
}

impl Model for LocalLlama {
    fn name(&self) -> String {
        self.cfg.label.clone()
    }

    fn state(&self) -> ModelState {
        match &self.inner.lock().unwrap().state {
            State::Ready { .. } => ModelState::Ready,
            State::Failed(e) => ModelState::Failed(e.clone()),
            State::Loading | State::Unloaded => ModelState::Loading,
        }
    }

    fn warm_up(&self) {
        self.start_loading();
    }

    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError> {
        let port = self.ready_port()?;
        let r = self.client(port).step(req);
        self.inner.lock().unwrap().last_used = Instant::now();
        r
    }

    fn pick_app(&self, query: &str, candidates: &[String]) -> Result<Option<usize>, ModelError> {
        let port = self.ready_port()?;
        self.client(port).pick_app(query, candidates)
    }
}

impl Drop for LocalLlama {
    fn drop(&mut self) {
        if let Ok(mut g) = self.inner.lock()
            && let State::Ready { child, .. } = &mut g.state
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_logic() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(301);
        assert!(idle_expired(t0, later, Duration::from_secs(300)));
        assert!(!idle_expired(
            t0,
            t0 + Duration::from_secs(10),
            Duration::from_secs(300)
        ));
    }

    #[test]
    fn missing_files_report_clearly() {
        let m = LocalLlama::new(LocalConfig {
            server_exe: "C:\\nope\\llama-server.exe".into(),
            model_path: "C:\\nope\\m.gguf".into(),
            ctx: 2048,
            gpu_layers: 0,
            idle_timeout: Duration::from_secs(5),
            wait_ready: Duration::from_secs(5),
            log_path: None,
            label: "x".into(),
        });
        m.warm_up();
        let mut waited = 0;
        while m.state() == ModelState::Loading && waited < 100 {
            std::thread::sleep(Duration::from_millis(20));
            waited += 1;
        }
        match m.state() {
            ModelState::Failed(e) => assert!(e.contains("llama-server not found"), "{e}"),
            s => panic!("{s:?}"),
        }
    }
}
