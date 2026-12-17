// Parts adapted from lymvista/DeskDive acabc64, MIT, Copyright (c) 2026 DeskDive contributors
// (src/desktop/win32/input.rs: the dwExtraInfo marker, `absolute`, `virtual_key`, the Unicode
// key pairs, and the low-level hook idea). Ported to windows-sys 0.101. The idle wait, cursor and
// foreground restore, and the abort-on-physical-input session are new.
//
//! Simulated input: the LAST method Fathom uses. It only runs after the user has been idle,
//! restores the cursor and foreground window afterwards, and stops the moment physical input
//! arrives.

use crate::winmgmt::force_foreground;
use fathom_core::{ActError, ActOptions, Bounds};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, POINT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount,
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{
            CallNextHookEx, GetCursorPos, GetForegroundWindow, GetMessageW, HC_ACTION, HHOOK,
            IsWindow, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
            PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
            WH_MOUSE_LL, WHEEL_DELTA, WM_QUIT,
        },
    },
};

/// Tags every event Fathom injects ("FTHM") so its own hooks can tell it from the user.
const MARKER: usize = 0x4654_484D;

/// Set by the hooks when a real (non-injected) event arrives.
static PHYSICAL: AtomicBool = AtomicBool::new(false);

fn is_physical(flags: u32, injected_flag: u32, extra: usize) -> bool {
    flags & injected_flag == 0 && extra != MARKER
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lp points to a valid MSLLHOOKSTRUCT for this call.
        let e = unsafe { &*(lp as *const MSLLHOOKSTRUCT) };
        if is_physical(e.flags, LLMHF_INJECTED, e.dwExtraInfo) {
            PHYSICAL.store(true, Ordering::SeqCst);
        }
    }
    // SAFETY: forwarding the hook chain with the arguments we were given.
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lp points to a valid KBDLLHOOKSTRUCT for this call.
        let e = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        if is_physical(e.flags, LLKHF_INJECTED, e.dwExtraInfo) {
            PHYSICAL.store(true, Ordering::SeqCst);
        }
    }
    // SAFETY: forwarding the hook chain with the arguments we were given.
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

/// Low-level hooks on their own thread (hooks need a message loop on the installing thread).
struct Watch {
    thread: Option<JoinHandle<()>>,
    thread_id: u32,
}

impl Watch {
    fn start() -> Result<Watch, ActError> {
        let (tx, rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let thread = std::thread::Builder::new()
            .name("fathom-input-watch".into())
            .spawn(move || {
                // SAFETY: standard hook install; handles are released before the thread exits.
                unsafe {
                    let module = GetModuleHandleW(null());
                    let m: HHOOK = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0);
                    let k: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), module, 0);
                    if m.is_null() || k.is_null() {
                        let _ = tx.send(Err(std::io::Error::last_os_error().to_string()));
                        if !m.is_null() {
                            UnhookWindowsHookEx(m);
                        }
                        if !k.is_null() {
                            UnhookWindowsHookEx(k);
                        }
                        return;
                    }
                    let _ = tx.send(Ok(GetCurrentThreadId()));
                    let mut msg = MSG::default();
                    // Blocks until PostThreadMessageW(WM_QUIT); hooks run inside GetMessageW.
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
                    UnhookWindowsHookEx(m);
                    UnhookWindowsHookEx(k);
                }
            })
            .map_err(|e| ActError::Backend(format!("input watch thread: {e}")))?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(thread_id)) => Ok(Watch {
                thread: Some(thread),
                thread_id,
            }),
            Ok(Err(e)) => Err(ActError::Backend(format!(
                "cannot install input hooks: {e}"
            ))),
            Err(_) => Err(ActError::Backend("input hooks did not start".into())),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: posts WM_QUIT to the watch thread we created.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Tick count of the last input event that Fathom itself injected (0 = none yet). Windows
/// counts injected input as activity; without this, Fathom's own actions would make the
/// user look busy for the next 1.5 s.
static OWN_LAST_INPUT: AtomicU32 = AtomicU32::new(0);

fn last_input_tick() -> u32 {
    let mut li = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: cbSize set; pointer to a live local.
    if unsafe { GetLastInputInfo(&mut li) } == 0 {
        return 0;
    }
    li.dwTime
}

/// Milliseconds since the last physical input in this session. If the newest input of any
/// kind is Fathom's own, the user has been idle at least since before that action started
/// (it only ran after an idle wait), so report them as idle.
pub(crate) fn idle_ms() -> u64 {
    let last = last_input_tick();
    if last != 0 && last == OWN_LAST_INPUT.load(Ordering::SeqCst) {
        return u64::MAX;
    }
    raw_idle_ms()
}

