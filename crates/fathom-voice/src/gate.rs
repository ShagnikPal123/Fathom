//! Keeps Fathom's own sounds (setup chimes, "listening" ticks, confirmation tones,
//! optional spoken replies) from being heard as the user speaking.
//!
//! The UI sound player holds a clone of [`SelfSoundGate`] and calls
//! [`SelfSoundGate::mute_for`] right before it plays something. While the gate is
//! closed the voice pipeline will not *start* an utterance and will not learn
//! the noise floor, so the sound can neither trigger Fathom nor teach it that
//! the room is loud. An utterance already in progress is not cut off.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct SelfSoundGate {
    origin: Instant,
    /// Milliseconds since `origin` until which the gate stays closed.
    until_ms: Arc<AtomicU64>,
}

impl Default for SelfSoundGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SelfSoundGate {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            until_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    /// Close the gate for `sound_len` plus a short tail for room reverb.
    pub fn mute_for(&self, sound_len: Duration) {
        let until = self.now_ms() + sound_len.as_millis() as u64 + 150;
        self.until_ms.fetch_max(until, Ordering::Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.now_ms() < self.until_ms.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutes_then_releases() {
        let g = SelfSoundGate::new();
        assert!(!g.is_muted());
        g.mute_for(Duration::from_millis(10));
        assert!(g.is_muted());
        std::thread::sleep(Duration::from_millis(200));
        assert!(!g.is_muted());
    }

    #[test]
    fn clones_share_state() {
        let g = SelfSoundGate::new();
        let h = g.clone();
        h.mute_for(Duration::from_millis(500));
        assert!(g.is_muted());
    }
}
