//! Live hands-free test with Whisper. Prints every event with timestamps.
//!   cargo run --release -p fathom-voice --features mic,whisper --example listen -- MODEL.bin [wake|always|ptt] [calibration.json]
//! In ptt mode press Enter to start and Enter again to stop. "stop" and Ctrl+C quit.
use fathom_voice::capture::MicCapture;
use fathom_voice::stt::{WhisperConfig, WhisperStt};
use fathom_voice::{Calibration, Mode, PipelineConfig, SelfSoundGate, VoiceEvent, spawn};
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let model = a
        .first()
        .expect("usage: listen MODEL.bin [wake|always|ptt] [calibration.json]");
    let mode = match a.get(1).map(String::as_str) {
        Some("always") => Mode::AlwaysOn,
        Some("ptt") => Mode::PushToTalk,
        _ => Mode::WakePhrase,
    };
    let mut cfg = PipelineConfig {
        mode,
        ..Default::default()
    };
    if let Some(p) = a.get(2) {
        let cal = Calibration::from_json(&std::fs::read_to_string(p).expect("read calibration"))
            .expect("parse calibration");
        cfg.input_gain = cal.input_gain;
        cfg.vad = cal.vad;
    }
    let t = Instant::now();
    let mut stt = WhisperStt::new(WhisperConfig::new(model)).expect("load model");
    println!(
        "model loaded in {:?}; warm-up {:?}",
        t.elapsed(),
        stt.warm_up().expect("warm up")
    );
    let h = spawn(cfg, stt, SelfSoundGate::new());
    let mic = MicCapture::start(None, h.audio_sender()).expect("open microphone");
    println!(
        "listening on '{}' in {mode:?} mode. Say \"hey fathom, ...\"",
        mic.device_name
    );
    let start = Instant::now();
    if mode == Mode::PushToTalk {
        let ptt = h.audio_sender();
        std::thread::spawn(move || {
            let mut down = false;
            let mut line = String::new();
            while std::io::stdin().read_line(&mut line).is_ok() {
                line.clear();
                down = !down;
                let c = if down {
                    fathom_voice::Ctl::PttDown
                } else {
                    fathom_voice::Ctl::PttUp
                };
                let _ = ptt.send(fathom_voice::Input::Ctl(c));
            }
        });
    }
    while let Ok(e) = h.events.recv() {
        if matches!(e, VoiceEvent::Level { .. }) {
            continue;
        }
        println!("[{:7.2}s] {e:?}", start.elapsed().as_secs_f32());
        if e == VoiceEvent::Stop {
            break;
        }
    }
    let _ = h.shutdown();
}
