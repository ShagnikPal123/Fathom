//! On-screen annotations, the drawn agent cursor and teach-me mode.
//!
//! The core only describes *what* to draw. A backend (the tray app on Windows) registers a
//! sink with [`set_overlay_sink`] and draws it in click-through windows that are excluded from
//! screen capture. With no sink registered (CLI without a tray, tests) everything is a no-op.

use serde::{Deserialize, Serialize};
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// A ring around a point or element.
    #[default]
    Circle,
    /// An arrow from one place to another.
    Arrow,
    /// A text bubble.
    Label,
    /// The drawn agent cursor gliding to a point (no real input).
    Cursor,
}

/// One thing to draw. Coordinates are physical screen pixels.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Annotation {
    pub shape: Shape,
    pub x: i32,
    pub y: i32,
    /// Arrow end point.
    pub x2: i32,
    pub y2: i32,
    /// Ring radius for circles (0 = default).
    pub radius: i32,
    pub label: String,
    /// How long it stays (ms). Cursor annotations use it as the linger time.
    pub ms: u64,
}

pub const DEFAULT_MS: u64 = 4000;

type Sink = Box<dyn Fn(Annotation) + Send + Sync>;
static SINK: OnceLock<Sink> = OnceLock::new();
static TEACH: AtomicBool = AtomicBool::new(false);
static CURSOR: AtomicBool = AtomicBool::new(true);

/// Register the drawing backend (first call wins).
pub fn set_overlay_sink(f: impl Fn(Annotation) + Send + Sync + 'static) {
    let _ = SINK.set(Box::new(f));
}
pub fn has_overlay() -> bool {
    SINK.get().is_some()
}
/// Draw `a` if a backend is registered. Returns whether anything was drawn.
pub fn annotate(a: Annotation) -> bool {
    match SINK.get() {
        Some(s) => {
            s(a);
            true
        }
        None => false,
    }
}
/// Glide the drawn agent cursor to a point (so the user can see where Fathom is working).
pub fn cursor_to(x: i32, y: i32) {
    if CURSOR.load(Ordering::Relaxed) {
        annotate(Annotation {
            shape: Shape::Cursor,
            x,
            y,
            x2: 0,
            y2: 0,
            radius: 0,
            label: String::new(),
            ms: 1500,
        });
    }
}
pub fn set_agent_cursor(on: bool) {
    CURSOR.store(on, Ordering::Relaxed);
}

/// Teach-me mode: Fathom points at what to click or type instead of doing it.
pub fn set_teach(on: bool) {
    TEACH.store(on, Ordering::SeqCst);
}
pub fn is_teach() -> bool {
    TEACH.load(Ordering::SeqCst)
}

/// What a teach-me hint says for an action on an element called `name`.
pub fn teach_text(verb: &str, name: &str, text: Option<&str>) -> String {
    let n = if name.trim().is_empty() {
        "this"
    } else {
        name.trim()
    };
    match (verb, text) {
        ("type" | "set_value" | "paste", Some(t)) => {
            let t: String = t.chars().take(40).collect();
            format!("Type \"{t}\" in {n}")
        }
        ("toggle", _) => format!("Switch {n}"),
        ("select", _) => format!("Select {n}"),
        ("scroll" | "scroll_into_view", _) => format!("Scroll to {n}"),
        _ => format!("Click {n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teach_text_reads_naturally() {
        assert_eq!(teach_text("invoke", "Save", None), "Click Save");
        assert_eq!(
            teach_text("type", "Search", Some("hello")),
            "Type \"hello\" in Search"
        );
        assert_eq!(teach_text("invoke", " ", None), "Click this");
    }

    #[test]
    fn no_sink_is_a_noop() {
        // No backend is registered in unit tests.
        if !has_overlay() {
            assert!(!annotate(Annotation {
                shape: Shape::Circle,
                x: 1,
                y: 2,
                x2: 0,
                y2: 0,
                radius: 0,
                label: String::new(),
                ms: 10
            }));
        }
    }

    #[test]
    fn teach_flag_roundtrip() {
        set_teach(true);
        assert!(is_teach());
        set_teach(false);
        assert!(!is_teach());
    }
}
