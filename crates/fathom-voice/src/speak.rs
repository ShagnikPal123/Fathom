//! Optional spoken replies. Off by default; the app turns it on in settings.

/// Anything that can say a sentence out loud. While `speak` is audible the app
/// sets `AgentState::Speaking` and mutes the [`crate::SelfSoundGate`] so Fathom
/// does not hear itself.
pub trait Speaker: Send {
    fn speak(&mut self, text: &str) -> Result<(), crate::VoiceError>;
    fn stop(&mut self);
    fn is_speaking(&self) -> bool;
}

/// Silent speaker: the default.
#[derive(Default)]
pub struct NullSpeaker;

impl Speaker for NullSpeaker {
    fn speak(&mut self, _: &str) -> Result<(), crate::VoiceError> {
        Ok(())
    }
    fn stop(&mut self) {}
    fn is_speaking(&self) -> bool {
        false
    }
}

/// Estimated audible length of a sentence, to size the self-sound mute window
/// when the engine cannot report exact playback time.
pub fn estimate_speech_duration(text: &str) -> std::time::Duration {
    // ~2.7 words per second is a normal TTS rate.
    let words = text.split_whitespace().count() as f32;
    std::time::Duration::from_millis((words / 2.7 * 1000.0) as u64 + 300)
}

#[cfg(feature = "tts")]
pub use os_tts::OsSpeaker;

#[cfg(feature = "tts")]
mod os_tts {
    use super::Speaker;
    use crate::VoiceError;

    /// Windows SAPI/WinRT voice (or the platform default) through the `tts` crate.
    pub struct OsSpeaker(tts::Tts);

    impl OsSpeaker {
        pub fn new() -> Result<Self, VoiceError> {
            tts::Tts::default()
                .map(Self)
                .map_err(|e| VoiceError::Audio(e.to_string()))
        }
    }

    impl Speaker for OsSpeaker {
        fn speak(&mut self, text: &str) -> Result<(), VoiceError> {
            self.0
                .speak(text, true)
                .map(|_| ())
                .map_err(|e| VoiceError::Audio(e.to_string()))
        }
        fn stop(&mut self) {
            let _ = self.0.stop();
        }
        fn is_speaking(&self) -> bool {
            self.0.is_speaking().unwrap_or(false)
        }
    }
}
