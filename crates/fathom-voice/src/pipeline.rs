//! The voice state machine. Pure and synchronous: audio frames in, [`VoiceEvent`]s
//! out, a recogniser behind the [`Stt`] trait. No threads, no clock besides the
//! audio itself, so every behaviour here is unit-testable with synthetic audio.
//!
//! What it does, in the order the user experiences it:
//! * **Push-to-talk** starts capturing on key-down (with 100 ms of pre-roll) and
//!   finishes on key-up. Always available, in every mode.
//! * **Wake phrase**: listens continuously; the first ~2.5 s of each utterance is
//!   transcribed to look for "Hey Fathom". Utterances without it are dropped
//!   without a final transcription (cheap, and private).
//! * **Streaming**: while the user is still speaking, partial transcripts are
//!   emitted every ~400 ms with a *stable prefix* (words two consecutive
//!   hypotheses agree on) so the agent can start acting before the sentence ends.
//! * **Barge-in**: speech (push-to-talk, wake phrase, or any speech in an open
//!   follow-up window) while the agent is working/speaking raises `Interrupt`;
//!   a spoken "stop" raises `Stop` as soon as it is recognised, without waiting
//!   for the end of the utterance.

use crate::audio::{FRAME_LEN, FRAME_MS, rms, to_db};
use crate::stt::Stt;
use crate::vad::{Vad, VadConfig, VadEvent};
use crate::wake::{Control, clean_transcript, match_control, match_wake, words};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Only the push-to-talk key starts listening.
    PushToTalk,
    /// Hands-free: "Hey Fathom ..." (push-to-talk also works).
    WakePhrase,
    /// Everything said is a command. For headsets and quiet rooms.
    AlwaysOn,
}

