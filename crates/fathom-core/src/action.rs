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
    /// Draw a ring, arrow or label on screen (no input is sent). With no overlay running
    /// it is a no-op that says so.
    Annotate {
        #[serde(default)]
        shape: crate::Shape,
        at: Place,
        /// End point for arrows.
        #[serde(default)]
        to: Option<Place>,
        #[serde(default)]
        label: Option<String>,
        /// How long it stays on screen (default 4000).
        #[serde(default)]
        ms: Option<u64>,
    },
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
            Action::Annotate { at, to, .. } => {
                matches!(at, Place::Element(_)) || matches!(to, Some(Place::Element(_)))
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
            Action::Annotate { .. } => "annotate",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_parse() {
        assert_eq!(Target::parse("14"), Target::Ref(14));
        assert_eq!(Target::parse("OK"), Target::Name("OK".into()));
    }

    #[test]
    fn json_roundtrip_and_defaults() {
        let a: Action = serde_json::from_str(r#"{"action":"toggle","target":7}"#).unwrap();
        assert_eq!(
            a,
            Action::Toggle {
                target: Target::Ref(7)
            }
        );
        let a: Action =
            serde_json::from_str(r#"{"action":"toggle","target":"Word wrap"}"#).unwrap();
        assert_eq!(
            a,
            Action::Toggle {
                target: Target::Name("Word wrap".into())
            }
        );
        let a: Action = serde_json::from_str(r#"{"action":"scroll"}"#).unwrap();
        assert_eq!(
            a,
            Action::Scroll {
                target: None,
                direction: Direction::Down,
                pages: 1.0
            }
        );
        let a: Action = serde_json::from_str(
            r#"{"action":"window_move","title":"Notepad","monitor":"second screen","side":"left"}"#,
        )
        .unwrap();
        assert!(matches!(
            a,
            Action::WindowMove {
                side: Side::Left,
                ..
            }
        ));
        assert!(serde_json::from_str::<Action>(r#"{"action":"nope"}"#).is_err());
    }

    #[test]
    fn click_drag_hold_json() {
        let a: Action =
            serde_json::from_str(r#"{"action":"click","x":5,"y":6,"button":"right","count":2}"#)
                .unwrap();
        assert!(matches!(
            a,
            Action::Click {
                button: MouseButton::Right,
                count: 2,
                ..
            }
        ));
        let a: Action =
            serde_json::from_str(r#"{"action":"drag","from":{"x":1,"y":2},"to":"Recycle Bin"}"#)
                .unwrap();
        assert_eq!(
            a,
            Action::Drag {
                from: Place::Point { x: 1, y: 2 },
                to: Place::Element(Target::Name("Recycle Bin".into())),
                button: MouseButton::Left
            }
        );
        assert!(a.uses_elements());
        let a: Action = serde_json::from_str(r#"{"action":"hold","key":"shift"}"#).unwrap();
        assert_eq!(a.verb(), "hold");
        let a: Action = serde_json::from_str(r#"{"action":"paste","text":"hi"}"#).unwrap();
        assert!(a.uses_elements());
    }

    #[test]
    fn element_use() {
        assert!(
            Action::Toggle {
                target: Target::Ref(1)
            }
            .uses_elements()
        );
        assert!(!Action::FocusWindow { title: "x".into() }.uses_elements());
        assert!(
            !Action::Click {
                target: None,
                x: Some(1),
                y: Some(2),
                button: MouseButton::Left,
                count: 1
            }
            .uses_elements()
        );
    }
}
