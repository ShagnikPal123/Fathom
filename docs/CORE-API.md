# fathom-core API

Full text (tests removed) of the files that define the contract: platform.rs, types.rs, action.rs, model.rs, safety.rs. Other modules (agent, appmatch, memory, phrase, protocol, trim, monitor, outline, tree, chord, risk, actlog, paths) are implementation helpers: see crates/fathom-core/src and lib.rs re-exports. ModelRouter does not exist yet.

// ===== crates/fathom-core/src/platform.rs =====
use crate::{ActError, ActOptions, ActResult, Action, Observation, ObserveRequest};
use std::fmt;

#[derive(Debug)]
pub enum PlatformError {
    Unavailable(String),
    Backend(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlatformError::Unavailable(m) => write!(f, "unavailable: {m}"),
            PlatformError::Backend(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// The OS boundary. The agent loop only ever talks to this trait.
pub trait Platform {
    fn observe(&self, req: &ObserveRequest) -> Result<Observation, PlatformError>;

    /// Everything the user can open by name (cached; `refresh` forces a rebuild).
    fn app_index(&self, _refresh: bool) -> Result<Vec<crate::AppEntry>, PlatformError> {
        Ok(vec![])
    }

    /// Carry out one action. `observation_id` is the `Observation::id` the caller
    /// read element refs from; refs from any other observation are rejected as stale.
    fn act(
        &self,
        observation_id: u64,
        action: &Action,
        opts: &ActOptions,
    ) -> Result<ActResult, ActError>;
}

// ===== crates/fathom-core/src/types.rs =====
use serde::Serialize;
use std::path::PathBuf;

/// Rectangle in physical (device) pixels on the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Bounds {
    pub fn right(&self) -> i32 {
        self.x.saturating_add_unsigned(self.width)
    }
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add_unsigned(self.height)
    }
    /// Intersection area in pixels (0 when disjoint).
    pub fn overlap_area(&self, other: &Bounds) -> u64 {
        let w = (self.right().min(other.right()) as i64 - self.x.max(other.x) as i64).max(0);
        let h = (self.bottom().min(other.bottom()) as i64 - self.y.max(other.y) as i64).max(0);
        (w * h) as u64
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    /// Short stable id within one run: "1", "2", ... ordered by device name.
    pub id: String,
    /// OS device name, e.g. `\\.\DISPLAY1`.
    pub name: String,
    pub bounds: Bounds,
    /// Usable area (monitor minus taskbar).
    pub work: Bounds,
    pub dpi_scale: f64,
    pub primary: bool,
    /// Position relative to the primary monitor.
    pub position: crate::RelativePosition,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowInfo {
    /// Native window handle (HWND) as a number.
    pub id: u64,
    pub title: String,
    pub process_name: String,
    pub pid: u32,
    pub bounds: Bounds,
    /// Id of the monitor holding most of the window.
    pub monitor_id: Option<String>,
    pub focused: bool,
    /// The owning process runs elevated: UIA and input are blocked from a normal process.
    pub elevated: bool,
}

/// Which UI Automation patterns an element supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Pattern {
    Invoke,
    Value,
    Toggle,
    ScrollItem,
    Scroll,
    SelectionItem,
    ExpandCollapse,
    RangeValue,
    Text,
}

impl Pattern {
    pub fn name(self) -> &'static str {
        match self {
            Pattern::Invoke => "Invoke",
            Pattern::Value => "Value",
            Pattern::Toggle => "Toggle",
            Pattern::ScrollItem => "ScrollItem",
            Pattern::Scroll => "Scroll",
            Pattern::SelectionItem => "SelectionItem",
            Pattern::ExpandCollapse => "ExpandCollapse",
            Pattern::RangeValue => "RangeValue",
            Pattern::Text => "Text",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UiNode {
    /// Stable within one observation (depth-first order, starting at 1).
    pub ref_id: u32,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub bounds: Bounds,
    pub enabled: bool,
    pub patterns: Vec<Pattern>,
    pub children: Vec<UiNode>,
}

impl UiNode {
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(UiNode::count).sum::<usize>()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UiTree {
    pub window_id: u64,
    pub window_title: String,
    pub root: UiNode,
    pub node_count: usize,
    /// True when a depth, node or time limit cut the walk short.
    pub truncated: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Timing {
    pub stage: String,
    pub millis: f64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Observation {
    /// Identifies this observation. Actions that use its element refs must quote it.
    pub id: u64,
    pub monitors: Vec<MonitorInfo>,
    pub windows: Vec<WindowInfo>,
    pub ui_tree: Option<UiTree>,
    /// Set when the tree could not be read, with the reason (e.g. elevated window).
    pub ui_error: Option<String>,
    pub screenshot: Option<PathBuf>,
    pub timings: Vec<Timing>,
}

#[derive(Debug, Clone)]
pub struct ObserveRequest {
    /// Read the UIA tree of the first visible window whose title contains this
    /// (case-insensitive). `None` means the foreground window.
    pub window_title: Option<String>,
    pub depth: usize,
    pub max_nodes: usize,
    pub time_budget_ms: u64,
    pub include_tree: bool,
    /// Where to write a PNG screenshot, if wanted.
    pub screenshot: Option<PathBuf>,
    /// Capture this monitor id instead of the target window.
    pub monitor: Option<String>,
}

impl Default for ObserveRequest {
    fn default() -> Self {
        Self {
            window_title: None,
            depth: 12,
            max_nodes: 2000,
            time_budget_ms: 3000,
            include_tree: true,
            screenshot: None,
            monitor: None,
        }
    }
}

// ===== crates/fathom-core/src/action.rs =====
//! Actions the agent can take, and what comes back. No OS code.
//!
//! Design idea (observation ids that fence stale refs) is from lymvista/DeskDive's
//! `DesktopBackend`; the types here are written fresh. See docs/REFERENCES.md.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Which element an action targets: a `ref_id` from an observation, or a name
/// matched fuzzily against that observation's tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Ref(u32),
    Name(String),
}

impl Target {
    /// CLI form: all digits means a ref, anything else is a name.
    pub fn parse(s: &str) -> Target {
        match s.trim().parse::<u32>() {
            Ok(n) => Target::Ref(n),
            Err(_) => Target::Name(s.to_string()),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Ref(n) => write!(f, "#{n}"),
            Target::Name(s) => write!(f, "\"{s}\""),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    #[default]
    Down,
    Left,
    Right,
}

/// Which part of a monitor a window is snapped to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    #[default]
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowOp {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// Where a drag starts or ends: a screen point or an element.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Place {
    Point { x: i32, y: i32 },
    Element(Target),
}

fn default_count() -> u32 {
    1
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Invoke {
        target: Target,
    },
    SetValue {
        target: Target,
        value: String,
    },
    Toggle {
        target: Target,
    },
    Select {
        target: Target,
    },
    Expand {
        target: Target,
    },
    Collapse {
        target: Target,
    },
    ScrollIntoView {
        target: Target,
    },
    Scroll {
        #[serde(default)]
        target: Option<Target>,
        #[serde(default)]
        direction: Direction,
        /// Pages to scroll (1.0 = one large step).
        #[serde(default = "one")]
        pages: f64,
    },
    FocusWindow {
        title: String,
    },
    LaunchApp {
        name: String,
        #[serde(default)]
        wait_ms: Option<u64>,
    },
    Type {
        text: String,
        #[serde(default)]
        target: Option<Target>,
    },
    Key {
        chord: String,
        /// Window to receive the key (title substring). Default: the observed window.
        #[serde(default)]
        window: Option<String>,
    },
    /// Click an element, or a screen point when `target` is absent.
    /// `count` 2 is a double click. Non-left buttons and double clicks use the real cursor.
    Click {
        #[serde(default)]
        target: Option<Target>,
        #[serde(default)]
        x: Option<i32>,
        #[serde(default)]
        y: Option<i32>,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_count")]
        count: u32,
    },
    /// Drag from one place to another with the real cursor (only when the user is idle).
    Drag {
        from: Place,
        to: Place,
        #[serde(default)]
        button: MouseButton,
    },
    /// Press and keep holding a key ("shift", "a") or mouse button ("mouse:left").
    Hold {
        key: String,
    },
    /// Release something held with `hold`.
    Release {
        key: String,
    },
    /// Put text on the clipboard and paste it (the clipboard is restored afterwards).
    Paste {
        text: String,
        #[serde(default)]
        target: Option<Target>,
    },
    WindowMove {
        title: String,
        /// "1", "primary", "second screen", "left"... see `resolve_monitor`.
        monitor: String,
        #[serde(default)]
        side: Side,
    },
    WindowOp {
        title: String,
        op: WindowOp,
    },
    ReleaseAll,
}

impl Action {
    /// True when the action reads elements out of an observation.
    pub fn uses_elements(&self) -> bool {
        match self {
            Action::Invoke { .. }
            | Action::SetValue { .. }
            | Action::Toggle { .. }
            | Action::Select { .. }
            | Action::Expand { .. }
            | Action::Collapse { .. }
            | Action::ScrollIntoView { .. }
            | Action::Scroll { .. }
            | Action::Type { .. }
            | Action::Paste { .. } => true,
            Action::Click { target, .. } => target.is_some(),
            Action::Drag { from, to, .. } => {
                matches!(from, Place::Element(_)) || matches!(to, Place::Element(_))
            }
            _ => false,
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Action::Invoke { .. } => "invoke",
            Action::SetValue { .. } => "set_value",
            Action::Toggle { .. } => "toggle",
            Action::Select { .. } => "select",
            Action::Expand { .. } => "expand",
            Action::Collapse { .. } => "collapse",
            Action::ScrollIntoView { .. } => "scroll_into_view",
            Action::Scroll { .. } => "scroll",
            Action::FocusWindow { .. } => "focus_window",
            Action::LaunchApp { .. } => "launch_app",
            Action::Type { .. } => "type",
            Action::Key { .. } => "key",
            Action::Click { .. } => "click",
            Action::Drag { .. } => "drag",
            Action::Hold { .. } => "hold",
            Action::Release { .. } => "release",
            Action::Paste { .. } => "paste",
            Action::WindowMove { .. } => "window_move",
            Action::WindowOp { .. } => "window_op",
            Action::ReleaseAll => "release_all",
        }
    }
}

/// How an action was carried out. Tried in this order; later ones only when
/// earlier ones cannot do the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    /// UI Automation pattern: no cursor movement, no focus change.
    Uia,
    /// Window message (WM_CHAR, WM_SETTEXT, WM_MOUSEWHEEL, ...) posted to a window.
    WindowMsg,
    /// Window management API (SetWindowPos, ShowWindow, ShellExecute).
    WindowMgmt,
    /// Synthetic mouse/keyboard input. Last resort: moves the cursor or takes focus.
    SimulatedInput,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActResult {
    pub method: Method,
    /// True only when a post-condition was observed (value read back, state changed, bounds matched).
    pub verified: bool,
    pub note: String,
    pub millis: f64,
}

#[derive(Debug, Clone)]
pub enum ActError {
    /// The observation id is not the latest one. Observe again.
    Stale {
        given: u64,
        current: u64,
    },
    NotFound(String),
    /// The target belongs to an elevated (admin) process.
    Elevated(String),
    /// A risky label (send, delete, buy...) was hit without approval.
    ApprovalRequired {
        label: String,
        word: String,
    },
    Unsupported(String),
    /// Simulated input was needed but the user never went idle.
    UserActive(String),
    /// Physical input arrived while simulated input was running; it was stopped.
    Aborted(String),
    /// The target is outside the app/display limit the user set.
    OutOfScope(String),
    /// Refused by policy: the user declined, or nobody could be asked.
    Blocked(String),
    Backend(String),
}

impl ActError {
    pub fn kind(&self) -> &'static str {
        match self {
            ActError::Stale { .. } => "stale",
            ActError::NotFound(_) => "not_found",
            ActError::Elevated(_) => "elevated",
            ActError::ApprovalRequired { .. } => "approval_required",
            ActError::Unsupported(_) => "unsupported",
            ActError::UserActive(_) => "user_active",
            ActError::Aborted(_) => "aborted",
            ActError::OutOfScope(_) => "out_of_scope",
            ActError::Blocked(_) => "blocked",
            ActError::Backend(_) => "backend",
        }
    }
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActError::Stale { given, current } => write!(
                f,
                "stale observation {given} (current is {current}): observe again before acting"
            ),
            ActError::NotFound(m) | ActError::Unsupported(m) | ActError::Backend(m) => {
                write!(f, "{m}")
            }
            ActError::Elevated(t) => write!(
                f,
                "elevated: '{t}' runs as administrator; UI Automation, window messages and input are blocked from a normal process"
            ),
            ActError::ApprovalRequired { label, word } => write!(
                f,
                "approval required: '{label}' looks risky (matched '{word}'). Only the person at the keyboard can allow it, from Fathom's on-screen prompt (run it through the tray app)"
            ),
            ActError::UserActive(m) => write!(f, "user is active: {m}"),
            ActError::Aborted(m) => write!(f, "aborted: {m}"),
            ActError::OutOfScope(m) => write!(f, "out of scope: {m}"),
            ActError::Blocked(m) => write!(f, "blocked: {m}"),
        }
    }
}

impl std::error::Error for ActError {}

/// Per-call knobs.
#[derive(Debug, Clone)]
pub struct ActOptions {
    /// Set only by the platform after the on-screen prompt was accepted; no CLI flag sets it.
    pub approved: bool,
    /// Simulated input only runs after this long without physical input.
    pub idle_ms: u64,
    /// How long to wait for that idle period before giving up.
    pub idle_wait_ms: u64,
    /// Skip UIA/window-message methods and go straight to simulated input (testing).
    pub force_simulated: bool,
    /// Skip UI Automation patterns (Value, Scroll) so the window-message fallbacks run (testing).
    pub skip_uia: bool,
    /// How long a simulated cursor move takes, in milliseconds (0 = jump). Real cursor only.
    pub pointer_ms: u64,
}

impl Default for ActOptions {
    fn default() -> Self {
        Self {
            approved: false,
            idle_ms: 1500,
            idle_wait_ms: 10_000,
            force_simulated: false,
            skip_uia: false,
            pointer_ms: 0,
        }
    }
}


// ===== crates/fathom-core/src/model.rs =====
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

// ===== crates/fathom-core/src/safety.rs =====
//! Process-wide safety state shared by every backend: the kill switch, the scope limit and
//! the approval gate. All of it lives here so no caller (CLI, model, a future MCP server)
//! has a way to switch it off: approvals can only come from a registered `Approver`, which
//! the tray app backs with an on-screen prompt.

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

static KILL: AtomicBool = AtomicBool::new(false);

/// Stop everything now: running actions abort, held keys are released, loops end.
pub fn request_kill() {
    KILL.store(true, Ordering::SeqCst);
}
/// Start fresh (called when a new task begins).
pub fn clear_kill() {
    KILL.store(false, Ordering::SeqCst);
}
pub fn is_killed() -> bool {
    KILL.load(Ordering::SeqCst)
}

/// Limit what Fathom may touch to one app and/or one display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    /// Process name (e.g. `notepad.exe`) or a title fragment.
    pub app: Option<String>,
    /// Monitor id or name as shown by `fathom monitors`.
    pub display: Option<String>,
}

static SCOPE: Mutex<Scope> = Mutex::new(Scope {
    app: None,
    display: None,
});

pub fn set_scope(s: Scope) {
    *SCOPE.lock().unwrap() = s;
}
pub fn scope() -> Scope {
    SCOPE.lock().unwrap().clone()
}

/// `Err(reason)` when a window (process, title, monitor) is outside the scope.
pub fn check_scope(process: &str, title: &str, monitor: Option<&str>) -> Result<(), String> {
    let s = scope();
    if let Some(app) = &s.app {
        let a = app.to_lowercase();
        let a = a.trim_end_matches(".exe");
        let p = process.to_lowercase();
        let p = p.trim_end_matches(".exe");
        if p != a && !title.to_lowercase().contains(a) {
            return Err(format!(
                "'{title}' ({process}) is outside the app limit '{app}'"
            ));
        }
    }
    if let Some(d) = &s.display
        && monitor.map(|m| m.eq_ignore_ascii_case(d)) != Some(true)
        && !monitor.is_some_and(|m| m.to_lowercase().contains(&d.to_lowercase()))
    {
        return Err(format!(
            "'{title}' is on {} which is outside the display limit '{d}'",
            monitor.unwrap_or("an unknown display")
        ));
    }
    Ok(())
}

/// Something that can ask the person at the keyboard. Implemented by the tray app only.
pub trait Approver: Send + Sync {
    fn approve(&self, what: &str) -> bool;
}

static APPROVER: OnceLock<Box<dyn Approver>> = OnceLock::new();

pub fn set_approver(a: Box<dyn Approver>) {
    let _ = APPROVER.set(a);
}

pub fn has_approver() -> bool {
    APPROVER.get().is_some()
}

/// `None` when nobody can be asked (plain CLI): the action must be refused.
pub fn ask_approval(what: &str) -> Option<bool> {
    APPROVER.get().map(|a| a.approve(what))
}


