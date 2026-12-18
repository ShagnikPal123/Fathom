//! Energy voice-activity detector with an adaptive noise floor and hysteresis.
//!
//! Deliberately simple: it only has to find utterance boundaries for the
//! speech-to-text step, so cost is one RMS per 20 ms frame. Speech-vs-noise
//! discrimination beyond loudness is left to the recogniser and to the wake
//! phrase check.

use crate::audio::{FRAME_MS, rms, to_db};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VadConfig {
    /// A frame starts speech when it is this many dB above the noise floor.
    pub start_db_over_floor: f32,
    /// Once speaking, a frame still counts as speech above this many dB over the floor.
    pub keep_db_over_floor: f32,
    /// Never trigger below this absolute level (dBFS), whatever the floor says.
    pub min_trigger_db: f32,
    /// Consecutive loud frames needed to start (debounce clicks).
    pub start_frames: u32,
    /// Silence needed to end an utterance. Shorter = snappier, but splits slow talkers.
    pub hangover_ms: u32,
    /// Utterances with less voiced audio than this are discarded as noise.
    pub min_speech_ms: u32,
    /// Hard cap so a stuck-open mic cannot grow without bound.
    pub max_utterance_ms: u32,
    /// Audio kept from before the trigger so the first syllable is not clipped.
    pub preroll_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            start_db_over_floor: 10.0,
            keep_db_over_floor: 6.0,
            min_trigger_db: -50.0,
            start_frames: 3,
            hangover_ms: 450,
            min_speech_ms: 160,
            max_utterance_ms: 20_000,
            preroll_ms: 300,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VadEvent {
    None,
    Start,
    /// Utterance ended normally.
    End,
    /// Ended because the cap was hit.
    EndCapped,
    /// Too short or too quiet to be speech; drop the buffered audio.
    Discard,
}

pub struct Vad {
    cfg: VadConfig,
    floor_db: f32,
    speaking: bool,
    loud_run: u32,
    quiet_run: u32,
    voiced_frames: u32,
    total_frames: u32,
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            floor_db: -60.0,
            speaking: false,
            loud_run: 0,
            quiet_run: 0,
            voiced_frames: 0,
            total_frames: 0,
        }
    }

    pub fn config(&self) -> &VadConfig {
        &self.cfg
    }
    pub fn floor_db(&self) -> f32 {
        self.floor_db
    }
    /// Voiced audio in the current utterance so far (excludes trailing silence).
    pub fn voiced_ms(&self) -> u32 {
        self.voiced_frames * FRAME_MS
    }
    pub fn is_speaking(&self) -> bool {
        self.speaking
    }
    pub fn set_floor_db(&mut self, db: f32) {
        self.floor_db = db;
    }

    /// Feed one frame. `block_start` stops a new utterance from beginning
    /// (self-sound gate, or the agent is talking and `extra_db` raises the bar).
    pub fn process(&mut self, frame: &[f32], block_start: bool, extra_db: f32) -> VadEvent {
        let db = to_db(rms(frame));
        let start_thr =
            (self.floor_db + self.cfg.start_db_over_floor + extra_db).max(self.cfg.min_trigger_db);
        let keep_thr =
            (self.floor_db + self.cfg.keep_db_over_floor).max(self.cfg.min_trigger_db - 4.0);

        if !self.speaking {
            // Learn the floor only from quiet frames: fall fast, rise slowly.
            if !block_start && db < start_thr {
                let rate = if db < self.floor_db { 0.25 } else { 0.02 };
                self.floor_db += (db - self.floor_db) * rate;
            }
            if !block_start && db >= start_thr {
                self.loud_run += 1;
                if self.loud_run >= self.cfg.start_frames {
                    self.speaking = true;
                    self.quiet_run = 0;
                    self.voiced_frames = self.loud_run;
                    self.total_frames = self.loud_run;
                    return VadEvent::Start;
                }
            } else {
                self.loud_run = 0;
            }
            return VadEvent::None;
        }

        self.total_frames += 1;
        if db >= keep_thr {
            self.voiced_frames += 1;
            self.quiet_run = 0;
        } else {
            self.quiet_run += 1;
        }
        let max_frames = self.cfg.max_utterance_ms / FRAME_MS;
        let hang = self.cfg.hangover_ms / FRAME_MS;
        if self.quiet_run >= hang {
            return self.finish(VadEvent::End);
        }
        if self.total_frames >= max_frames {
            return self.finish(VadEvent::EndCapped);
        }
        VadEvent::None
    }

    fn finish(&mut self, ev: VadEvent) -> VadEvent {
        self.speaking = false;
        self.loud_run = 0;
        let voiced_ms = self.voiced_frames * FRAME_MS;
        self.voiced_frames = 0;
        self.total_frames = 0;
        if voiced_ms < self.cfg.min_speech_ms {
            VadEvent::Discard
        } else {
            ev
        }
    }

    /// Force the detector back to idle (push-to-talk took over, or the mode changed).
    pub fn reset(&mut self) {
        self.speaking = false;
        self.loud_run = 0;
        self.quiet_run = 0;
        self.voiced_frames = 0;
        self.total_frames = 0;
    }
}
