//! Fathom macOS backend. UNTESTED ON REAL HARDWARE: written and type-checked on Linux
//! against `aarch64-apple-darwin`, never run. See docs/MAC-BACKEND.md.

pub mod keymap;
pub mod safety;
pub mod types;

#[cfg(target_os = "macos")]
mod ax;
#[cfg(all(target_os = "macos", feature = "capture"))]
mod capture;
#[cfg(target_os = "macos")]
mod display;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod mac;

pub use types::*;

#[cfg(target_os = "macos")]
pub use mac::MacPlatform;

/// Non-mac hosts get a constructor that fails cleanly so workspace builds stay green.
#[cfg(not(target_os = "macos"))]
pub struct MacPlatform;
#[cfg(not(target_os = "macos"))]
impl MacPlatform {
    pub fn new() -> Result<Self> {
        Err(Error::NotMacos)
    }
}
#[cfg(not(target_os = "macos"))]
impl Platform for MacPlatform {
    fn observe(&self, _: ObserveRequest) -> Result<Observation> {
        Err(Error::NotMacos)
    }
    fn act(&self, _: ObservationId, _: Action) -> Result<ActResult> {
        Err(Error::NotMacos)
    }
    fn release_all(&self) {}
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            accessibility_trusted: false,
            screen_recording: false,
            background_input: false,
            notes: vec!["not macOS".into()],
        }
    }
}
