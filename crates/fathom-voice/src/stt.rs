//! Speech-to-text behind a trait, so the recogniser can be swapped (Whisper today,
//! Moonshine / Parakeet / a cloud service later) without touching the pipeline.

use std::collections::VecDeque;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("speech recogniser failed: {0}")]
    Stt(String),
    #[error("audio device: {0}")]
    Audio(String),
    #[error("voice engine stopped")]
    Stopped,
}

#[derive(Debug, Clone, Default)]
pub struct Transcript {
    pub text: String,
    /// Wall-clock time the recogniser took, for latency reporting.
    pub took: Duration,
}

pub trait Stt: Send {
    /// Transcribe 16 kHz mono f32 audio. Implementations must tolerate very
    /// short input (pad if the engine needs a minimum length).
    fn transcribe(&mut self, pcm: &[f32]) -> Result<Transcript, VoiceError>;
    fn name(&self) -> String;
}

/// Test double: returns scripted replies in order (repeating the last), and
/// records the audio length it was asked to transcribe.
pub struct ScriptedStt {
    replies: VecDeque<String>,
    last: String,
    pub calls: Vec<usize>,
}

impl ScriptedStt {
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(replies: I) -> Self {
        Self {
            replies: replies.into_iter().map(Into::into).collect(),
            last: String::new(),
            calls: Vec::new(),
        }
    }
}

impl Stt for ScriptedStt {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<Transcript, VoiceError> {
        self.calls.push(pcm.len());
        if let Some(r) = self.replies.pop_front() {
            self.last = r;
        }
        Ok(Transcript {
            text: self.last.clone(),
            took: Duration::ZERO,
        })
    }
    fn name(&self) -> String {
        "scripted".into()
    }
}

#[cfg(feature = "whisper")]
pub use whisper_backend::{WhisperConfig, WhisperStt};

#[cfg(feature = "whisper")]
mod whisper_backend {
    use super::*;
    use crate::audio::SAMPLE_RATE;
    use std::time::Instant;
    use whisper_rs::{
        FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
    };

    #[derive(Clone, Debug)]
    pub struct WhisperConfig {
        pub model_path: String,
        pub threads: i32,
        /// Needs a build with `whisper-cuda` (or another GPU feature) to have any effect.
        pub use_gpu: bool,
        /// ISO code, or None to auto-detect (slower).
        pub language: Option<String>,
    }

    impl WhisperConfig {
        pub fn new(model_path: impl Into<String>) -> Self {
            Self {
                model_path: model_path.into(),
                threads: 4,
                use_gpu: true,
                language: Some("en".into()),
            }
        }
    }

    pub struct WhisperStt {
        // `state` borrows nothing from `ctx` in whisper-rs 0.16 (it holds an Arc), but keep ctx alive explicitly.
        _ctx: WhisperContext,
        state: WhisperState,
        cfg: WhisperConfig,
        name: String,
    }

    impl WhisperStt {
        pub fn new(cfg: WhisperConfig) -> Result<Self, VoiceError> {
            let mut cp = WhisperContextParameters::default();
            cp.use_gpu(cfg.use_gpu);
            let ctx = WhisperContext::new_with_params(&cfg.model_path, cp)
                .map_err(|e| VoiceError::Stt(format!("load {}: {e}", cfg.model_path)))?;
            let state = ctx
                .create_state()
                .map_err(|e| VoiceError::Stt(e.to_string()))?;
            let name = format!(
                "whisper.cpp ({})",
                cfg.model_path.rsplit(['/', '\\']).next().unwrap_or("model")
            );
            Ok(Self {
                _ctx: ctx,
                state,
                cfg,
                name,
            })
        }

        /// Run once on silence so the first real request does not pay for lazy
        /// allocation and GPU kernel setup. Call at app start or on "let's go".
        pub fn warm_up(&mut self) -> Result<Duration, VoiceError> {
            let t = Instant::now();
            self.transcribe(&vec![0.0; SAMPLE_RATE as usize])?;
            Ok(t.elapsed())
        }
    }

    impl Stt for WhisperStt {
        fn transcribe(&mut self, pcm: &[f32]) -> Result<Transcript, VoiceError> {
            let t = Instant::now();
            // whisper.cpp rejects input under ~1 s, so pad short clips with silence.
            let mut padded;
            let audio: &[f32] = if pcm.len() < SAMPLE_RATE as usize + 1600 {
                padded = pcm.to_vec();
                padded.resize(SAMPLE_RATE as usize + 1600, 0.0);
                &padded
            } else {
                pcm
            };
            let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            p.set_n_threads(self.cfg.threads);
            p.set_language(self.cfg.language.as_deref());
            p.set_translate(false);
            p.set_no_context(true);
            p.set_single_segment(false);
            p.set_print_special(false);
            p.set_print_progress(false);
            p.set_print_realtime(false);
            p.set_print_timestamps(false);
            p.set_suppress_blank(true);
            p.set_temperature(0.0);
            self.state
                .full(p, audio)
                .map_err(|e| VoiceError::Stt(e.to_string()))?;
            let mut text = String::new();
            for seg in self.state.as_iter() {
                text.push_str(&seg.to_string());
            }
            Ok(Transcript {
                text: text.trim().to_string(),
                took: t.elapsed(),
            })
        }
        fn name(&self) -> String {
            self.name.clone()
        }
    }
}

/// Test double driven by a closure over the audio (e.g. "one word per 300 ms of audio"),
/// which lets pipeline tests exercise streaming partials deterministically.
pub struct FnStt<F: FnMut(&[f32]) -> String + Send>(pub F);

impl<F: FnMut(&[f32]) -> String + Send> Stt for FnStt<F> {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<Transcript, VoiceError> {
        Ok(Transcript {
            text: (self.0)(pcm),
            took: Duration::ZERO,
        })
    }
    fn name(&self) -> String {
        "fn".into()
    }
}