/// What the agent is doing right now; the app keeps the pipeline informed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Idle,
    /// Executing a task (so speech is an interruption).
    Working,
    /// Speaking a reply aloud (also raises the trigger bar against echo).
    Speaking,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineConfig {
    pub mode: Mode,
    pub vad: VadConfig,
    pub input_gain: f32,
    /// The word after "hey". Configurable so a branded name can replace it later.
    pub wake_name: String,
    /// After a wake phrase or command, further speech is accepted without the wake word for this long.
    pub follow_up_ms: u32,
    pub partial_interval_ms: u32,
    /// Don't bother transcribing less audio than this.
    pub min_partial_ms: u32,
    /// In wake mode, stop probing an utterance for the wake phrase after this long.
    pub wake_probe_ms: u32,
    /// Extra trigger threshold (dB) while the agent speaks, against echo.
    pub speaking_extra_db: f32,
    /// Recogniser input is capped to the most recent N seconds.
    pub max_stt_secs: u32,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            mode: Mode::WakePhrase,
            vad: VadConfig::default(),
            input_gain: 1.0,
            wake_name: "fathom".into(),
            follow_up_ms: 6000,
            partial_interval_ms: 400,
            min_partial_ms: 500,
            wake_probe_ms: 2500,
            speaking_extra_db: 8.0,
            max_stt_secs: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum VoiceEvent {
    /// Throttled input level for the setup meter / HUD.
    Level {
        db: f32,
        floor_db: f32,
    },
    SpeechStart,
    /// Hands-free is armed: wake phrase heard (or window closed again with `false`).
    Listening(bool),
    /// "Hey Fathom" recognised.
    WakeHeard,
    /// Live transcript of the command so far. `stable` is the prefix that two
    /// consecutive recognitions agree on; safe to start acting on.
    Partial {
        text: String,
        stable: String,
    },
    /// The finished command.
    Command {
        text: String,
    },
    /// The user spoke while the agent was working or speaking.
    Interrupt,
    /// Spoken stop/cancel.
    Stop,
    /// Speech that was not addressed to Fathom (no wake phrase); text kept only for the log.
    Ignored {
        text: String,
    },
    /// Audio that turned out to be noise or too short.
    Discarded,
    Error(String),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameCtx {
    /// Fathom's own sound is playing: do not start utterances or learn the floor.
    pub gated: bool,
    /// The engine is catching up on a backlog: skip partial transcriptions.
    pub behind: bool,
}

pub struct Pipeline<S: Stt> {
    cfg: PipelineConfig,
    stt: S,
    vad: Vad,
    preroll: VecDeque<Vec<f32>>,
    utt: Vec<f32>,
    in_utt: bool,
    ptt: bool,
    clock_ms: u64,
    level_tick: u32,
    last_partial_ms: u64,
    prev_words: Vec<String>,
    last_partial_text: String,
    wake_seen: bool,
    ignore_utt: bool,
    interrupted: bool,
    stop_sent: bool,
    window_until_ms: Option<u64>,
    agent: AgentState,
}

impl<S: Stt> Pipeline<S> {
    pub fn new(cfg: PipelineConfig, stt: S) -> Self {
        let vad = Vad::new(cfg.vad.clone());
        Self {
            cfg,
            stt,
            vad,
            preroll: VecDeque::new(),
            utt: Vec::new(),
            in_utt: false,
            ptt: false,
            clock_ms: 0,
            level_tick: 0,
            last_partial_ms: 0,
            prev_words: Vec::new(),
            last_partial_text: String::new(),
            wake_seen: false,
            ignore_utt: false,
            interrupted: false,
            stop_sent: false,
            window_until_ms: None,
            agent: AgentState::Idle,
        }
    }

    pub fn stt_mut(&mut self) -> &mut S {
        &mut self.stt
    }
    pub fn set_mode(&mut self, mode: Mode) {
        self.cfg.mode = mode;
        if mode != Mode::WakePhrase {
            self.window_until_ms = None;
        }
    }
    pub fn mode(&self) -> Mode {
        self.cfg.mode
    }
    pub fn set_agent_state(&mut self, s: AgentState) {
        self.agent = s;
    }
    /// Apply a saved calibration (gain + thresholds). Keeps the learned noise floor.
    pub fn apply_calibration(&mut self, c: &crate::calibration::Calibration) {
        self.cfg.input_gain = c.input_gain;
        self.cfg.vad = c.vad.clone();
        let floor = self.vad.floor_db();
        self.vad = Vad::new(c.vad.clone());
        self.vad.set_floor_db(floor);
    }
    pub fn is_listening_window_open(&self) -> bool {
        self.window_until_ms.is_some()
    }

    fn window_open(&self) -> bool {
        self.window_until_ms.is_some_and(|t| self.clock_ms < t)
    }

    fn open_window(&mut self, out: &mut Vec<VoiceEvent>) {
        let was = self.window_until_ms.is_some();
        self.window_until_ms = Some(self.clock_ms + u64::from(self.cfg.follow_up_ms));
        if !was {
            out.push(VoiceEvent::Listening(true));
        }
    }

    // ---------------------------------------------------------------- push-to-talk

    pub fn ptt_down(&mut self) -> Vec<VoiceEvent> {
        let mut out = Vec::new();
        if self.ptt {
            return out;
        }
        self.ptt = true;
        self.vad.reset();
        self.begin_utterance(&mut out, 5);
        self.wake_seen = true; // addressed by definition
        self.raise_interrupt(&mut out);
        out
    }

    pub fn ptt_up(&mut self) -> Vec<VoiceEvent> {
        let mut out = Vec::new();
        if !self.ptt {
            return out;
        }
        self.ptt = false;
        self.finalize(&mut out, true);
        out
    }

    // ---------------------------------------------------------------- frames

    pub fn feed(&mut self, raw: &[f32], ctx: FrameCtx) -> Vec<VoiceEvent> {
        debug_assert_eq!(raw.len(), FRAME_LEN);
        let mut out = Vec::new();
        let frame: Vec<f32> = raw
            .iter()
            .map(|s| (s * self.cfg.input_gain).clamp(-1.0, 1.0))
            .collect();
        self.clock_ms += u64::from(FRAME_MS);

        self.level_tick += 1;
        if self.level_tick.is_multiple_of(5) {
            out.push(VoiceEvent::Level {
                db: to_db(rms(&frame)),
                floor_db: self.vad.floor_db(),
            });
        }
        if let Some(t) = self.window_until_ms
            && self.clock_ms >= t
            && !self.in_utt
        {
            self.window_until_ms = None;
            out.push(VoiceEvent::Listening(false));
        }

        if self.ptt {
            self.utt.push_frame(&frame);
            self.maybe_partial(&mut out, ctx);
            return out;
        }

        let extra = if self.agent == AgentState::Speaking {
            self.cfg.speaking_extra_db
        } else {
            0.0
        };
        match self.vad.process(&frame, ctx.gated, extra) {
            VadEvent::None => {
                if self.in_utt {
                    self.utt.push_frame(&frame);
                    self.maybe_partial(&mut out, ctx);
                } else {
                    self.push_preroll(frame);
                }
            }
            VadEvent::Start => {
                self.push_preroll(frame);
                let n = (self.cfg.vad.preroll_ms / FRAME_MS) as usize + 1;
                self.begin_utterance(&mut out, n);
                // In always-on mode, or inside an open follow-up window, speech is addressed already.
                if self.cfg.mode == Mode::AlwaysOn || self.window_open() {
                    self.wake_seen = true;
                    self.raise_interrupt(&mut out);
                }
            }
            VadEvent::End | VadEvent::EndCapped => {
                self.utt.push_frame(&frame);
                self.finalize(&mut out, false);
            }
            VadEvent::Discard => {
                self.reset_utterance();
                out.push(VoiceEvent::Discarded);
            }
        }
        out
    }

    fn push_preroll(&mut self, frame: Vec<f32>) {
        let max = (self.cfg.vad.preroll_ms / FRAME_MS) as usize + 1;
        self.preroll.push_back(frame);
        while self.preroll.len() > max {
            self.preroll.pop_front();
        }
    }

    fn begin_utterance(&mut self, out: &mut Vec<VoiceEvent>, preroll_frames: usize) {
        self.reset_utterance();
        self.in_utt = true;
        self.last_partial_ms = self.clock_ms;
        let skip = self.preroll.len().saturating_sub(preroll_frames);
        for f in self.preroll.drain(..).skip(skip) {
            self.utt.extend_from_slice(&f);
        }
        out.push(VoiceEvent::SpeechStart);
    }

    fn reset_utterance(&mut self) {
        self.utt.clear();
        self.in_utt = false;
        self.prev_words.clear();
        self.last_partial_text.clear();
        self.wake_seen = false;
        self.ignore_utt = false;
        self.interrupted = false;
        self.stop_sent = false;
    }

    fn raise_interrupt(&mut self, out: &mut Vec<VoiceEvent>) {
        if self.agent != AgentState::Idle && !self.interrupted {
            self.interrupted = true;
            out.push(VoiceEvent::Interrupt);
        }
    }

    fn utt_ms(&self) -> u64 {
        self.utt.len() as u64 * 1000 / u64::from(crate::audio::SAMPLE_RATE)
    }

    fn transcribe_tail(&mut self, out: &mut Vec<VoiceEvent>) -> Option<String> {
        let max = self.cfg.max_stt_secs as usize * crate::audio::SAMPLE_RATE as usize;
        let start = self.utt.len().saturating_sub(max);
        match self.stt.transcribe(&self.utt[start..]) {
            Ok(t) => Some(clean_transcript(&t.text)),
            Err(e) => {
                out.push(VoiceEvent::Error(e.to_string()));
                None
            }
        }
    }

    /// Live recognition while the user is still talking.
    fn maybe_partial(&mut self, out: &mut Vec<VoiceEvent>, ctx: FrameCtx) {
        if ctx.behind
            || self.ignore_utt
            || self.clock_ms - self.last_partial_ms < u64::from(self.cfg.partial_interval_ms)
            || self.utt_ms() < u64::from(self.cfg.min_partial_ms)
            || (!self.ptt && self.vad.voiced_ms() < self.cfg.min_partial_ms / 2)
        {
            return;
        }
        // Wake mode, not yet addressed: only probe the opening seconds.
        let addressed =
            self.wake_seen || self.ptt || self.cfg.mode == Mode::AlwaysOn || self.window_open();
        if !addressed && self.utt_ms() > u64::from(self.cfg.wake_probe_ms) {
            self.ignore_utt = true; // never heard the wake phrase: stop spending CPU on this speech
            return;
        }
        self.last_partial_ms = self.clock_ms;
        let Some(text) = self.transcribe_tail(out) else {
            return;
        };

        let mut command = text.clone();
        let mut now_addressed = addressed;
        if let Some(m) = match_wake(&text, &self.cfg.wake_name) {
            command = m.rest;
            if !self.wake_seen {
                self.wake_seen = true;
                now_addressed = true;
                out.push(VoiceEvent::WakeHeard);
                self.open_window(out);
                self.raise_interrupt(out);
            }
        }
        if !now_addressed {
            return;
        }
        if match_control(&command) == Some(Control::Stop) && !self.stop_sent {
            self.stop_sent = true;
            out.push(VoiceEvent::Stop);
            return;
        }
        if command.is_empty() || command == self.last_partial_text {
            return;
        }
        let cur = words(&command);
        let stable = stable_prefix(&self.prev_words, &cur, &command);
        self.prev_words = cur;
        self.last_partial_text = command.clone();
        out.push(VoiceEvent::Partial {
            text: command,
            stable,
        });
    }

    /// End of utterance (VAD silence, push-to-talk release, or length cap).
    fn finalize(&mut self, out: &mut Vec<VoiceEvent>, via_ptt: bool) {
        let in_utt = self.in_utt;
        let skip_stt = self.ignore_utt || !in_utt;
        let loud_enough = via_ptt && self.utt_ms() >= 200 && !self.utt.is_empty();
        let text = if skip_stt || (via_ptt && !loud_enough) {
            None
        } else {
            self.transcribe_tail(out)
        };
        let was_addressed =
            self.wake_seen || via_ptt || self.cfg.mode == Mode::AlwaysOn || self.window_open();
        let announced = self.wake_seen;
        let stop_sent = self.stop_sent;
        let interrupted = self.interrupted;
        self.reset_utterance();

        let Some(text) = text else {
            if in_utt {
                out.push(VoiceEvent::Discarded);
            }
            return;
        };
        if text.is_empty() {
            out.push(VoiceEvent::Discarded);
            return;
        }
        let (command, woke) = match match_wake(&text, &self.cfg.wake_name) {
            Some(m) => (m.rest, true),
            None => (text.clone(), false),
        };
        if woke && !announced {
            out.push(VoiceEvent::WakeHeard);
            if self.agent != AgentState::Idle && !interrupted {
                out.push(VoiceEvent::Interrupt);
            }
        }
        if !(was_addressed || woke) {
            out.push(VoiceEvent::Ignored { text });
            return;
        }
        if self.cfg.mode == Mode::WakePhrase {
            self.open_window(out);
        }
        if command.is_empty() {
            return; // wake phrase alone: now armed, wait for the command
        }
        if match_control(&command) == Some(Control::Stop) {
            if !stop_sent {
                out.push(VoiceEvent::Stop);
            }
            return;
        }
        out.push(VoiceEvent::Command { text: command });
    }
}

/// Words that both hypotheses agree on from the start, rendered with the *current*
/// hypothesis' original spelling/punctuation.
fn stable_prefix(prev: &[String], cur: &[String], cur_text: &str) -> String {
    let n = prev.iter().zip(cur).take_while(|(a, b)| a == b).count();
    cur_text
        .split_whitespace()
        .take(n)
        .collect::<Vec<_>>()
        .join(" ")
}

trait PushFrame {
    fn push_frame(&mut self, f: &[f32]);
}
impl PushFrame for Vec<f32> {
    fn push_frame(&mut self, f: &[f32]) {
        self.extend_from_slice(f);
    }
}
