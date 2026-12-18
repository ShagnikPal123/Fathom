//! Runs a [`Pipeline`] on its own thread so recognition never blocks audio capture
//! or the UI. Audio and control messages share one channel, which keeps their
//! order (a push-to-talk release always lands after the audio it ends).

use crate::audio::{FRAME_LEN, Framer};
use crate::calibration::Calibration;
use crate::gate::SelfSoundGate;
use crate::pipeline::{AgentState, FrameCtx, Mode, Pipeline, PipelineConfig, VoiceEvent};
use crate::stt::{Stt, VoiceError};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

pub enum Ctl {
    PttDown,
    PttUp,
    SetMode(Mode),
    SetAgent(AgentState),
    ApplyCalibration(Calibration),
    Shutdown,
}

pub enum Input {
    /// 16 kHz mono f32 samples, any length.
    Audio(Vec<f32>),
    Ctl(Ctl),
}

pub struct VoiceHandle {
    tx: Sender<Input>,
    pub events: Receiver<VoiceEvent>,
    join: Option<JoinHandle<()>>,
}

impl VoiceHandle {
    /// Sender the microphone capture (or a test) pushes audio into.
    pub fn audio_sender(&self) -> Sender<Input> {
        self.tx.clone()
    }
    fn ctl(&self, c: Ctl) {
        let _ = self.tx.send(Input::Ctl(c));
    }
    pub fn ptt_down(&self) {
        self.ctl(Ctl::PttDown)
    }
    pub fn ptt_up(&self) {
        self.ctl(Ctl::PttUp)
    }
    pub fn set_mode(&self, m: Mode) {
        self.ctl(Ctl::SetMode(m))
    }
    pub fn set_agent_state(&self, s: AgentState) {
        self.ctl(Ctl::SetAgent(s))
    }
    pub fn apply_calibration(&self, c: Calibration) {
        self.ctl(Ctl::ApplyCalibration(c))
    }
    pub fn shutdown(mut self) -> Result<(), VoiceError> {
        self.ctl(Ctl::Shutdown);
        if let Some(j) = self.join.take() {
            j.join().map_err(|_| VoiceError::Stopped)?;
        }
        Ok(())
    }
}

/// Start the voice thread. `gate` is shared with Fathom's sound player.
pub fn spawn<S: Stt + 'static>(cfg: PipelineConfig, stt: S, gate: SelfSoundGate) -> VoiceHandle {
    let (tx, rx) = mpsc::channel::<Input>();
    let (etx, erx) = mpsc::channel::<VoiceEvent>();
    let join = std::thread::Builder::new()
        .name("fathom-voice".into())
        .spawn(move || run(cfg, stt, gate, rx, etx))
        .expect("spawn voice thread");
    VoiceHandle {
        tx,
        events: erx,
        join: Some(join),
    }
}

fn run<S: Stt>(
    cfg: PipelineConfig,
    stt: S,
    gate: SelfSoundGate,
    rx: Receiver<Input>,
    etx: Sender<VoiceEvent>,
) {
    let mut pipe = Pipeline::new(cfg, stt);
    let mut framer = Framer::default();
    let mut queue: VecDeque<Input> = VecDeque::new();
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(i) => queue.push_back(i),
                Err(_) => return,
            }
        }
        for i in rx.try_iter() {
            queue.push_back(i);
        }
        let pending_samples: usize = queue
            .iter()
            .map(|i| if let Input::Audio(a) = i { a.len() } else { 0 })
            .sum();
        let Some(item) = queue.pop_front() else {
            continue;
        };
        let events = match item {
            Input::Audio(a) => {
                let behind = pending_samples > 12 * FRAME_LEN; // > ~240 ms of backlog
                let mut ev = Vec::new();
                for f in framer.push(&a) {
                    ev.extend(pipe.feed(
                        &f,
                        FrameCtx {
                            gated: gate.is_muted(),
                            behind,
                        },
                    ));
                }
                ev
            }
            Input::Ctl(Ctl::PttDown) => pipe.ptt_down(),
            Input::Ctl(Ctl::PttUp) => pipe.ptt_up(),
            Input::Ctl(Ctl::SetMode(m)) => {
                pipe.set_mode(m);
                vec![]
            }
            Input::Ctl(Ctl::SetAgent(s)) => {
                pipe.set_agent_state(s);
                vec![]
            }
            Input::Ctl(Ctl::ApplyCalibration(c)) => {
                pipe.apply_calibration(&c);
                vec![]
            }
            Input::Ctl(Ctl::Shutdown) => return,
        };
        for e in events {
            if etx.send(e).is_err() {
                return;
            }
        }
    }
}
