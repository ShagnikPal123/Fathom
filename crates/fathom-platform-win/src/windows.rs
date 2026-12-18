use crate::monitors::bounds;
use fathom_core::{Bounds, MonitorInfo, WindowInfo};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, LPARAM, RECT},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        WS_EX_TOOLWINDOW,
    },
};

/// Does `w` match a user query? `0x1b2c` matches the window handle exactly; anything else is a
/// case-insensitive title substring.
pub(crate) fn matches_query(w: &WindowInfo, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    if let Some(hex) = q.strip_prefix("0x") {
        return u64::from_str_radix(hex, 16).is_ok_and(|id| id == w.id);
    }
    w.title.to_lowercase().contains(&q)
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> i32 {
    // SAFETY: EnumWindows is synchronous; `data` is our &mut Vec<HWND>.
    unsafe { &mut *(data as *mut Vec<HWND>) }.push(hwnd);
    1
}

fn title(hwnd: HWND) -> String {
    // SAFETY: buffer sized from GetWindowTextLengthW + 1; calls only read hwnd.
    unsafe {
        let n = GetWindowTextLengthW(hwnd);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

fn cloaked(hwnd: HWND) -> bool {
    let mut v: u32 = 0;
    // SAFETY: out-pointer to a live u32 of the size we pass.
    let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut v).cast(), 4) };
    hr >= 0 && v != 0
}

/// (process image file name, elevated). Elevated is inferred from a denied
/// token query, which is what a non-elevated caller gets for an admin process.
fn process_info(pid: u32) -> (String, bool) {
    // SAFETY: handles are closed before return; buffers are sized per the API contract.
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // Cannot even query limited info: protected/elevated system process.
            return (String::new(), GetLastError() == ERROR_ACCESS_DENIED);
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let name = if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit('\\').next().unwrap_or(&full).to_string()
        } else {
            String::new()
        };
        let mut tok: HANDLE = std::ptr::null_mut();
        let elevated = if OpenProcessToken(h, TOKEN_QUERY, &mut tok) == 0 {
            GetLastError() == ERROR_ACCESS_DENIED
        } else {
            let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                tok,
                TokenElevation,
                (&raw mut e).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            );
            CloseHandle(tok);
            ok != 0 && e.TokenIsElevated != 0
        };
        CloseHandle(h);
        (name, elevated)
    }
}

pub(crate) fn list(mons: &[MonitorInfo]) -> Vec<WindowInfo> {
    list_with(mons, false)
}

/// include_minimized also returns iconic windows (their bounds are off-screen).
pub(crate) fn list_with(mons: &[MonitorInfo], include_minimized: bool) -> Vec<WindowInfo> {
    let mut hs: Vec<HWND> = Vec::new();
    // SAFETY: callback only pushes into `hs`.
    unsafe { EnumWindows(Some(collect), (&raw mut hs) as LPARAM) };
    // SAFETY: simple query.
    let fg = unsafe { GetForegroundWindow() };
    let mut out = Vec::new();
    for hwnd in hs {
        // SAFETY: queries on a handle that may die concurrently; failures are handled.
        unsafe {
            if IsWindowVisible(hwnd) == 0 || (!include_minimized && IsIconic(hwnd) != 0) {
                continue;
            }
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 && hwnd != fg {
                continue;
            }
        }
        if cloaked(hwnd) {
            continue;
        }
        let t = title(hwnd);
        if t.is_empty() {
            continue;
        }
        let mut r = RECT::default();
        // SAFETY: out-pointer to live local.
        if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
            continue;
        }
        let b = bounds(r);
        if b.width == 0 || b.height == 0 {
            continue;
        }
        let mut pid = 0u32;
        // SAFETY: out-pointer to live local.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let (process_name, elevated) = process_info(pid);
        out.push(WindowInfo {
            id: hwnd as usize as u64,
            title: t,
            process_name,
            pid,
            bounds: b,
            monitor_id: best_monitor(mons, &b),
            focused: hwnd == fg,
            elevated,
        });
    }
    out
}

/// Monitor with the largest overlap with `b`.
fn best_monitor(mons: &[MonitorInfo], b: &Bounds) -> Option<String> {
    mons.iter()
        .map(|m| (m.bounds.overlap_area(b), &m.id))
        .filter(|(a, _)| *a > 0)
        .max_by_key(|(a, _)| *a)
        .map(|(_, id)| id.clone())
}
