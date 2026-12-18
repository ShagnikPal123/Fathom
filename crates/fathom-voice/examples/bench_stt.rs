//! Measure Whisper latency on this machine, with a real clip or silence.
//!   cargo run --release -p fathom-voice --features whisper --example bench_stt -- MODEL.bin [clip.wav] [cpu|gpu]
//! Reports load time, warm-up, and per-length latency + real-time factor. Latency of a
//! command = (time after the last word until the final result), so the 1-3 s rows matter most.
use fathom_voice::audio::SAMPLE_RATE;
use fathom_voice::stt::{Stt, WhisperConfig, WhisperStt};
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let model = a
        .first()
        .expect("usage: bench_stt MODEL.bin [clip.wav] [cpu|gpu]");
    let mut cfg = WhisperConfig::new(model);
    cfg.use_gpu = a.get(2).map(String::as_str) != Some("cpu");
    let t = Instant::now();
    let mut stt = WhisperStt::new(cfg).expect("load model");
    println!("load {:?}", t.elapsed());
    println!("warm-up {:?}", stt.warm_up().unwrap());
    let clip: Vec<f32> = match a.get(1).filter(|p| p.ends_with(".wav")) {
        Some(p) => {
            let r = hound_free::read_wav_16k_mono(p);
            println!("clip {p}: {:.2}s", r.len() as f32 / SAMPLE_RATE as f32);
            r
        }
        None => vec![0.0; SAMPLE_RATE as usize * 10],
    };
    for secs in [1.0f32, 2.0, 3.0, 5.0] {
        let n = ((secs * SAMPLE_RATE as f32) as usize).min(clip.len());
        let mut best = f64::MAX;
        let mut text = String::new();
        for _ in 0..3 {
            let t = Instant::now();
            text = stt.transcribe(&clip[..n]).unwrap().text;
            best = best.min(t.elapsed().as_secs_f64());
        }
        println!(
            "{secs:>4.1}s audio -> {:6.0} ms  (RTF {:.3})  {text:?}",
            best * 1000.0,
            best / secs as f64
        );
    }
}

/// Minimal 16-bit PCM WAV reader so the example needs no extra dependency.
mod hound_free {
    pub fn read_wav_16k_mono(path: &str) -> Vec<f32> {
        let b = std::fs::read(path).expect("read wav");
        assert!(
            &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE",
            "not a WAV file"
        );
        let mut i = 12;
        let (mut ch, mut rate, mut bits) = (1u16, 16000u32, 16u16);
        while i + 8 <= b.len() {
            let id = &b[i..i + 4];
            let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap()) as usize;
            let body = &b[i + 8..(i + 8 + len).min(b.len())];
            if id == b"fmt " {
                ch = u16::from_le_bytes(body[2..4].try_into().unwrap());
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            } else if id == b"data" {
                assert!(
                    bits == 16 && rate == 16_000 && ch == 1,
                    "need 16 kHz mono 16-bit WAV (ffmpeg -i in.wav -ar 16000 -ac 1 out.wav)"
                );
                return body
                    .chunks_exact(2)
                    .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                    .collect();
            }
            i += 8 + len + (len & 1);
        }
        panic!("no data chunk");
    }
}
