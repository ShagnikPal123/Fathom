//! Fathom core: plain data types and the `Platform` trait. No OS code lives here.

mod action;
mod actlog;
mod agent;
mod appmatch;
mod chord;
mod fuzzy;
mod intent;
mod memory;
mod model;
mod monitor;
mod outline;
mod overlay;
mod paths;
mod phrase;
mod platform;
pub mod protocol;
mod risk;
mod safety;
mod tree;
mod trim;
mod types;
mod undo;
mod url;

pub use action::*;
pub use actlog::{iso as iso_time, log as action_log, log_dir};
pub use agent::{
    AgentConfig, Cancel, REPEAT_LIMIT, Report, StepLog, Stop, TaskState, resolve_this,
    run as run_agent,
};
pub use appmatch::{AppEntry, AppMatch, Scored, clean_query, decide, edit_distance, norm, rank};
pub use chord::{Chord, parse_chord};
pub use fuzzy::fuzzy_score;
pub use intent::{
    asks_for_a_choice, normalize as normalize_request, pick as random_pick_index, random_numbers,
    random_pick,
};
pub use memory::{ACCEPT_AFTER, Correction, Habit, Memory, storable};
pub use model::*;
pub use monitor::{RelativePosition, relative_position, resolve_monitor, snap_bounds};
pub use outline::{format_monitors, format_outline, format_windows};
pub use overlay::{
    Annotation, DEFAULT_MS, Shape, annotate, cursor_to, has_overlay, is_teach, set_agent_cursor,
    set_overlay_sink, set_teach, teach_text,
};
pub use paths::home_dir;
pub use phrase::{
    CURRENT_MONITOR, Parsed, THIS, builtin_alias, parse as parse_phrase, strip_polite,
};
pub use platform::{Platform, PlatformError};
pub use risk::risky_label;
pub use safety::{
    Approver, Scope, ask_approval, check_scope, clear_kill, has_approver, is_killed, request_kill,
    scope, set_approver, set_scope,
};
pub use tree::{WalkState, find_by_name, find_ref};
pub use trim::Trimmer;
pub use types::*;
pub use undo::undo_for;
pub use url::url_to_argv;
