//! Fathom core: plain data types and the `Platform` trait. No OS code lives here.

mod monitor;
mod outline;
mod platform;
mod tree;
mod types;

pub use monitor::{RelativePosition, relative_position};
pub use outline::{format_monitors, format_outline, format_windows};
pub use platform::{Platform, PlatformError};
pub use tree::WalkState;
pub use types::*;
