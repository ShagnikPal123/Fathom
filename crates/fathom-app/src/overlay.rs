//! Draws annotations (ring, arrow, label), teach-me hints and the agent cursor.
//!
//! Every shape is a click-through, topmost, per-pixel-alpha window excluded from screen
//! capture, so it never steals input and never shows up in Fathom's own screenshots. One
//! thread owns all of the windows (and its own message pump); `fathom_core::annotate` just
//! sends it a message, so any thread (agent loop, MCP server, CLI) can draw.

use crate::shapes::{cursor_sprite, draw};
use crate::tray::{create, present, register_class, work_area};
use fathom_core::{Annotation, Shape};
use std::{
    ptr::null_mut,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::*,
};

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: forwards every message untouched to the default handler.
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

/// Start the overlay thread and register it as the core's drawing sink.
pub fn install() {
    let (tx, rx) = mpsc::channel::<Annotation>();
    let tx = std::sync::Mutex::new(tx);
    fathom_core::set_overlay_sink(move |a| {
        if let Ok(t) = tx.lock() {
            let _ = t.send(a);
        }
    });
    std::thread::Builder::new()
        .name("fathom-overlay".into())
        .spawn(move || run(rx))
        .ok();
}

struct Item {
    hwnd: HWND,
    until: Instant,
}

struct Cursor {
    hwnd: HWND,
    pos: (f32, f32),
    target: (f32, f32),
    shown_until: Instant,
    visible: bool,
}

fn make_window(w: i32, h: i32) -> HWND {
    let ex =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
    let hwnd = create(ex, "FathomOverlay", WS_POPUP, 0, 0, w, h);
    if !hwnd.is_null() && std::env::var_os("FATHOM_SHOW_IN_CAPTURE").is_none() {
        // SAFETY: affinity flag on a window created by this thread.
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
    }
    hwnd
}

fn run(rx: mpsc::Receiver<Annotation>) {
    register_class("FathomOverlay", Some(proc_), null_mut(), false);
    let mut items: Vec<Item> = Vec::new();
    let mut cur = Cursor {
        hwnd: null_mut(),
        pos: (0.0, 0.0),
        target: (0.0, 0.0),
        shown_until: Instant::now(),
        visible: false,
    };
    loop {
        let wait = if cur.visible {
            Duration::from_millis(12)
        } else {
            Duration::from_millis(100)
        };
        match rx.recv_timeout(wait) {
            Ok(a) => {
                handle(a, &mut items, &mut cur);
                while let Ok(a) = rx.try_recv() {
                    handle(a, &mut items, &mut cur);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        pump();
        let now = Instant::now();
        items.retain(|i| {
            if now >= i.until {
                // SAFETY: window created by this thread.
                unsafe { DestroyWindow(i.hwnd) };
                false
            } else {
                true
            }
        });
        tick_cursor(&mut cur);
    }
}

fn pump() {
    // SAFETY: standard non-blocking message pump for this thread's windows.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn handle(a: Annotation, items: &mut Vec<Item>, cur: &mut Cursor) {
    let scale = point_scale();
    match a.shape {
        Shape::Cursor => {
            cur.target = (a.x as f32, a.y as f32);
            if !cur.visible {
                cur.pos = cur.target;
            }
            cur.visible = true;
            cur.shown_until = Instant::now() + Duration::from_millis(a.ms.max(400));
            if cur.hwnd.is_null() {
                cur.hwnd = make_window(48, 48);
            }
        }
        _ => {
            if let Some((g, x, y)) = draw(&a, scale) {
                let hwnd = make_window(g.pm.width() as i32, g.pm.height() as i32);
                if !hwnd.is_null() {
                    present(hwnd, &g, x, y, true, false);
                    items.push(Item {
                        hwnd,
                        until: Instant::now() + Duration::from_millis(a.ms.max(500)),
                    });
                }
            }
        }
    }
}

fn point_scale() -> f32 {
    work_area(true).1.max(1.0)
}

fn tick_cursor(c: &mut Cursor) {
    if !c.visible || c.hwnd.is_null() {
        return;
    }
    let now = Instant::now();
    if now >= c.shown_until && (c.pos.0 - c.target.0).abs() < 1.0 {
        // SAFETY: hide a window created by this thread.
        unsafe { ShowWindow(c.hwnd, SW_HIDE) };
        c.visible = false;
        return;
    }
    // Ease toward the target: quick at first, settling softly.
    c.pos.0 += (c.target.0 - c.pos.0) * 0.28;
    c.pos.1 += (c.target.1 - c.pos.1) * 0.28;
    if (c.pos.0 - c.target.0).abs() < 0.5 && (c.pos.1 - c.target.1).abs() < 0.5 {
        c.pos = c.target;
    }
    let scale = point_scale();
    let g = cursor_sprite(scale);
    let (x, y) = (
        c.pos.0 as i32 - (4.0 * scale) as i32,
        c.pos.1 as i32 - (4.0 * scale) as i32,
    );
    present(c.hwnd, &g, x, y, true, false);
}
