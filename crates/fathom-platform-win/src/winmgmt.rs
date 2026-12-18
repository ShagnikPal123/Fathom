//! Window management: focus, move/snap, minimize/maximize/restore/close.
//! New code (DeskDive has none of this).

use fathom_core::{Bounds, Side, WindowInfo, WindowOp, snap_bounds};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Threading::AttachThreadInput;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SWP_NOACTIVATE,
        SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow, WM_CLOSE,
    },
};

pub(crate) fn hwnd_of(w: &WindowInfo) -> HWND {
    w.id as usize as HWND
}

/// Bring a window to the foreground even though we are a background process:
/// attach to the current foreground thread's input queue for the call.
pub(crate) fn force_foreground(hwnd: HWND) -> bool {
    // SAFETY: thread/window queries and a temporary input attach that is always detached.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let fg_thread = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let attached =
            fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0;
        BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd) != 0;
        if attached {
            AttachThreadInput(me, fg_thread, 0);
        }
        ok && GetForegroundWindow() == hwnd
    }
}

/// Visible-frame bounds (without the invisible resize border Windows 10/11 adds).
pub(crate) fn frame_bounds(hwnd: HWND) -> Option<Bounds> {
    let mut r = RECT::default();
    // SAFETY: out-pointer to a live RECT of the size we pass.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
    };
    (hr >= 0).then(|| crate::monitors::bounds(r))
}

fn window_rect(hwnd: HWND) -> Option<Bounds> {
    let mut r = RECT::default();
    // SAFETY: out-pointer to a live RECT.
    (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then(|| crate::monitors::bounds(r))
}

/// Move so the VISIBLE frame is exactly `target`. SetWindowPos positions the outer rect, which
/// includes an invisible border, so the border widths are measured and compensated.
fn place(hwnd: HWND, target: Bounds) {
    let apply = || {
        let (Some(outer), Some(vis)) = (window_rect(hwnd), frame_bounds(hwnd)) else {
            return;
        };
        let left = vis.x - outer.x;
        let top = vis.y - outer.y;
        let right = outer.right() - vis.right();
        let bottom = outer.bottom() - vis.bottom();
        // SAFETY: plain window positioning call.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                target.x - left,
                target.y - top,
                (target.width as i32 + left + right).max(1),
                (target.height as i32 + top + bottom).max(1),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    };
    // Moving across monitors with different DPI makes Windows rescale after the first move,
    // so apply twice.
    apply();
    apply();
}

pub(crate) struct Moved {
    pub target: Bounds,
    pub actual: Bounds,
    pub ok: bool,
}

pub(crate) fn move_window(w: &WindowInfo, area: Bounds, side: Side) -> Result<Moved, String> {
    let hwnd = hwnd_of(w);
    // SAFETY: handle queries/ShowWindow on a window we just found.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("window no longer exists".into());
        }
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
    }
    let target = snap_bounds(&area, side);
    place(hwnd, target);
    std::thread::sleep(Duration::from_millis(30));
    let actual = frame_bounds(hwnd).ok_or("cannot read window frame")?;
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    let ok = near(actual.x, target.x)
        && near(actual.y, target.y)
        && near(actual.width as i32, target.width as i32)
        && near(actual.height as i32, target.height as i32);
    Ok(Moved { target, actual, ok })
}

/// Apply a window operation. Returns whether the post-condition was observed.
pub(crate) fn window_op(w: &WindowInfo, op: WindowOp) -> bool {
    let hwnd = hwnd_of(w);
    // SAFETY: ShowWindow/PostMessage on a window handle; failures are reflected in the checks.
    unsafe {
        match op {
            WindowOp::Minimize => {
                ShowWindow(hwnd, SW_MINIMIZE);
                IsIconic(hwnd) != 0
            }
            WindowOp::Maximize => {
                ShowWindow(hwnd, SW_MAXIMIZE);
                IsZoomed(hwnd) != 0
            }
            WindowOp::Restore => {
                ShowWindow(hwnd, SW_RESTORE);
                IsIconic(hwnd) == 0 && IsZoomed(hwnd) == 0
            }
            WindowOp::Close => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                let end = Instant::now() + Duration::from_millis(1500);
                while Instant::now() < end {
                    if IsWindow(hwnd) == 0 {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                IsWindow(hwnd) == 0
            }
        }
    }
}
