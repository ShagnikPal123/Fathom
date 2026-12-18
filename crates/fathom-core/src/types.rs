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
