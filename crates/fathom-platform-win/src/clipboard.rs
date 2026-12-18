//! Text clipboard access for paste. New code.

use std::{ptr::null_mut, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::GlobalFree,
    System::{
        DataExchange::{
            CloseClipboard, CountClipboardFormats, EmptyClipboard, GetClipboardData,
            IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
};

/// CF_UNICODETEXT
const CF_UNICODETEXT: u32 = 13;

/// The clipboard is shared and other programs hold it briefly, so retry a few times.
fn open() -> Result<(), String> {
    for _ in 0..20 {
        // SAFETY: null owner window is allowed; paired with CloseClipboard by callers.
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(15));
    }
    Err("the clipboard is locked by another program".into())
}

pub(crate) struct Saved {
    pub text: Option<String>,
    /// The clipboard held something that is not text (image, files...). It cannot be restored.
    pub had_other: bool,
}

pub(crate) fn save() -> Result<Saved, String> {
    open()?;
    // SAFETY: clipboard is open for the whole block; the locked pointer is read within the
    // allocation (NUL-terminated UTF-16 as CF_UNICODETEXT guarantees) and unlocked after.
    let saved = unsafe {
        let total = CountClipboardFormats();
        let has_text = IsClipboardFormatAvailable(CF_UNICODETEXT) != 0;
        let text = if has_text {
            let h = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                None
            } else {
                let p = GlobalLock(h) as *const u16;
                if p.is_null() {
                    None
                } else {
                    let mut len = 0usize;
                    while *p.add(len) != 0 {
                        len += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    GlobalUnlock(h);
                    Some(s)
                }
            }
        } else {
            None
        };
        Saved {
            had_other: total > 0 && text.is_none(),
            text,
        }
    };
    // SAFETY: matches the successful OpenClipboard above.
    unsafe { CloseClipboard() };
    Ok(saved)
}

pub(crate) fn set_text(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let bytes = wide.len() * 2;
    open()?;
    // SAFETY: allocate a movable block, copy the UTF-16 text in, hand ownership to the
    // clipboard on success, free it on failure. Clipboard is closed on every path.
    let result = unsafe {
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h.is_null() {
            Err("out of memory".to_string())
        } else {
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                GlobalFree(h);
                Err("cannot lock clipboard memory".to_string())
            } else {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                if SetClipboardData(CF_UNICODETEXT, h).is_null() {
                    GlobalFree(h);
                    Err("SetClipboardData failed".to_string())
                } else {
                    Ok(())
                }
            }
        }
    };
    // SAFETY: matches the successful OpenClipboard above.
    unsafe { CloseClipboard() };
    result
}
