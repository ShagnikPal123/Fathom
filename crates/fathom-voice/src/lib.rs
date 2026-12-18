//! Voice input for Fathom: push-to-talk and a hands-free "Hey Fathom" wake phrase,
//! streaming transcription, barge-in, calibration, and protection against
//! Fathom's own sounds. See `docs/VOICE.md`.

pub mod audio;
#[cfg(feature = "mic")]
pub mod capture;
pub mod calibration;
pub mod engine;
pub mod gate;
pub mod pipeline;
pub mod speak;
pub mod stt;
pub mod vad;
pub mod wake;

pub use engine::{Ctl, Input, VoiceHandle, spawn};
pub use calibration::{Advice, Calibration, Calibrator};
pub use gate::SelfSoundGate;
pub use pipeline::{AgentState, FrameCtx, Mode, Pipeline, PipelineConfig, VoiceEvent};
pub use stt::{Stt, Transcript, VoiceError};
pub use vad::{Vad, VadConfig};
