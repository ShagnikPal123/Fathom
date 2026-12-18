//! Sample-format helpers: everything downstream works on 16 kHz mono f32 in 20 ms frames.

use std::collections::VecDeque;

/// Sample rate every other module expects (what Whisper and most VADs want).
pub const SAMPLE_RATE: u32 = 16_000;
/// 20 ms at 16 kHz.
pub const FRAME_LEN: usize = 320;
pub const FRAME_MS: u32 = 20;

/// Root-mean-square level of a block, linear 0..1.
pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

/// Linear level to dBFS, floored at -100 so silence stays finite.
pub fn to_db(level: f32) -> f32 {
    (20.0 * level.max(1e-5).log10()).max(-100.0)
}

pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Average interleaved channels down to mono.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|c| c.iter().sum::<f32>() / channels as f32)
        .collect()
}

pub fn i16_to_f32(x: i16) -> f32 {
    x as f32 / 32768.0
}

/// Streaming mono resampler to 16 kHz: causal moving-average low-pass (when
/// downsampling) followed by linear interpolation. Not studio quality, but the
/// error is far below what speech recognition notices, and it never allocates
/// per sample.
pub struct Resampler {
    step: f64,      // input samples per output sample
    pos: f64,       // read position into `buf`
    buf: Vec<f32>,  // filtered input not yet consumed
    avg_len: usize, // moving-average window
    window: VecDeque<f32>,
    sum: f32,
}

impl Resampler {
    pub fn new(in_rate: u32) -> Self {
        let step = in_rate as f64 / SAMPLE_RATE as f64;
        let avg_len = if step > 1.5 { step.round() as usize } else { 1 };
        Self {
            step,
            pos: 0.0,
            buf: Vec::new(),
            avg_len,
            window: VecDeque::new(),
            sum: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.avg_len == 1 && (self.step - 1.0).abs() < 1e-9 {
            return input.to_vec();
        }
        for &s in input {
            self.window.push_back(s);
            self.sum += s;
            if self.window.len() > self.avg_len {
                self.sum -= self.window.pop_front().unwrap_or(0.0);
            }
            self.buf.push(self.sum / self.window.len() as f32);
        }
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 2);
        while self.pos + 1.0 < self.buf.len() as f64 {
            let i = self.pos as usize;
            let frac = (self.pos - i as f64) as f32;
            out.push(self.buf[i] * (1.0 - frac) + self.buf[i + 1] * frac);
            self.pos += self.step;
        }
        let drop = (self.pos as usize).min(self.buf.len());
        self.buf.drain(..drop);
        self.pos -= drop as f64;
        out
    }
}

/// Re-chunks an arbitrary sample stream into exact [`FRAME_LEN`] frames.
#[derive(Default)]
pub struct Framer {
    pending: Vec<f32>,
}

impl Framer {
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let n = self.pending.len() / FRAME_LEN;
        let frames = self.pending[..n * FRAME_LEN]
            .chunks(FRAME_LEN)
            .map(<[f32]>::to_vec)
            .collect();
        self.pending.drain(..n * FRAME_LEN);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    #[test]
    fn resample_48k_keeps_length_and_level() {
        let mut r = Resampler::new(48_000);
        let out = r.process(&sine(440.0, 48_000, 1.0));
        assert!((out.len() as i32 - 16_000).abs() < 8, "len {}", out.len());
        let level = rms(&out[1000..]);
        assert!((level - 0.3535).abs() < 0.03, "rms {level}");
    }

    #[test]
    fn resample_streaming_equals_one_shot_length() {
        let x = sine(300.0, 44_100, 1.0);
        let mut r = Resampler::new(44_100);
        let n: usize = x.chunks(441).map(|c| r.process(c).len()).sum();
        assert!((n as i32 - 16_000).abs() < 8, "len {n}");
    }

    #[test]
    fn framer_chunks_exactly() {
        let mut f = Framer::default();
        assert!(f.push(&[0.0; 100]).is_empty());
        let frames = f.push(&[0.0; 600]);
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|x| x.len() == FRAME_LEN));
    }

    #[test]
    fn downmix_stereo() {
        assert_eq!(downmix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }
}
