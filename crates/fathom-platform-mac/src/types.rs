//! Local mirror of the `fathom-core` platform types from PLAN.md section 6.
//!
//! The core crate (M1-M4) lives on the Windows PC and was not available when this
//! crate was written. Everything here is plain data with no OS calls; when core
//! lands, replace this module with `pub use fathom_core::platform::*` and fix the
//! few field-name differences in `lib.rs`. Nothing else in the crate depends on it.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
impl Rect {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

#[derive(Debug, Clone)]
pub struct Monitor {
    pub id: u32,
    /// Global coordinates, points, origin top-left of the primary display (CoreGraphics space).
    pub bounds: Rect,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub ref_id: u32,
    pub pid: i32,
    pub app: String,
    pub title: String,
    pub bounds: Rect,
    pub focused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Invoke,
    Value,
    Toggle,
    ScrollIntoView,
}

#[derive(Debug, Clone)]
pub struct UiNode {
    pub ref_id: u32,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub bounds: Option<Rect>,
    pub enabled: bool,
    /// True for AXSecureTextField. Fathom never reads or writes these.
    pub secure: bool,
    pub patterns: Vec<Pattern>,
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObservationId(pub u64);

#[derive(Debug, Clone, Default)]
pub struct ObserveRequest {
    /// Restrict to one app (pid). `None` = frontmost app.
    pub pid: Option<i32>,
    pub screenshot: bool,
    pub max_nodes: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// BGRA, row-major, tightly packed.
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Observation {
    pub id: ObservationId,
    pub monitors: Vec<Monitor>,
    pub windows: Vec<WindowInfo>,
    pub tree: Vec<UiNode>,
    pub screenshot: Option<Image>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub enum Action {
    Invoke {
        target: u32,
    },
    SetValue {
        target: u32,
        text: String,
    },
    Toggle {
        target: u32,
    },
    ScrollIntoView {
        target: u32,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    FocusWindow {
        window: u32,
    },
    MoveWindow {
        window: u32,
        bounds: Rect,
    },
    /// Chord such as `["cmd","shift","4"]`.
    Key {
        chord: Vec<String>,
    },
    Type {
        text: String,
    },
    Click {
        x: f64,
        y: f64,
    },
    Drag {
        from: (f64, f64),
        to: (f64, f64),
    },
    Wait {
        ms: u64,
    },
}

/// Which tier actually performed the action (PLAN.md section 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// AXUIElement action or attribute. Does not move the cursor or steal focus.
    Accessibility,
    /// CGEvent posted straight to a process. No cursor movement.
    PidEvent,
    /// CGEvent into the session. Moves the real cursor / needs focus.
    SimulatedInput,
    /// Nothing to do (Wait).
    None,
}

#[derive(Debug, Clone)]
pub struct ActResult {
    pub method: Method,
    pub verified: bool,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct Capabilities {
    pub accessibility_trusted: bool,
    pub screen_recording: bool,
    pub background_input: bool,
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub enum Error {
    /// System Settings > Privacy & Security > Accessibility is not granted.
    AccessibilityNotTrusted,
    /// System Settings > Privacy & Security > Screen & System Audio Recording is not granted.
    ScreenRecordingDenied,
    StaleObservation,
    UnknownTarget(u32),
    /// The element or action is not supported (for example no AXPress on a custom view).
    Unsupported(String),
    /// Secure text field: refused on purpose.
    SecureField,
    /// The user touched the mouse/keyboard while a simulated-input action ran.
    UserInterrupted,
    /// Simulated input was needed but the user was not idle.
    UserBusy,
    Os(String),
    NotMacos,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Error::*;
        match self {
            AccessibilityNotTrusted => write!(f, "Accessibility permission not granted"),
            ScreenRecordingDenied => write!(f, "Screen Recording permission not granted"),
            StaleObservation => write!(f, "observation is stale; observe again"),
            UnknownTarget(id) => write!(f, "no element with ref_id {id} in this observation"),
            Unsupported(s) => write!(f, "unsupported: {s}"),
            SecureField => write!(f, "refused: secure text field"),
            UserInterrupted => write!(f, "stopped: user input detected"),
            UserBusy => write!(f, "user is active; simulated input deferred"),
            Os(s) => write!(f, "os error: {s}"),
            NotMacos => write!(f, "fathom-platform-mac only works on macOS"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

/// Same shape as `fathom_core::Platform` in PLAN.md section 6.
pub trait Platform: Send + Sync {
    fn observe(&self, req: ObserveRequest) -> Result<Observation>;
    fn act(&self, obs: ObservationId, action: Action) -> Result<ActResult>;
    fn release_all(&self);
    fn capabilities(&self) -> Capabilities;
}
