// Adapted from lymvista/DeskDive acabc64, MIT, Copyright (c) 2026 DeskDive contributors
// (src/desktop/win32.rs: `collect_monitor`, `monitor_info`, `rect`). Ported to
// windows-sys 0.101 and fathom-core types; ids and relative positions are new.

use fathom_core::{Bounds, MonitorInfo, relative_position};
use std::{io, ptr::null, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{LPARAM, RECT},
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::MONITORINFOF_PRIMARY,
    },
};

pub(crate) fn bounds(r: RECT) -> Bounds {
    Bounds {
        x: r.left,
        y: r.top,
        width: r.right.abs_diff(r.left),
        height: r.bottom.abs_diff(r.top),
    }
}

unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
    // SAFETY: EnumDisplayMonitors calls this synchronously and `data` is the
    // &mut Vec<HMONITOR> we passed.
    unsafe { &mut *(data as *mut Vec<HMONITOR>) }.push(m);
    1
}

/// Raw monitor handles with their info, sorted by device name.
pub(crate) fn handles() -> io::Result<Vec<(HMONITOR, MonitorInfo)>> {
    let mut hs: Vec<HMONITOR> = Vec::new();
    // SAFETY: callback only pushes into `hs`, which outlives the call.
    let ok =
        unsafe { EnumDisplayMonitors(null_mut(), null(), Some(collect), (&raw mut hs) as LPARAM) };
    if ok == 0 || hs.is_empty() {
        return Err(io::Error::other(format!(
            "EnumDisplayMonitors: {}",
            io::Error::last_os_error()
        )));
    }
    let mut out = Vec::new();
    for h in hs {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: cbSize is set for the EX struct; pointer is to a live local.
        if unsafe { GetMonitorInfoW(h, (&raw mut info).cast()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        // SAFETY: out-pointers to live locals.
        let hr = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
        let dpi = if hr < 0 || dx == 0 { 96 } else { dx };
        let name =
            String::from_utf16_lossy(info.szDevice.split(|&c| c == 0).next().unwrap_or_default());
        out.push((
            h,
            MonitorInfo {
                id: String::new(),
                name,
                bounds: bounds(info.monitorInfo.rcMonitor),
                work: bounds(info.monitorInfo.rcWork),
                dpi_scale: f64::from(dpi) / 96.0,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                position: fathom_core::RelativePosition::Primary,
            },
        ));
    }
    out.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let primary = out
        .iter()
        .find(|m| m.1.primary)
        .map(|m| m.1.bounds)
        .unwrap_or_default();
    for (i, (_, m)) in out.iter_mut().enumerate() {
        m.id = (i + 1).to_string();
        m.position = relative_position(&primary, &m.bounds, m.primary);
    }
    Ok(out)
}

pub(crate) fn list() -> io::Result<Vec<MonitorInfo>> {
    Ok(handles()?.into_iter().map(|(_, m)| m).collect())
}
