//! Fathom core: plain data types and the `Platform` trait. No OS code lives here.

mod action;
mod agent;
mod appmatch;
mod chord;
mod fuzzy;
mod memory;
mod model;
mod monitor;
mod outline;
mod paths;
mod phrase;
mod platform;
pub mod protocol;
mod risk;
mod tree;
mod trim;
mod types;

pub use action::*;
pub use agent::{
    AgentConfig, Cancel, REPEAT_LIMIT, Report, StepLog, Stop, TaskState, resolve_this,
    run as run_agent,
};
pub use appmatch::{AppEntry, AppMatch, Scored, clean_query, decide, edit_distance, norm, rank};
pub use chord::{Chord, parse_chord};
pub use fuzzy::fuzzy_score;
pub use memory::{ACCEPT_AFTER, Correction, Habit, Memory, storable};
pub use model::*;
pub use monitor::{RelativePosition, relative_position, resolve_monitor, snap_bounds};
pub use outline::{format_monitors, format_outline, format_windows};
pub use paths::home_dir;
pub use phrase::{
    CURRENT_MONITOR, Parsed, THIS, builtin_alias, parse as parse_phrase, strip_polite,
};
pub use platform::{Platform, PlatformError};
pub use risk::risky_label;
pub use tree::{WalkState, find_by_name, find_ref};
pub use trim::Trimmer;
pub use types::*;
