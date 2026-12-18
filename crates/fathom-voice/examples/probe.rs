//! Microphone probe (no speech model needed).
//!   cargo run -p fathom-voice --features mic --example probe -- devices
//!   cargo run -p fathom-voice --features mic --example probe -- meter [device]
//!   cargo run -p fathom-voice --features mic --example probe -- calibrate [device] [out.json]
use fathom_voice::Input;
use fathom_voice::audio::{FRAME_LEN, Framer, rms, to_db};
use fathom_voice::calibration::Calibrator;
use fathom_voice::capture::{MicCapture, list_input_devices};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn collect(rx: &mpsc::Receiver<Input>, secs: f32, mut f: impl FnMut(&[f32])) {
    let mut framer = Framer::default();
    let end = Instant::now() + Duration::from_secs_f32(secs);
    while Instant::now() < end {
        if let Ok(Input::Audio(a)) = rx.recv_timeout(Duration::from_millis(100)) {
            for fr in framer.push(&a) {
                f(&fr);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("devices");
    if cmd == "devices" {
        for d in list_input_devices().expect("list devices") {
            println!("{d}");
        }
        return;
    }
    let dev = args
        .get(1)
        .filter(|s| !s.ends_with(".json"))
        .map(String::as_str);
    let (tx, rx) = mpsc::channel();
    let mic = MicCapture::start(dev, tx).expect("open microphone");
    println!(
        "mic: {} ({} Hz, {} ch native)",
        mic.device_name, mic.native_rate, mic.native_channels
    );
    match cmd {
        "meter" => collect(&rx, 15.0, |f| {
            let db = to_db(rms(f));
            let bars = ((db + 80.0).max(0.0) / 2.0) as usize;
            println!("{db:6.1} dBFS {}", "#".repeat(bars));
        }),
        "calibrate" => {
            let mut c = Calibrator::new();
            println!("Stay quiet for 2 seconds...");
            collect(&rx, 2.0, |f| c.add_noise_frame(f));
            println!(
                "Now say a sentence at your normal volume, sitting where you normally sit (3 seconds)..."
            );
            collect(&rx, 3.0, |f| {
                debug_assert_eq!(f.len(), FRAME_LEN);
                c.add_speech_frame(f)
            });
            match c.finish() {
                Ok((cal, advice)) => {
                    println!("{}", cal.to_json());
                    for a in advice {
                        println!("ADVICE: {}", a.message());
                    }
                    if let Some(path) = args.iter().find(|s| s.ends_with(".json")) {
                        std::fs::write(path, cal.to_json()).expect("write calibration");
                        println!("saved {path}");
                    }
                }
                Err(a) => println!("ADVICE: {}", a.message()),
            }
        }
        _ => eprintln!("usage: probe devices | meter [device] | calibrate [device] [out.json]"),
    }
}