fn raw_idle_ms() -> u64 {
    let mut li = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: cbSize set; pointer to a live local.
    if unsafe { GetLastInputInfo(&mut li) } == 0 {
        return 0;
    }
    // SAFETY: simple query. Both values are 32-bit tick counts that wrap together.
    u64::from(unsafe { GetTickCount() }.wrapping_sub(li.dwTime))
}

fn virtual_key(key: &str) -> Option<u16> {
    Some(match key {
        "ctrl" => VK_CONTROL,
        "alt" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" => VK_LWIN,
        "escape" => VK_ESCAPE,
        "enter" => VK_RETURN,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        "space" => VK_SPACE,
        "home" => VK_HOME,
        "end" => VK_END,
        "insert" => VK_INSERT,
        "delete" => VK_DELETE,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "capslock" => VK_CAPITAL,
        name if name.chars().count() == 1 => {
            let ch = name.chars().next()?;
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase() as u16
            } else if ch.is_ascii() {
                // SAFETY: plain layout lookup.
                let code = unsafe { VkKeyScanW(ch as u16) };
                if code == -1 {
                    return None;
                }
                code as u16 & 0xff
            } else {
                return None;
            }
        }
        name => {
            let number = name.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=24).contains(&number) {
                return None;
            }
            VK_F1 + number - 1
        }
    })
}

/// Virtual key code for a chord key name (shared with window-message keys).
pub(crate) fn vk_for(key: &str) -> Option<u16> {
    virtual_key(key)
}

fn kb(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }
}

fn ms_input(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }
}

/// Pixel to SendInput's 0..65535 virtual-desktop axis, aimed at the pixel centre.
fn absolute(pixel: i32, origin: i32, extent: u32) -> Option<i32> {
    let offset = i64::from(pixel) - i64::from(origin);
    if !(0..i64::from(extent)).contains(&offset) {
        return None;
    }
    Some(((2 * offset + 1) * 32768 / i64::from(extent)) as i32)
}

pub(crate) struct Session {
    _watch: Watch,
    virt: Bounds,
    saved_cursor: POINT,
    saved_fg: windows_sys::Win32::Foundation::HWND,
    held_keys: Vec<u16>,
    held_buttons: Vec<MOUSE_EVENT_FLAGS>,
    aborted: bool,
    pointer_ms: u64,
    /// Leave pressed keys/buttons down when the session ends (for hold).
    pub(crate) keep_held: bool,
}

/// Run `f` as simulated input: wait for the user to be idle, snapshot cursor and foreground
/// window, run, then restore both (unless the user took over). Returns `f`'s value and a note.
pub(crate) fn run<T>(
    opts: &ActOptions,
    virt: Bounds,
    f: impl FnOnce(&mut Session) -> Result<T, ActError>,
) -> Result<(T, String), ActError> {
    let started = Instant::now();
    loop {
        if fathom_core::is_killed() {
            return Err(ActError::Aborted("kill switch pressed".into()));
        }
        let idle = idle_ms();
        if idle >= opts.idle_ms {
            break;
        }
        if started.elapsed() > Duration::from_millis(opts.idle_wait_ms) {
            return Err(ActError::UserActive(format!(
                "no {} ms idle period within {} ms (last input {} ms ago)",
                opts.idle_ms, opts.idle_wait_ms, idle
            )));
        }
        std::thread::sleep(Duration::from_millis((opts.idle_ms - idle).clamp(10, 100)));
    }
    let waited = started.elapsed().as_millis();
    PHYSICAL.store(false, Ordering::SeqCst);
    let watch = Watch::start()?;
    let mut cursor = POINT::default();
    // SAFETY: out-pointer to a live local; simple queries.
    let saved_fg = unsafe {
        GetCursorPos(&mut cursor);
        GetForegroundWindow()
    };
    let mut s = Session {
        _watch: watch,
        virt,
        saved_cursor: cursor,
        saved_fg,
        held_keys: Vec::new(),
        held_buttons: Vec::new(),
        aborted: false,
        pointer_ms: opts.pointer_ms,
        keep_held: false,
    };
    let result = f(&mut s);
    if !s.keep_held {
        s.release_all();
    }
    // Remember our own newest input so the next action does not wait on it.
    let aborted = s.aborted || PHYSICAL.load(Ordering::SeqCst) || fathom_core::is_killed();
    let mut restored = String::new();
    if !aborted {
        let (cx, cy) = (s.saved_cursor.x, s.saved_cursor.y);
        let _ = s.move_cursor(cx, cy, false);
        std::thread::sleep(Duration::from_millis(15));
        // SAFETY: handle checks only.
        let fg_changed = unsafe { GetForegroundWindow() != s.saved_fg };
        if fg_changed && !s.saved_fg.is_null() && unsafe { IsWindow(s.saved_fg) } != 0 {
            force_foreground(s.saved_fg);
        }
        restored = format!(", cursor restored to ({cx},{cy})");
        if fg_changed {
            restored.push_str(", foreground restored");
        }
    }
    if !aborted {
        OWN_LAST_INPUT.store(last_input_tick(), Ordering::SeqCst);
    }
    match result {
        Ok(v) if !aborted => Ok((v, format!("waited {waited} ms for idle{restored}"))),
        Ok(_) | Err(ActError::Aborted(_)) => Err(ActError::Aborted(
            "physical input detected; simulated input stopped and released".into(),
        )),
        Err(e) => Err(e),
    }
}

