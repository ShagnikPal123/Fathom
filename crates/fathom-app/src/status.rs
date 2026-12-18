//! What Fathom is doing right now, for the status pill. Written by the worker thread and the
//! agent loop, read by the tray's UI thread.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Listening,
    Working,
    Approval,
    Done,
    Stopped,
    Error,
}

static STATE: Mutex<(Phase, String)> = Mutex::new((Phase::Idle, String::new()));
/// Window the UI thread should be told to repaint (set by the tray).
static NOTIFY_HWND: AtomicUsize = AtomicUsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);

pub const WM_STATUS: u32 = 0x8000 + 2; // WM_APP + 2

pub fn attach(hwnd: usize) {
    NOTIFY_HWND.store(hwnd, Ordering::SeqCst);
}

pub fn set(phase: Phase, text: impl Into<String>) {
    *STATE.lock().unwrap() = (phase, text.into());
    RUNNING.store(
        matches!(phase, Phase::Working | Phase::Approval),
        Ordering::SeqCst,
    );
    #[cfg(windows)]
    {
        let h = NOTIFY_HWND.load(Ordering::SeqCst);
        if h != 0 {
            // SAFETY: posting a plain message to a window owned by the tray's UI thread.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, WM_STATUS, 0, 0);
            }
        }
    }
}

pub fn get() -> (Phase, String) {
    STATE.lock().unwrap().clone()
}

/// A task is running or waiting on an approval (what Esc-twice and Stop act on).
pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Short text for a step, shown on the pill while working.
#[allow(dead_code)] // reserved for the agent loop to report steps
pub fn step(text: &str) {
    if is_running() {
        let (p, _) = get();
        set(p, text.to_string());
    }
}
