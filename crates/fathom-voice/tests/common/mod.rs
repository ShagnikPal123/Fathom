//! Synthetic audio fixtures. They are not recordings of a person: they are speech-like
//! signals (voiced harmonics with a 4 Hz syllable envelope over noise) that the
//! energy VAD and the pipeline treat the way they treat speech. Real-mic testing is
//! done with `examples/probe.rs` on Windows.
#![allow(dead_code)]

use fathom_voice::audio::{FRAME_LEN, SAMPLE_RATE, from_db};
use fathom_voice::{FrameCtx, Pipeline, Stt, VoiceEvent};

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    }
}

pub fn n(secs: f32) -> usize {
    (secs * SAMPLE_RATE as f32) as usize
}

pub fn noise(secs: f32, db: f32, seed: u64) -> Vec<f32> {
    let mut r = Rng::new(seed);
    let a = from_db(db) * 1.7320508; // uniform noise rms = peak/sqrt(3)
    (0..n(secs)).map(|_| r.next_f32() * a).collect()
}

/// Speech-like burst with the given RMS level (dBFS) on top of room noise at `noise_db`.
pub fn speech(secs: f32, db: f32, noise_db: f32, seed: u64) -> Vec<f32> {
    let mut r = Rng::new(seed);
    let na = from_db(noise_db) * 1.7320508;
    let f0 = 120.0 + (seed % 60) as f32;
    let len = n(secs);
    let mut v: Vec<f32> = (0..len)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let env = 0.55 + 0.45 * (2.0 * std::f32::consts::PI * 4.0 * t).sin().abs();
            let mut s = 0.0;
            for h in 1..=8 {
                s += (2.0 * std::f32::consts::PI * f0 * h as f32 * t).sin() / h as f32;
            }
            s * env
        })
        .collect();
    let cur = (v.iter().map(|x| x * x).sum::<f32>() / len as f32).sqrt();
    let g = from_db(db) / cur;
    for x in &mut v {
        *x = *x * g + r.next_f32() * na;
    }
    v
}

pub fn concat(parts: &[Vec<f32>]) -> Vec<f32> {
    parts.iter().flatten().copied().collect()
}

/// Push audio through the pipeline in 20 ms frames; returns (frame index, event).
pub fn run<S: Stt>(p: &mut Pipeline<S>, audio: &[f32], ctx: FrameCtx) -> Vec<(usize, VoiceEvent)> {
    let mut out = Vec::new();
    for (i, f) in audio.as_chunks::<FRAME_LEN>().0.iter().enumerate() {
        for e in p.feed(f, ctx) {
            out.push((i, e));
        }
    }
    out
}

pub fn without_levels(ev: Vec<(usize, VoiceEvent)>) -> Vec<(usize, VoiceEvent)> {
    ev.into_iter()
        .filter(|(_, e)| !matches!(e, VoiceEvent::Level { .. }))
        .collect()
}

pub fn kinds(ev: &[(usize, VoiceEvent)]) -> Vec<&'static str> {
    ev.iter()
        .map(|(_, e)| match e {
            VoiceEvent::Level { .. } => "level",
            VoiceEvent::SpeechStart => "start",
            VoiceEvent::Listening(true) => "listen",
            VoiceEvent::Listening(false) => "unlisten",
            VoiceEvent::WakeHeard => "wake",
            VoiceEvent::Partial { .. } => "partial",
            VoiceEvent::Command { .. } => "command",
            VoiceEvent::Interrupt => "interrupt",
            VoiceEvent::Stop => "stop",
            VoiceEvent::Ignored { .. } => "ignored",
            VoiceEvent::Discarded => "discarded",
            VoiceEvent::Error(_) => "error",
        })
        .collect()
}

pub fn commands(ev: &[(usize, VoiceEvent)]) -> Vec<String> {
    ev.iter()
        .filter_map(|(_, e)| {
            if let VoiceEvent::Command { text } = e {
                Some(text.clone())
            } else {
                None
            }
        })
        .collect()
}