impl Session {
    fn check(&mut self) -> Result<(), ActError> {
        if PHYSICAL.load(Ordering::SeqCst) || fathom_core::is_killed() {
            self.aborted = true;
            self.release_all();
            return Err(ActError::Aborted(
                "physical input detected; simulated input stopped".into(),
            ));
        }
        Ok(())
    }

    fn send(&mut self, inputs: &[INPUT]) -> Result<(), ActError> {
        self.check()?;
        // SAFETY: `inputs` is a valid slice of INPUT; size matches the struct.
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != inputs.len() {
            return Err(ActError::Backend(format!(
                "SendInput accepted {sent}/{} events (blocked by UIPI or another desktop?): {}",
                inputs.len(),
                std::io::Error::last_os_error()
            )));
        }
        Ok(())
    }

    /// Release anything this session pressed. Safe to call repeatedly.
    pub(crate) fn release_all(&mut self) {
        let mut ups: Vec<INPUT> = Vec::new();
        for vk in self.held_keys.drain(..) {
            ups.push(kb(vk, 0, KEYEVENTF_KEYUP));
        }
        for b in self.held_buttons.drain(..) {
            let up = match b {
                MOUSEEVENTF_LEFTDOWN => MOUSEEVENTF_LEFTUP,
                MOUSEEVENTF_RIGHTDOWN => MOUSEEVENTF_RIGHTUP,
                _ => MOUSEEVENTF_MIDDLEUP,
            };
            ups.push(ms_input(0, 0, 0, up));
        }
        if !ups.is_empty() {
            // SAFETY: valid slice; not routed through `send` so it cannot recurse into check().
            unsafe { SendInput(ups.len() as u32, ups.as_ptr(), size_of::<INPUT>() as i32) };
        }
    }

    pub(crate) fn move_cursor(&mut self, x: i32, y: i32, check: bool) -> Result<(), ActError> {
        let ax = absolute(x, self.virt.x, self.virt.width);
        let ay = absolute(y, self.virt.y, self.virt.height);
        let (Some(ax), Some(ay)) = (ax, ay) else {
            return Err(ActError::NotFound(format!(
                "point ({x},{y}) is outside the desktop"
            )));
        };
        let input = ms_input(
            ax,
            ay,
            0,
            MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE,
        );
        if check {
            self.send(&[input])
        } else {
            // SAFETY: valid single INPUT. Restoring after the user may have moved: no abort check.
            unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
            Ok(())
        }
    }

