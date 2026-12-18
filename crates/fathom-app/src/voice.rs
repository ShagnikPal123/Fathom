//! Voice input for the tray app: hold-to-talk on a hotkey, plus an optional hands-free
//! "Hey Fathom" listener, on the chosen microphone. A recognised command goes to the same
//! entry point as typed text; a spoken "stop" (or speaking over a running task) goes to the
//! kill path.
//!
//! Settings live in `config.json` under `"voice"`: `mic` (device name, absent = Windows
//! default), `wake` (hands-free on/off, default on) and `calibration` (from the setup test).
//!
//! The engine is built only with `--features voice` (needs cmake + LLVM for whisper.cpp).
//! Without it everything here is a safe no-op and push-to-talk shows a short message. The
//! Whisper model (`ggml-*.bin`) is looked up in the Fathom data folder's `models` folder,
//! then `~/fathom-bench/whisper`; `FATHOM_WHISPER_MODEL` overrides.

use crate::status::{self, Phase};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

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

// ------------------------------------------------------------------ settings (config.json)

fn cfg_read() -> Value {
    std::fs::read_to_string(fathom_core::home_dir().join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

fn save_voice(f: impl FnOnce(&mut Value)) {
    let mut cfg = cfg_read();
    if !cfg["voice"].is_object() {
        cfg["voice"] = json!({});
    }
    f(&mut cfg["voice"]);
    let _ = std::fs::create_dir_all(fathom_core::home_dir());
    if let Ok(t) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(fathom_core::home_dir().join("config.json"), t);
    }
}

/// The chosen microphone's name; `None` means the Windows default input device.
pub fn selected_mic() -> Option<String> {
    cfg_read()["voice"]["mic"].as_str().map(str::to_string)
}

pub fn set_mic(name: Option<&str>) {
    save_voice(|v| match name {
        Some(n) => v["mic"] = json!(n),
        None => {
            if let Some(o) = v.as_object_mut() {
                o.remove("mic");
            }
        }
    });
}

/// Hands-free "Hey Fathom" on or off (default on).
pub fn wake_enabled() -> bool {
    cfg_read()["voice"]["wake"].as_bool().unwrap_or(true)
}

pub fn set_wake(on: bool) {
    save_voice(|v| v["wake"] = json!(on));
}

// ------------------------------------------------------------------ push-to-talk key

static PTT_KEY: Mutex<(u32, String)> = Mutex::new((0, String::new()));

/// The registered push-to-talk key: virtual-key code (of the non-modifier key) and its text.
pub fn set_ptt_key(vk: u32, text: &str) {
    *PTT_KEY.lock().unwrap() = (vk, text.to_string());
}

pub fn ptt_text() -> String {
    PTT_KEY.lock().unwrap().1.clone()
}

fn pretty(k: &str) -> String {
    k.split('+')
        .map(|p| {
            let mut c = p.trim().chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// The push-to-talk chord was pressed: listen while the key stays down, send on release.
pub fn ptt_pressed() {
    let (vk, text) = PTT_KEY.lock().unwrap().clone();
    imp::ptt(vk, &pretty(&text));
}

pub fn start(h: Hooks) {
    imp::start(h);
}

/// Restart the engine after a settings change (mic, wake, calibration).
pub fn reload() {
    imp::reload();
}

pub fn devices() -> Vec<String> {
    imp::devices()
}

/// Start/stop the live level meter on the selected microphone (setup screen).
pub fn meter_start() {
    imp::meter_start();
}

pub fn meter_stop() {
    imp::meter_stop();
}

/// Current input level in dBFS (about -90 when silent).
pub fn level_db() -> f32 {
    LEVEL.load(Ordering::Relaxed) as f32 / 10.0
}

/// Run the two-step "stay quiet, then say a sentence" calibration; save the result.
pub fn test_start() {
    imp::test_start();
}

pub fn test_message() -> String {
    TEST_MSG.lock().unwrap().clone()
}

pub fn test_running() -> bool {
    TEST_ON.load(Ordering::Relaxed)
}

/// True when this build can listen at all.
pub fn available() -> bool {
    cfg!(feature = "voice")
}

static LEVEL: AtomicI32 = AtomicI32::new(-900);
static TEST_ON: AtomicBool = AtomicBool::new(false);
static TEST_MSG: Mutex<String> = Mutex::new(String::new());

// ------------------------------------------------------------------ engine

#[cfg(feature = "voice")]
mod imp {
    use super::*;
    use fathom_voice::{
        AgentState, Calibration, Calibrator, Ctl, Input, Mode, PipelineConfig, SelfSoundGate,
        VoiceEvent,
        audio::{Framer, rms, to_db},
        capture::{MicCapture, list_input_devices},
        spawn,
        stt::{WhisperConfig, WhisperStt},
    };
    use std::path::PathBuf;
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    static RELOAD: AtomicBool = AtomicBool::new(false);
    static PTT_DOWN: AtomicBool = AtomicBool::new(false);
    static METER_ON: AtomicBool = AtomicBool::new(false);
    static TEST_REQ: AtomicBool = AtomicBool::new(false);
    static PTT_TX: Mutex<Option<Sender<Input>>> = Mutex::new(None);

    fn log(v: Value) {
        fathom_core::action_log("voice", v);
    }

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

    pub fn devices() -> Vec<String> {
        list_input_devices().unwrap_or_default()
    }

    pub fn reload() {
        RELOAD.store(true, Ordering::SeqCst);
    }

    /// Open the chosen mic, falling back to the Windows default if it is gone.
    fn open_mic(tx: Sender<Input>) -> Result<MicCapture, String> {
        if let Some(name) = selected_mic() {
            match MicCapture::start(Some(&name), tx.clone()) {
                Ok(m) => return Ok(m),
                Err(e) => log(json!({"mic_fallback": name, "why": e.to_string()})),
            }
        }
        MicCapture::start(None, tx).map_err(|e| e.to_string())
    }

    pub fn start(h: Hooks) {
        std::thread::Builder::new()
            .name("fathom-voice".into())
            .spawn(move || {
                loop {
                    run(&h);
                    // Parked until settings change (or never, if everything worked and ended).
                    while !RELOAD.swap(false, Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            })
            .ok();
    }

    fn run(h: &Hooks) {
        RELOAD.store(false, Ordering::SeqCst);
        let Some(model) = find_model() else {
            log(json!({"disabled": "no ggml-*.bin Whisper model found"}));
            return;
        };
        let mut stt = match WhisperStt::new(WhisperConfig::new(model.to_string_lossy())) {
            Ok(s) => s,
            Err(e) => {
                log(json!({"disabled": format!("whisper: {e}")}));
                return;
            }
        };
        let _ = stt.warm_up();
        let wake = wake_enabled();
        let mut cfg = PipelineConfig {
            mode: if wake {
                Mode::WakePhrase
            } else {
                Mode::PushToTalk
            },
            ..Default::default()
        };
        if let Ok(cal) =
            serde_json::from_value::<Calibration>(cfg_read()["voice"]["calibration"].clone())
        {
            cfg.input_gain = cal.input_gain;
            cfg.vad = cal.vad;
        }
        let voice = spawn(cfg, stt, SelfSoundGate::new());
        let mic = match open_mic(voice.audio_sender()) {
            Ok(m) => m,
            Err(e) => {
                log(json!({"disabled": format!("microphone: {e}")}));
                return;
            }
        };
        *PTT_TX.lock().unwrap() = Some(voice.audio_sender());
        log(json!({"listening": mic.device_name, "hands_free": wake}));
        let mut was_running = false;
        // Act while speaking: a rule that matches the stable part of the transcript on two
        // partials in a row starts right away; the finished command then must not repeat it.
        let mut cand: Option<(String, u8)> = None;
        let mut fired: Option<(String, &str)> = None;
        let mut dict = crate::dictate::Dictation::new();
        let t0 = Instant::now();
        let t_ms = |t: &Instant| (t.elapsed().as_secs_f64() * 1000.0) as u64;
        if let Some(p) = std::env::var_os("FATHOM_VOICE_TEST_WAV") {
            feed_wav(p.into(), voice.audio_sender());
        }
        loop {
            if RELOAD.load(Ordering::SeqCst) {
                break;
            }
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
                Ok(VoiceEvent::Command { text }) if dict.is_dictating() => {
                    // Dictation: make the field match the final transcript, then stop.
                    let e = dict.finish(text.trim());
                    let ok = crate::dictate::inject(&e);
                    log(
                        json!({"dictate_final": text.trim(), "edit_chars": e.text.chars().count(),
                        "backspaces": e.backspaces, "typed": ok, "t_ms": t_ms(&t0)}),
                    );
                    dict.reset();
                    cand = None;
                }
                Ok(VoiceEvent::Command { text }) => {
                    dict.reset();
                    let text = text.trim().to_string();
                    let already = fired.take().is_some_and(|(early, rule)| {
                        fathom_core::norm(&text).starts_with(&fathom_core::norm(&early))
                            && fathom_core::parse_phrase(&text).is_some_and(|p| p.rule == rule)
                    });
                    cand = None;
                    if !text.is_empty() && !already {
                        log(json!({"command_chars": text.chars().count()}));
                        (h.submit)(text);
                    }
                }
                // Show the listening state on the pill while idle, then clear it.
                Ok(VoiceEvent::WakeHeard | VoiceEvent::Listening(true)) if !running => {
                    status::set(Phase::Listening, "Listening...");
                }
                Ok(VoiceEvent::Partial { text, stable }) if !running => {
                    let s = stable.trim().to_string();
                    // Live dictation: type the stable words now, unless this is a command.
                    let is_cmd = fathom_core::parse_phrase(&s).is_some_and(|p| p.rule != "type");
                    let e = dict.update(&s, is_cmd);
                    if !e.is_empty() {
                        let ok = crate::dictate::inject(&e);
                        log(json!({"dictate": e.text, "backspaces": e.backspaces,
                            "typed": ok, "t_ms": t_ms(&t0)}));
                    }
                    if dict.is_dictating() {
                        let t = text.trim();
                        status::set(
                            Phase::Listening,
                            if t.is_empty() { "Listening..." } else { t },
                        );
                        continue;
                    }
                    if fired.is_none()
                        && let Some(p) = fathom_core::parse_phrase(&s)
                        && p.rule != "type"
                    {
                        let n = match &cand {
                            Some((c, n)) if *c == s => n + 1,
                            _ => 1,
                        };
                        cand = Some((s.clone(), n));
                        if n >= 2 {
                            log(json!({"early_rule": p.rule}));
                            fired = Some((s.clone(), p.rule));
                            (h.submit)(s);
                        }
                    } else if fired.is_none() {
                        cand = None;
                    }
                    let t = text.trim();
                    status::set(
                        Phase::Listening,
                        if t.is_empty() { "Listening..." } else { t },
                    );
                }
                Ok(VoiceEvent::Listening(false) | VoiceEvent::Discarded)
                | Ok(VoiceEvent::Ignored { .. }) => {
                    cand = None;
                    fired = None;
                    dict.reset();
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
        *PTT_TX.lock().unwrap() = None;
        drop(mic);
        let _ = voice.shutdown();
    }

    /// Test aid (env `FATHOM_VOICE_TEST_WAV`): after 6 s, "hold" push-to-talk and stream a
    /// 16 kHz mono 16-bit WAV into the engine at real-time speed, then release. Exercises the
    /// whole path from audio to typed text without a microphone.
    fn feed_wav(path: PathBuf, tx: Sender<Input>) {
        std::thread::spawn(move || {
            let Ok(b) = std::fs::read(&path) else {
                log(json!({"test_wav": "unreadable"}));
                return;
            };
            let data = b
                .windows(4)
                .position(|w| w == b"data")
                .map(|i| &b[i + 8..])
                .unwrap_or(&[]);
            let pcm: Vec<f32> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
                .collect();
            std::thread::sleep(Duration::from_secs(6));
            log(json!({"test_wav": "start", "secs": pcm.len() as f32 / 16000.0}));
            let _ = tx.send(Input::Ctl(Ctl::PttDown));
            let t0 = Instant::now();
            for (i, ch) in pcm.chunks(1600).enumerate() {
                let _ = tx.send(Input::Audio(ch.to_vec()));
                let due = Duration::from_millis(100 * (i as u64 + 1));
                if let Some(w) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(w);
                }
            }
            for _ in 0..10 {
                let _ = tx.send(Input::Audio(vec![0.0; 1600]));
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = tx.send(Input::Ctl(Ctl::PttUp));
            log(json!({"test_wav": "released", "ms": t0.elapsed().as_millis() as u64}));
        });
    }

    /// Hold-to-talk: audio goes in while the key is down; releasing it finishes the command.
    pub fn ptt(vk: u32, text: &str) {
        if PTT_DOWN.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(tx) = PTT_TX.lock().unwrap().clone() else {
            PTT_DOWN.store(false, Ordering::SeqCst);
            status::set(
                Phase::Error,
                "Voice isn't ready (no microphone or speech model)",
            );
            return;
        };
        let _ = tx.send(Input::Ctl(Ctl::PttDown));
        status::set(
            Phase::Listening,
            format!("Listening... release {text} to send"),
        );
        std::thread::spawn(move || {
            let t0 = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(20));
                // SAFETY: GetAsyncKeyState only reads the key state for a virtual-key code.
                let down = unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
                if !down || t0.elapsed() > Duration::from_secs(60) {
                    break;
                }
            }
            let _ = tx.send(Input::Ctl(Ctl::PttUp));
            PTT_DOWN.store(false, Ordering::SeqCst);
        });
    }

    // ---------------------------------------------------------- meter and mic test

    fn set_msg(m: &str) {
        *TEST_MSG.lock().unwrap() = m.to_string();
    }

    pub fn meter_stop() {
        METER_ON.store(false, Ordering::SeqCst);
    }

    pub fn meter_start() {
        // A previous meter thread may still be closing; give it a moment, then start fresh.
        METER_ON.store(false, Ordering::SeqCst);
        std::thread::Builder::new()
            .name("fathom-meter".into())
            .spawn(|| {
                std::thread::sleep(Duration::from_millis(250));
                METER_ON.store(true, Ordering::SeqCst);
                let (tx, rx) = channel::<Input>();
                let mic = match open_mic(tx) {
                    Ok(m) => m,
                    Err(e) => {
                        set_msg(&format!("Can't open the microphone: {e}"));
                        METER_ON.store(false, Ordering::SeqCst);
                        return;
                    }
                };
                let mut framer = Framer::default();
                let mut cal: Option<(Calibrator, Instant)> = None;
                while METER_ON.load(Ordering::SeqCst) {
                    if TEST_REQ.swap(false, Ordering::SeqCst) {
                        cal = Some((Calibrator::new(), Instant::now()));
                        TEST_ON.store(true, Ordering::SeqCst);
                        set_msg("Stay quiet for 2 seconds...");
                    }
                    let Ok(Input::Audio(a)) = rx.recv_timeout(Duration::from_millis(100)) else {
                        continue;
                    };
                    let db = to_db(rms(&a));
                    let old = LEVEL.load(Ordering::Relaxed) as f32 / 10.0;
                    let new = if db > old { db } else { old * 0.8 + db * 0.2 };
                    LEVEL.store((new * 10.0) as i32, Ordering::Relaxed);
                    if let Some((c, t0)) = cal.as_mut() {
                        let el = t0.elapsed().as_secs_f32();
                        for f in framer.push(&a) {
                            if el < 2.0 {
                                c.add_noise_frame(&f);
                            } else if el < 5.0 {
                                c.add_speech_frame(&f);
                            }
                        }
                        if (2.0..2.2).contains(&el) {
                            set_msg("Now say a sentence at your normal volume...");
                        }
                        if el >= 5.0 {
                            match c.finish() {
                                Ok((calib, advice)) => {
                                    save_voice(|v| {
                                        v["calibration"] =
                                            serde_json::to_value(&calib).unwrap_or(Value::Null)
                                    });
                                    set_msg(
                                        advice.first().map(|a| a.message()).unwrap_or(
                                            "Sounds good. Saved for your voice and room.",
                                        ),
                                    );
                                    reload();
                                }
                                Err(a) => set_msg(a.message()),
                            }
                            cal = None;
                            TEST_ON.store(false, Ordering::SeqCst);
                        }
                    }
                }
                drop(mic);
                TEST_ON.store(false, Ordering::SeqCst);
                LEVEL.store(-900, Ordering::Relaxed);
            })
            .ok();
    }

    pub fn test_start() {
        if !METER_ON.load(Ordering::SeqCst) {
            meter_start();
            std::thread::sleep(Duration::from_millis(500));
        }
        TEST_REQ.store(true, Ordering::SeqCst);
    }
}

#[cfg(not(feature = "voice"))]
mod imp {
    use super::*;

    pub fn start(_h: Hooks) {
        fathom_core::action_log(
            "voice",
            json!({"disabled": "built without the `voice` feature"}),
        );
    }
    pub fn reload() {}
    pub fn devices() -> Vec<String> {
        Vec::new()
    }
    pub fn meter_start() {}
    pub fn meter_stop() {}
    pub fn test_start() {
        *TEST_MSG.lock().unwrap() = "Voice isn't included in this build.".into();
    }
    pub fn ptt(_vk: u32, _text: &str) {
        status::set(Phase::Error, "Voice isn't included in this build");
    }
}
