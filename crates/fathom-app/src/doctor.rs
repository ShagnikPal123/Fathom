//! `fathom doctor`: quick checks of this PC and the setup, with what to do about each.

use anyhow::Result;
use fathom_core::{Platform, home_dir};

enum Level {
    Ok,
    Warn,
    Fail,
}

fn line(l: Level, name: &str, detail: &str) {
    let tag = match l {
        Level::Ok => "ok  ",
        Level::Warn => "warn",
        Level::Fail => "FAIL",
    };
    println!("[{tag}] {name:<22} {detail}");
}

#[cfg(windows)]
fn ram_gb() -> Option<f64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: dwLength set as the API requires; out-pointer to a live local.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then(|| m.ullTotalPhys as f64 / 1e9)
    }
}
#[cfg(not(windows))]
fn ram_gb() -> Option<f64> {
    None
}

fn gpu() -> Option<String> {
    let o = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=name,memory.total", "--format=csv,noheader"])
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn run(p: &impl Platform) -> Result<i32> {
    let mut bad = 0;
    let home = home_dir();
    match std::fs::create_dir_all(&home).and_then(|_| std::fs::write(home.join(".doctor"), b"x")) {
        Ok(_) => {
            let _ = std::fs::remove_file(home.join(".doctor"));
            line(Level::Ok, "data folder", &home.display().to_string());
        }
        Err(e) => {
            bad += 1;
            line(
                Level::Fail,
                "data folder",
                &format!("{} not writable: {e}", home.display()),
            );
        }
    }
    match p.observe(&fathom_core::ObserveRequest {
        include_tree: false,
        ..Default::default()
    }) {
        Ok(o) => {
            line(
                Level::Ok,
                "screen + windows",
                &format!(
                    "{} monitor(s), {} window(s)",
                    o.monitors.len(),
                    o.windows.len()
                ),
            );
            let names: Vec<String> = o
                .monitors
                .iter()
                .map(|m| format!("{} {}x{}", m.id, m.bounds.width, m.bounds.height))
                .collect();
            line(Level::Ok, "monitors", &names.join(", "));
        }
        Err(e) => {
            bad += 1;
            line(Level::Fail, "screen + windows", &e.to_string());
        }
    }
    match p.app_index(false) {
        Ok(a) => line(Level::Ok, "app index", &format!("{} apps", a.len())),
        Err(e) => line(Level::Warn, "app index", &e.to_string()),
    }
    match ram_gb() {
        Some(g) if g >= 12.0 => line(Level::Ok, "memory", &format!("{g:.0} GB")),
        Some(g) => line(
            Level::Warn,
            "memory",
            &format!("{g:.0} GB: use a small model (2B)"),
        ),
        None => line(Level::Warn, "memory", "unknown"),
    }
    match gpu() {
        Some(g) => line(Level::Ok, "GPU", &g),
        None => line(
            Level::Warn,
            "GPU",
            "no NVIDIA GPU found: local models will run on the CPU",
        ),
    }
    let cfg: serde_json::Value = std::fs::read_to_string(home.join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let pick = |env: &str, key: &str| -> Option<std::path::PathBuf> {
        std::env::var(env).ok().map(Into::into).or_else(|| {
            cfg.get("local")?
                .get(key)?
                .as_str()
                .map(std::path::PathBuf::from)
        })
    };
    let server = pick("FATHOM_LLAMA_SERVER", "server");
    let model = pick("FATHOM_MODEL_PATH", "model");
    match (server, model) {
        (Some(s), Some(m)) if s.exists() && m.exists() => line(
            Level::Ok,
            "local brain",
            &format!("{} + {}", s.display(), m.display()),
        ),
        _ => line(
            Level::Warn,
            "local brain",
            "llama-server or model file not set (FATHOM_LLAMA_SERVER / FATHOM_MODEL_PATH or config.json)",
        ),
    }
    line(
        if std::env::var("ANTHROPIC_API_KEY").is_ok() {
            Level::Ok
        } else {
            Level::Warn
        },
        "Claude key",
        if std::env::var("ANTHROPIC_API_KEY").is_ok() {
            "set in the environment (optional)"
        } else {
            "not set (optional; local brain works without it)"
        },
    );
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::waveOutGetNumDevs;
        // SAFETY: argument-free query.
        let n = unsafe { waveOutGetNumDevs() };
        line(
            if n > 0 { Level::Ok } else { Level::Warn },
            "audio output",
            &format!("{n} device(s)"),
        );
        let running = crate::tray::running();
        line(
            if running { Level::Ok } else { Level::Warn },
            "tray app",
            if running {
                "running"
            } else {
                "not running: start it with `fathom tray` (hotkeys, Stop button and approval prompts need it)"
            },
        );
    }
    line(
        Level::Ok,
        "action log",
        &fathom_core::log_dir().display().to_string(),
    );
    println!(
        "{}",
        if bad == 0 {
            "doctor: nothing blocking"
        } else {
            "doctor: fix the FAIL lines first"
        }
    );
    Ok(if bad == 0 { 0 } else { 1 })
}