    /// Move the real cursor to (x, y). With a pointer speed set, glide there in small steps
    /// (ease-in-out) so it looks like a hand; otherwise jump.
    pub(crate) fn move_smooth(&mut self, x: i32, y: i32, min_steps: u32) -> Result<(), ActError> {
        let mut here = POINT::default();
        // SAFETY: out-pointer to a live local.
        unsafe { GetCursorPos(&mut here) };
        let (dx, dy) = (x - here.x, y - here.y);
        let steps = if self.pointer_ms == 0 {
            min_steps
        } else {
            ((self.pointer_ms / 8) as u32).max(min_steps)
        };
        if steps <= 1 || (dx == 0 && dy == 0) {
            return self.move_cursor(x, y, true);
        }
        let pause = if self.pointer_ms == 0 {
            12
        } else {
            (self.pointer_ms / u64::from(steps)).max(1)
        };
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let e = t * t * (3.0 - 2.0 * t);
            self.move_cursor(
                here.x + (f64::from(dx) * e).round() as i32,
                here.y + (f64::from(dy) * e).round() as i32,
                true,
            )?;
            std::thread::sleep(Duration::from_millis(pause));
        }
        Ok(())
    }

    fn button_flags(b: fathom_core::MouseButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
        match b {
            fathom_core::MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            fathom_core::MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            fathom_core::MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        }
    }

    pub(crate) fn click(
        &mut self,
        x: i32,
        y: i32,
        button: fathom_core::MouseButton,
        count: u32,
    ) -> Result<(), ActError> {
        let (down, up) = Self::button_flags(button);
        self.move_smooth(x, y, 1)?;
        std::thread::sleep(Duration::from_millis(30));
        for _ in 0..count.max(1) {
            self.send(&[ms_input(0, 0, 0, down)])?;
            self.held_buttons.push(down);
            std::thread::sleep(Duration::from_millis(25));
            self.send(&[ms_input(0, 0, 0, up)])?;
            self.held_buttons.clear();
            // Well inside the system double-click time (500 ms by default).
            std::thread::sleep(Duration::from_millis(45));
        }
        Ok(())
    }

    /// Press at `from`, move to `to` in many small steps (apps need real motion to start a
    /// drag), release. The button is released even if the user takes over.
    pub(crate) fn drag(
        &mut self,
        from: (i32, i32),
        to: (i32, i32),
        button: fathom_core::MouseButton,
    ) -> Result<(), ActError> {
        let (down, up) = Self::button_flags(button);
        self.move_smooth(from.0, from.1, 1)?;
        std::thread::sleep(Duration::from_millis(60));
        self.send(&[ms_input(0, 0, 0, down)])?;
        self.held_buttons.push(down);
        std::thread::sleep(Duration::from_millis(120));
        // At least 20 steps: the first few small moves cross the drag threshold.
        self.move_smooth(to.0, to.1, 20)?;
        std::thread::sleep(Duration::from_millis(150));
        self.send(&[ms_input(0, 0, 0, up)])?;
        self.held_buttons.clear();
        std::thread::sleep(Duration::from_millis(60));
        Ok(())
    }

    /// Press and keep holding; the caller must set `keep_held`.
    pub(crate) fn hold(&mut self, what: &str) -> Result<(), ActError> {
        match parse_hold(what)? {
            Held::Key(vk) => self.key_down(vk),
            Held::Button(b) => {
                let (down, _) = Self::button_flags(b);
                self.send(&[ms_input(0, 0, 0, down)])?;
                self.held_buttons.push(down);
                Ok(())
            }
        }
    }

    /// Wheel at a point. Positive `steps` scroll up (away from the user).
    pub(crate) fn wheel(&mut self, x: i32, y: i32, steps: i32) -> Result<(), ActError> {
        self.move_cursor(x, y, true)?;
        std::thread::sleep(Duration::from_millis(30));
        let data = (steps * WHEEL_DELTA as i32) as u32;
        self.send(&[ms_input(0, 0, data, MOUSEEVENTF_WHEEL)])
    }

    pub(crate) fn type_text(&mut self, text: &str) -> Result<(), ActError> {
        for ch in text.chars() {
            match ch {
                '\r' => continue,
                '\n' => self.key_press(VK_RETURN)?,
                '\t' => self.key_press(VK_TAB)?,
                _ => {
                    let mut units = [0u16; 2];
                    let mut inputs: Vec<INPUT> = Vec::with_capacity(4);
                    for &u in ch.encode_utf16(&mut units).iter() {
                        inputs.push(kb(0, u, KEYEVENTF_UNICODE));
                        inputs.push(kb(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                    }
                    self.send(&inputs)?;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn key_flags(vk: u16) -> (u16, KEYBD_EVENT_FLAGS) {
        // SAFETY: plain table lookup.
        let code = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC_EX) };
        let ext = if code >> 8 == 0xe0 {
            KEYEVENTF_EXTENDEDKEY
        } else {
            0
        };
        (code as u16 & 0xff, ext)
    }

    fn key_down(&mut self, vk: u16) -> Result<(), ActError> {
        let (scan, ext) = Self::key_flags(vk);
        self.send(&[kb(vk, scan, ext)])?;
        self.held_keys.push(vk);
        Ok(())
    }

    fn key_up(&mut self, vk: u16) -> Result<(), ActError> {
        let (scan, ext) = Self::key_flags(vk);
        self.send(&[kb(vk, scan, ext | KEYEVENTF_KEYUP)])?;
        self.held_keys.retain(|k| *k != vk);
        Ok(())
    }

    fn key_press(&mut self, vk: u16) -> Result<(), ActError> {
        self.key_down(vk)?;
        self.key_up(vk)
    }

    pub(crate) fn chord(&mut self, c: &fathom_core::Chord) -> Result<(), ActError> {
        let key = vk_for(&c.key)
            .ok_or_else(|| ActError::Unsupported(format!("unknown key '{}'", c.key)))?;
        let mods: Vec<u16> = [
            (c.ctrl, VK_CONTROL),
            (c.alt, VK_MENU),
            (c.shift, VK_SHIFT),
            (c.win, VK_LWIN),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, vk)| vk)
        .collect();
        for &m in &mods {
            self.key_down(m)?;
        }
        let r = self.key_press(key);
        for &m in mods.iter().rev() {
            let _ = self.key_up(m);
        }
        r
    }
}

enum Held {
    Key(u16),
    Button(fathom_core::MouseButton),
}

fn parse_hold(what: &str) -> Result<Held, ActError> {
    let w = what.trim().to_lowercase();
    if let Some(b) = w.strip_prefix("mouse:") {
        return match b {
            "left" => Ok(Held::Button(fathom_core::MouseButton::Left)),
            "right" => Ok(Held::Button(fathom_core::MouseButton::Right)),
            "middle" => Ok(Held::Button(fathom_core::MouseButton::Middle)),
            _ => Err(ActError::Unsupported(format!("unknown mouse button '{b}'"))),
        };
    }
    let key = match w.as_str() {
        "control" => "ctrl",
        "esc" => "escape",
        "return" => "enter",
        other => other,
    };
    vk_for(key)
        .map(Held::Key)
        .ok_or_else(|| ActError::Unsupported(format!("unknown key '{what}'")))
}

/// Release one thing that `hold` pressed. Works from a different process than the hold.
pub(crate) fn release_named(what: &str) -> Result<(), ActError> {
    let input = match parse_hold(what)? {
        Held::Key(vk) => kb(vk, 0, KEYEVENTF_KEYUP),
        Held::Button(b) => ms_input(0, 0, 0, Session::button_flags(b).1),
    };
    // SAFETY: valid single INPUT.
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
    Ok(())
}

/// Release modifier keys and mouse buttons that might be stuck down. The panic button.
pub(crate) fn release_everything() -> usize {
    let keys = [
        VK_CONTROL,
        VK_MENU,
        VK_SHIFT,
        VK_LWIN,
        VK_RWIN,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
    ];
    let mut ups: Vec<INPUT> = keys.iter().map(|&vk| kb(vk, 0, KEYEVENTF_KEYUP)).collect();
    for f in [
        MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_MIDDLEUP,
    ] {
        ups.push(ms_input(0, 0, 0, f));
    }
    // SAFETY: valid slice of INPUT.
    unsafe { SendInput(ups.len() as u32, ups.as_ptr(), size_of::<INPUT>() as i32) as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_screen_pixels_round_trip() {
        let origin = -2560;
        for extent in [1_u32, 1920, 2560 + 3840] {
            for offset in 0..extent {
                let axis = absolute(origin + offset as i32, origin, extent).unwrap();
                assert_eq!((axis as u32 * extent) >> 16, offset);
            }
            assert!(absolute(origin - 1, origin, extent).is_none());
            assert!(absolute(origin + extent as i32, origin, extent).is_none());
        }
    }

    #[test]
    fn own_marker_is_not_physical() {
        assert!(!is_physical(0, LLMHF_INJECTED, MARKER));
        assert!(!is_physical(LLMHF_INJECTED, LLMHF_INJECTED, 0));
        assert!(is_physical(0, LLMHF_INJECTED, 0));
        assert!(is_physical(0, LLKHF_INJECTED, 1234));
    }

    #[test]
    fn hold_names() {
        assert!(matches!(parse_hold("Shift"), Ok(Held::Key(_))));
        assert!(matches!(parse_hold("mouse:left"), Ok(Held::Button(_))));
        assert!(parse_hold("mouse:foot").is_err());
        assert!(parse_hold("zzzz").is_err());
    }

    #[test]
    fn key_names() {
        assert_eq!(vk_for("enter"), Some(VK_RETURN));
        assert_eq!(vk_for("a"), Some(b'A' as u16));
        assert_eq!(vk_for("f5"), Some(VK_F1 + 4));
        assert_eq!(vk_for("f25"), None);
        assert_eq!(vk_for("nonsense"), None);
    }
}
