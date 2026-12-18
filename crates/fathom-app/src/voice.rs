//! Voice input for the tray app: a hands-free "Hey Fathom" listener on the default
//! microphone. A recognised command goes to the same entry point as typed text; a spoken
//! "stop" (or speaking over a running task) goes to the kill path.
//!
//! Built only with `--features voice` (needs cmake + LLVM for whisper.cpp). Without it
//! `start` is a no-op that says so. The Whisper model (`ggml-*.bin`) is looked up in the
//! Fathom data folder's `models` folder, then `~/fathom-bench/whisper`; `FATHOM_WHISPER_MODEL`
//! overrides.

/// What the tray gives the listener.
#[cfg_attr(not(feature = "voice"), allow(dead_code))]
pub struct Hooks {
    /// Run a typed-style request.
    pub submit: Box<dyn Fn(String) + Send>,
    /// Stop everything now (the same path as the kill hotkey).
    pub kill: Box<dyn Fn(&str) + Send>,
    /// True while a task is running.
    pub running: Box<dyn Fn() -> bool + Send>,
}

#[cfg(feature = "voice")]
pub fn start(h: Hooks) {
    use crate::status::{self, Phase};
    use fathom_voice::{
        AgentState, Mode, PipelineConfig, SelfSoundGate, VoiceEvent,
        capture::MicCapture,
        spawn,
        stt::{WhisperConfig, WhisperStt},
    };
    use std::path::PathBuf;
    use std::time::Duration;

    fn find_model() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("FATHOM_WHISPER_MODEL") {
            return Some(p.into());
        }
        let mut roots = vec![fathom_core::home_dir().join("models")];
        if let Some(u) = std::env::var_os("USERPROFILE") {
            roots.push(PathBuf::from(u).join("fathom-bench").join("whisper"));
        }
        for r in roots {
            let mut found: Vec<PathBuf> = std::fs::read_dir(&r)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("ggml-") && n.ends_with(".bin"))
                })
                .collect();
            found.sort();
            if let Some(p) = found.into_iter().next() {
                return Some(p);
            }
        }
        None
    }

    std::thread::Builder::new()
        .name("fathom-voice".into())
        .spawn(move || {
            let log = |v: serde_json::Value| fathom_core::action_log("voice", v);
            let Some(model) = find_model() else {
                log(serde_json::json!({"disabled": "no ggml-*.bin Whisper model found"}));
                return;
            };
            let mut stt = match WhisperStt::new(WhisperConfig::new(model.to_string_lossy())) {
                Ok(s) => s,
                Err(e) => {
                    log(serde_json::json!({"disabled": format!("whisper: {e}")}));
                    return;
                }
            };
            let _ = stt.warm_up();
            let cfg = PipelineConfig {
                mode: Mode::WakePhrase,
                ..Default::default()
            };
            let voice = spawn(cfg, stt, SelfSoundGate::new());
            let mic = match MicCapture::start(None, voice.audio_sender()) {
                Ok(m) => m,
                Err(e) => {
                    log(serde_json::json!({"disabled": format!("microphone: {e}")}));
                    return;
                }
            };
            log(serde_json::json!({"listening": mic.device_name, "mode": "wake phrase"}));
            let mut was_running = false;
            loop {
                let running = (h.running)();
                if running != was_running {
                    voice.set_agent_state(if running {
                        AgentState::Working
                    } else {
                        AgentState::Idle
                    });
                    was_running = running;
                }
                match voice.events.recv_timeout(Duration::from_millis(200)) {
                    Ok(VoiceEvent::Command { text }) => {
                        let text = text.trim().to_string();
                        if !text.is_empty() {
                            log(serde_json::json!({"command_chars": text.chars().count()}));
                            (h.submit)(text);
                        }
                    }
                    // Show the listening state on the pill while idle, then clear it.
                    Ok(VoiceEvent::WakeHeard | VoiceEvent::Listening(true)) if !running => {
                        status::set(Phase::Listening, "Listening…");
                    }
                    Ok(VoiceEvent::Partial { text, .. }) if !running => {
                        let t = text.trim();
                        status::set(
                            Phase::Listening,
                            if t.is_empty() { "Listening…" } else { t },
                        );
                    }
                    Ok(VoiceEvent::Listening(false) | VoiceEvent::Discarded)
                    | Ok(VoiceEvent::Ignored { .. }) => {
                        if status::get().0 == Phase::Listening {
                            status::set(Phase::Idle, "");
                        }
                    }
                    Ok(VoiceEvent::Stop) => (h.kill)("voice stop"),
                    Ok(VoiceEvent::Interrupt) => (h.kill)("voice interrupt"),
                    Ok(_) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
            }
        })
        .ok();
}

#[cfg(not(feature = "voice"))]
pub fn start(_h: Hooks) {
    fathom_core::action_log(
        "voice",
        serde_json::json!({"disabled": "built without the `voice` feature"}),
    );
}
