//! First-run voice calibration. The setup screen drives it in two passes:
//!
//! 1. "stay quiet" for ~2 s to measure the room.
//! 2. "say a sentence at your normal volume, sitting where you normally sit"
//!    for ~3 s.
//!
//! From the two levels it derives input gain and VAD thresholds, so soft
//! talkers, loud talkers and far-away mics each get a working setup without
//! touching a slider.

use crate::audio::{from_db, peak, rms, to_db};
use crate::vad::VadConfig;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Calibration {
    /// Measured room noise, dBFS (before gain).
    pub noise_db: f32,
    /// Typical speech level, dBFS (before gain).
    pub speech_db: f32,
    /// Linear gain to apply to the mic so speech sits near the target level.
    pub input_gain: f32,
    pub vad: VadConfig,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Advice {
    TooQuiet,
    Clipping,
    NoisyRoom,
    NoSpeechHeard,
    NoNoiseSample,
}

impl Advice {
    pub fn message(&self) -> &'static str {
        match self {
            Advice::TooQuiet => {
                "Your voice is very quiet compared with the room. Move closer to the mic or raise the mic level in Windows sound settings."
            }
            Advice::Clipping => {
                "Your voice is clipping (too loud for the mic). Lower the mic level in Windows sound settings or sit a bit further back."
            }
            Advice::NoisyRoom => {
                "The room is noisy. Fathom will still work, but a headset mic will be more reliable."
            }
            Advice::NoSpeechHeard => {
                "No speech was heard. Check that the right microphone is selected and not muted."
            }
            Advice::NoNoiseSample => "No quiet sample was recorded yet.",
        }
    }
}

/// Target speech level after gain, dBFS RMS. Comfortable for Whisper-style models.
const TARGET_SPEECH_DB: f32 = -22.0;

#[derive(Default)]
pub struct Calibrator {
    noise_frames_db: Vec<f32>,
    speech_frames_db: Vec<f32>,
    peak: f32,
}

impl Calibrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_noise_frame(&mut self, frame: &[f32]) {
        self.noise_frames_db.push(to_db(rms(frame)));
    }

    pub fn add_speech_frame(&mut self, frame: &[f32]) {
        self.speech_frames_db.push(to_db(rms(frame)));
        self.peak = self.peak.max(peak(frame));
    }

    /// Current noise estimate for a live meter in the setup screen.
    pub fn noise_db(&self) -> Option<f32> {
        percentile(&self.noise_frames_db, 0.9)
    }

    pub fn finish(&self) -> Result<(Calibration, Vec<Advice>), Advice> {
        let noise_db = self.noise_db().ok_or(Advice::NoNoiseSample)?;
        // Speech frames = the loud ones; the rest is the pauses between words.
        let loud: Vec<f32> = self
            .speech_frames_db
            .iter()
            .copied()
            .filter(|d| *d > noise_db + 8.0)
            .collect();
        if loud.len() < 10 {
            return Err(Advice::NoSpeechHeard);
        }
        let speech_db = percentile(&loud, 0.5).unwrap_or(noise_db);
        let mut advice = Vec::new();
        let gain = from_db(TARGET_SPEECH_DB - speech_db).clamp(0.5, 12.0);
        if self.peak * gain > 1.0 || self.peak > 0.98 {
            advice.push(Advice::Clipping);
        }
        let headroom = speech_db - noise_db;
        if headroom < 14.0 {
            advice.push(Advice::TooQuiet);
        }
        if noise_db > -40.0 {
            advice.push(Advice::NoisyRoom);
        }
        // Quiet-to-noise margin decides how sensitive the trigger can be.
        let mut vad = VadConfig::default();
        vad.start_db_over_floor = (headroom * 0.4).clamp(6.0, 14.0);
        vad.keep_db_over_floor = (vad.start_db_over_floor * 0.6).max(4.0);
        // The pipeline measures the floor after gain, so express the absolute minimum there too.
        vad.min_trigger_db = (noise_db + to_db(gain) + 8.0).clamp(-55.0, -35.0);
        Ok((
            Calibration {
                noise_db,
                speech_db,
                input_gain: gain,
                vad,
            },
            advice,
        ))
    }
}

fn percentile(v: &[f32], p: f32) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    Some(s[((s.len() - 1) as f32 * p).round() as usize])
}

impl Calibration {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}
