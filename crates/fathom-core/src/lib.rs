//! Fathom core: plain data types and the `Platform` trait. No OS code lives here.

mod action;
mod chord;
mod fuzzy;
mod monitor;
mod outline;
mod platform;
mod risk;
mod tree;
mod types;

pub use action::*;
pub use chord::{Chord, parse_chord};
pub use fuzzy::fuzzy_score;
pub use monitor::{RelativePosition, relative_position, resolve_monitor, snap_bounds};
pub use outline::{format_monitors, format_outline, format_windows};
pub use platform::{Platform, PlatformError};
pub use risk::risky_label;
pub use tree::{WalkState, find_by_name, find_ref};
pub use types::*;
