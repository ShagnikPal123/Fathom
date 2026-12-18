// Adapted from lymvista/DeskDive acabc64, MIT, Copyright (c) 2026 DeskDive contributors
// (src/desktop/win32/gdi.rs, `PhysicalPixels`). Ported to windows-sys 0.101.

use std::io;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

/// While alive, the calling thread sees physical pixels on every monitor.
/// Never change the process DPI policy: other code may share the thread.
pub struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    pub fn enter() -> io::Result<Self> {
        // SAFETY: plain Win32 call with a constant context; returns the previous
        // context, which Drop restores.
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(previous))
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        // SAFETY: restores the context returned by `enter` on the same thread.
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}
