//! The brain behind the agent loop: a `Model` turns "task + what is on screen + what
//! happened so far" into the next action. Backends live in `fathom-brain`; the loop in
//! `agent.rs` only sees this trait.

use crate::Action;
use serde::{Deserialize, Serialize};
use std::fmt;

/// How hard to think. Instant answers in one model call at most; deep gets more steps,
/// bigger screen outlines and a thinking-enabled model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Instant,
    #[default]
    Normal,
    Deep,
}

impl Effort {
    pub fn parse(s: &str) -> Option<Effort> {
        match s.trim().to_ascii_lowercase().as_str() {
            "instant" | "fast" => Some(Effort::Instant),
            "normal" | "default" => Some(Effort::Normal),
            "deep" | "think" | "thorough" => Some(Effort::Deep),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Effort::Instant => "instant",
            Effort::Normal => "normal",
            Effort::Deep => "deep",
        }
    }
    pub fn max_steps(self) -> u32 {
        match self {
            Effort::Instant => 1,
            Effort::Normal => 12,
            Effort::Deep => 30,
        }
    }
    /// Cap on UI elements sent to the model per step.
    pub fn max_nodes(self) -> usize {
        match self {
            Effort::Instant => 120,
            Effort::Normal => 250,
            Effort::Deep => 600,
        }
    }
    pub fn max_depth(self) -> usize {
        match self {
            Effort::Instant => 8,
            Effort::Normal => 10,
            Effort::Deep => 14,
        }
    }
    /// Ask the model to think before answering (only `Deep`).
    pub fn thinking(self) -> bool {
        self == Effort::Deep
    }
    /// Re-read the screen after each action to confirm it did something.
    pub fn verifies(self) -> bool {
        self != Effort::Instant
    }
}

/// What the model is shown of the screen.
#[derive(Debug, Clone, Default)]
pub struct Outline {
    /// The whole outline: header, other windows, elements.
    pub full: String,
    /// Only what changed since the previous step, when that is much smaller.
    pub diff: Option<String>,
    pub nodes: usize,
    /// Hash of the window title and its elements; changes when the screen did.
    pub digest: u64,
}

/// One finished step, as remembered for the next prompt (and for `fathom continue`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryItem {
    pub step: u32,
    pub action: Action,
    /// "ok", or "error[kind]: message", or "interrupted".
    pub outcome: String,
    /// The screen changed after the action (None = not checked).
    pub changed: Option<bool>,
    /// Backend confirmed the post-condition itself.
    pub verified: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct StepRequest<'a> {
    pub task: &'a str,
    pub effort: Effort,
    /// 1-based step number within the task (continues across `fathom continue`).
    pub step: u32,
    /// Steps already taken *in this run*; 0 means the model has no conversation yet.
    pub steps_this_run: u32,
    pub outline: &'a Outline,
    pub history: &'a [HistoryItem],
    pub observation_id: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Act(Action),
    Done(String),
    Fail(String),
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Usage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// Input tokens served from a prompt cache.
    pub cached_tokens: u32,
}

#[derive(Debug, Clone)]
pub struct StepReply {
    pub decision: Decision,
    pub usage: Usage,
    pub millis: f64,
    /// The model's raw JSON, for the log.
    pub raw: String,
}

#[derive(Debug, Clone)]
pub enum ModelError {
    /// Still loading ("getting ready"); rule-based commands keep working.
    NotReady(String),
    Transport(String),
    /// The reply was not a valid action.
    BadReply(String),
    Auth(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::NotReady(m) => write!(f, "model not ready: {m}"),
            ModelError::Transport(m) => write!(f, "model request failed: {m}"),
            ModelError::BadReply(m) => write!(f, "model gave an unusable reply: {m}"),
            ModelError::Auth(m) => write!(f, "model authentication failed: {m}"),
        }
    }
}

impl std::error::Error for ModelError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelState {
    Loading,
    Ready,
    Failed(String),
}

pub trait Model: Send + Sync {
    fn name(&self) -> String;

    fn state(&self) -> ModelState {
        ModelState::Ready
    }

    /// Start loading in the background (no-op for remote models).
    fn warm_up(&self) {}

    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError>;

    /// Pick which app the user meant from ambiguous or unmatched names: an index into
    /// `candidates`, or `None` for "none of these". Used only after fuzzy matching failed.
    fn pick_app(&self, _query: &str, _candidates: &[String]) -> Result<Option<usize>, ModelError> {
        Ok(None)
    }

    /// Forget any conversation (a new task starts).
    fn reset(&self) {}
}
