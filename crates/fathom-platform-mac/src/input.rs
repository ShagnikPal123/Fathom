//! Synthetic input via CGEvent. This is tier 3/4 in PLAN.md section 11: used only when no
//! accessibility action exists. Key/type/scroll can be posted straight to a pid (no cursor
//! movement). Clicks and drags need the real cursor, so they run only when the user has
//! been idle, restore the cursor afterwards and abort the moment the user touches input.

use crate::{keymap, types::*};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventType, CGMouseButton, CGScrollEventUnit, CGWarpMouseCursorPosition,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Stamped on every event we post ("FATH") so our events are recognisable in a tap.
const MARKER: i64 = 0x4641_5448;
const IDLE_REQUIRED: f64 = 0.6;
const INTERRUPT_BELOW: f64 = 0.08;

pub struct Input {
    held_mods: Mutex<Vec<u16>>,
    mouse_down: AtomicBool,
    stop: AtomicBool,
}

fn source() -> Option<objc2_core_foundation::CFRetained<CGEventSource>> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
}

fn post(ev: &CGEvent, pid: Option<i32>) {
    CGEvent::set_integer_value_field(Some(ev), CGEventField::EventSourceUserData, MARKER);
    match pid {
        Some(p) => CGEvent::post_to_pid(p, Some(ev)),
        None => CGEvent::post(CGEventTapLocation::SessionEventTap, Some(ev)),
    }
}

/// Seconds since the last *hardware* input of any kind (events we post at the session tap
/// do not update the HID system state counters).
pub fn idle_seconds() -> f64 {
    [
        CGEventType::MouseMoved,
        CGEventType::LeftMouseDown,
        CGEventType::KeyDown,
        CGEventType::ScrollWheel,
    ]
    .into_iter()
    .map(|t| CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::HIDSystemState, t))
    .fold(f64::MAX, f64::min)
}

fn cursor() -> CGPoint {
    CGEvent::new(None)
        .map(|e| CGEvent::location(Some(&e)))
        .unwrap_or(CGPoint { x: 0.0, y: 0.0 })
}

impl Input {
    pub fn new() -> Self {
        Self {
            held_mods: Mutex::new(vec![]),
            mouse_down: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        }
    }

    pub fn key_chord(&self, chord: &[String], pid: Option<i32>) -> Result<()> {
        let (flags, mods, key) = keymap::parse_chord(chord).map_err(Error::Unsupported)?;
        let src = source();
        let flags = CGEventFlags(flags);
        for &m in &mods {
            self.held_mods.lock().unwrap().push(m);
            let ev = CGEvent::new_keyboard_event(src.as_deref(), m, true).ok_or_else(null_ev)?;
            CGEvent::set_flags(Some(&ev), flags);
            post(&ev, pid);
        }
        for down in [true, false] {
            let ev = CGEvent::new_keyboard_event(src.as_deref(), key, down).ok_or_else(null_ev)?;
            CGEvent::set_flags(Some(&ev), flags);
            post(&ev, pid);
        }
        for &m in mods.iter().rev() {
            let ev = CGEvent::new_keyboard_event(src.as_deref(), m, false).ok_or_else(null_ev)?;
            CGEvent::set_flags(Some(&ev), CGEventFlags(0));
            post(&ev, pid);
            self.held_mods.lock().unwrap().retain(|&x| x != m);
        }
        Ok(())
    }

    /// Types Unicode text, 16 UTF-16 units per event, bypassing the keyboard layout.
    pub fn type_text(&self, text: &str, pid: Option<i32>) -> Result<()> {
        let src = source();
        let units: Vec<u16> = text.encode_utf16().collect();
        for chunk in units.chunks(16) {
            for down in [true, false] {
                let ev =
                    CGEvent::new_keyboard_event(src.as_deref(), 0, down).ok_or_else(null_ev)?;
                // SAFETY: `chunk` is a valid buffer of `chunk.len()` UTF-16 units.
                unsafe {
                    CGEvent::keyboard_set_unicode_string(
                        Some(&ev),
                        chunk.len() as _,
                        chunk.as_ptr(),
                    )
                };
                post(&ev, pid);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    pub fn scroll(&self, dx: i32, dy: i32, pid: Option<i32>) -> Result<()> {
        let ev = CGEvent::new_scroll_wheel_event2(
            source().as_deref(),
            CGScrollEventUnit::Pixel,
            2,
            dy,
            dx,
            0,
        )
        .ok_or_else(null_ev)?;
        post(&ev, pid);
        Ok(())
    }

    fn require_idle(&self) -> Result<()> {
        if idle_seconds() < IDLE_REQUIRED {
            return Err(Error::UserBusy);
        }
        Ok(())
    }

    fn guard(&self) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) || idle_seconds() < INTERRUPT_BELOW {
            self.release();
            return Err(Error::UserInterrupted);
        }
        Ok(())
    }

    fn mouse(&self, ty: CGEventType, p: CGPoint) -> Result<()> {
        let ev = CGEvent::new_mouse_event(source().as_deref(), ty, p, CGMouseButton::Left)
            .ok_or_else(null_ev)?;
        post(&ev, None);
        Ok(())
    }

    pub fn click(&self, x: f64, y: f64) -> Result<()> {
        self.drag((x, y), (x, y))
    }

    /// Press at `from`, drag in ~12 steps, release at `to`. Cursor and button state restored on every path.
    pub fn drag(&self, from: (f64, f64), to: (f64, f64)) -> Result<()> {
        self.require_idle()?;
        self.stop.store(false, Ordering::SeqCst);
        let saved = cursor();
        let result = (|| {
            let p0 = CGPoint {
                x: from.0,
                y: from.1,
            };
            CGWarpMouseCursorPosition(p0);
            self.mouse(CGEventType::LeftMouseDown, p0)?;
            self.mouse_down.store(true, Ordering::SeqCst);
            if from != to {
                for i in 1..=12 {
                    self.guard()?;
                    let t = i as f64 / 12.0;
                    let p = CGPoint {
                        x: from.0 + (to.0 - from.0) * t,
                        y: from.1 + (to.1 - from.1) * t,
                    };
                    self.mouse(CGEventType::LeftMouseDragged, p)?;
                    std::thread::sleep(Duration::from_millis(16));
                }
            }
            let p1 = CGPoint { x: to.0, y: to.1 };
            self.mouse(CGEventType::LeftMouseUp, p1)?;
            self.mouse_down.store(false, Ordering::SeqCst);
            Ok(())
        })();
        if result.is_err() {
            self.release();
        }
        CGWarpMouseCursorPosition(saved);
        result
    }

    /// Kill-switch path: lift every key and button we might be holding. Idempotent.
    pub fn release(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if self.mouse_down.swap(false, Ordering::SeqCst) {
            let _ = self.mouse(CGEventType::LeftMouseUp, cursor());
        }
        let mods: Vec<u16> = std::mem::take(&mut *self.held_mods.lock().unwrap());
        let src = source();
        for m in mods {
            if let Some(ev) = CGEvent::new_keyboard_event(src.as_deref(), m, false) {
                CGEvent::set_flags(Some(&ev), CGEventFlags(0));
                post(&ev, None);
            }
        }
    }
}

fn null_ev() -> Error {
    Error::Os("CGEvent creation returned null".into())
}
