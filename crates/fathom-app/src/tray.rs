//! The tray app: owns the agent runtime. Hotkeys, tray icon, status pill, Stop button, input
//! box, kill switch, approval prompts, and a loopback socket the CLI uses to hand work over.
//!
//! Plain Win32 through `windows-sys` (no GUI toolkit): a hidden host window receives hotkeys
//! and tray messages; the pill and Stop button are small topmost windows excluded from screen
//! capture, so Fathom never sees its own overlay and screenshots stay clean.

use crate::gfx::Gfx;
use crate::sound::{self, Cue};
use crate::status::{self, Phase};
use crate::ui::{self, Brain, Btn, SetupState};
use anyhow::{Result, anyhow};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::*,
    System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalLock, GlobalUnlock},
    },
    UI::{
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetProcessDpiAwarenessContext,
        },
        Input::KeyboardAndMouse::*,
        Shell::*,
        WindowsAndMessaging::*,
    },
};

const WM_TRAY: u32 = WM_APP + 1;
const ID_ASK: usize = 101;
const ID_STOP: usize = 102;
const ID_SOUNDS: usize = 103;
const ID_LOG: usize = 104;
const ID_QUIT: usize = 105;
const HK_BOX: i32 = 1;
const HK_PTT: i32 = 3;
const TIMER_SETUP: usize = 4;
const HK_KILL: i32 = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_HIDE: usize = 1;
const TIMER_ANIM: usize = 2;
const TIMER_CARET: usize = 3;
const ID_SETUP: usize = 106;
/// Marks events Fathom injects itself (same value as the input module's marker).
const MARKER: usize = 0x4654_484D;

static HOST: AtomicUsize = AtomicUsize::new(0);
static PILL: AtomicUsize = AtomicUsize::new(0);
static SETUPW: AtomicUsize = AtomicUsize::new(0);
static BOXW: AtomicUsize = AtomicUsize::new(0);
static JOBS: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
static SOUND_ON: OnceLock<Mutex<bool>> = OnceLock::new();

struct Job {
    argv: Vec<String>,
    reply: Option<mpsc::Sender<i32>>,
}

fn trace(what: &str, id: usize, m: u32) {
    if std::env::var_os("FATHOM_TRACE").is_some()
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(fathom_core::home_dir().join("trace.txt"))
    {
        let _ = writeln!(f, "{what} {id:x} {m:#x}");
    }
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn hw(a: &AtomicUsize) -> HWND {
    a.load(Ordering::SeqCst) as HWND
}

fn cue(c: Cue) {
    if let Some(m) = SOUND_ON.get()
        && !*m.lock().unwrap()
    {
        return;
    }
    if let Err(e) = sound::play(c) {
        fathom_core::action_log("tray", serde_json::json!({"sound_error": e}));
    }
}

// ---------------------------------------------------------------- hotkeys

struct Hotkey {
    mods: u32,
    vk: u32,
    text: String,
}

fn parse_hotkey(s: &str) -> Option<Hotkey> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = 0u32;
    for part in s.to_lowercase().split('+').map(str::trim) {
        match part {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" => mods |= MOD_WIN,
            "space" => vk = VK_SPACE as u32,
            "esc" | "escape" => vk = VK_ESCAPE as u32,
            "enter" | "return" => vk = VK_RETURN as u32,
            k if k.len() == 1 => vk = k.to_uppercase().as_bytes()[0] as u32,
            k if k.starts_with('f')
                && k[1..].parse::<u32>().is_ok_and(|n| (1..=12).contains(&n)) =>
            {
                vk = VK_F1 as u32 + k[1..].parse::<u32>().unwrap() - 1
            }
            _ => return None,
        }
    }
    (vk != 0).then(|| Hotkey {
        mods,
        vk,
        text: s.to_string(),
    })
}

fn config_hotkey(name: &str, default: &str) -> Hotkey {
    let from_cfg = std::fs::read_to_string(fathom_core::home_dir().join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("hotkeys")?.get(name)?.as_str().map(str::to_string));
    from_cfg
        .and_then(|s| parse_hotkey(&s))
        .unwrap_or_else(|| parse_hotkey(default).unwrap())
}

// ---------------------------------------------------------------- approvals

struct PromptApprover;

impl fathom_core::Approver for PromptApprover {
    fn approve(&self, what: &str) -> bool {
        let (prev, text) = status::get();
        cue(Cue::Approval);
        // The pill shows Allow / Deny; wait here for the click (or a kill).
        let (tx, rx) = mpsc::channel::<bool>();
        *APPROVAL.lock().unwrap() = Some(tx);
        status::set(Phase::Approval, format!("Fathom wants to {what}"));
        let yes = loop {
            match rx.recv_timeout(Duration::from_millis(150)) {
                Ok(v) => break v,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if fathom_core::is_killed() {
                        break false;
                    }
                }
                Err(_) => break false,
            }
        };
        *APPROVAL.lock().unwrap() = None;
        fathom_core::action_log(
            "approval",
            serde_json::json!({"what": what, "approved": yes}),
        );
        status::set(
            if prev == Phase::Approval {
                Phase::Working
            } else {
                prev
            },
            text,
        );
        yes
    }
}

// ---------------------------------------------------------------- windows

pub(crate) fn register_class(name: &str, proc_: WNDPROC, bg: HBRUSH, cursor_arrow: bool) {
    let cls = w(name);
    // SAFETY: standard class registration; `cls` is NUL-terminated and copied by the system.
    unsafe {
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: proc_,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: null_mut(),
            hCursor: if cursor_arrow {
                LoadCursorW(null_mut(), IDC_ARROW)
            } else {
                null_mut()
            },
            hbrBackground: bg,
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);
    }
}

pub(crate) fn create(ex: u32, class: &str, style: u32, x: i32, y: i32, wd: i32, ht: i32) -> HWND {
    let c = w(class);
    let t = w(class);
    // SAFETY: valid NUL-terminated strings; class registered just before.
    unsafe {
        CreateWindowExW(
            ex,
            c.as_ptr(),
            t.as_ptr(),
            style,
            x,
            y,
            wd,
            ht,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    }
}

// ---------------------------------------------------------------- surfaces
//
// Every Fathom surface is a per-pixel-alpha layered window. `ui` draws it anti-aliased into a
// buffer, `present` hands the buffer to Windows, and the mouse handlers hit-test the button
// rectangles `ui` returned. No GDI regions, no system controls.

struct Surf {
    hits: ui::Hits,
    hover: Option<Btn>,
    scale: f32,
    tracking: bool,
}

impl Surf {
    const fn new() -> Self {
        Surf {
            hits: Vec::new(),
            hover: None,
            scale: 1.0,
            tracking: false,
        }
    }
}

static PILL_S: Mutex<Surf> = Mutex::new(Surf::new());
static ASK_S: Mutex<Surf> = Mutex::new(Surf::new());
static SETUP_S: Mutex<Surf> = Mutex::new(Surf::new());
static APPROVAL: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);
static START: OnceLock<std::time::Instant> = OnceLock::new();

fn anim_t() -> f32 {
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32()
}

fn resolve_approval(yes: bool) {
    if let Some(tx) = APPROVAL.lock().unwrap().take() {
        let _ = tx.send(yes);
    }
}

/// Work area and scale (1.0 = 96 dpi) of the monitor under `pt`, or of the window in front.
pub(crate) fn work_area(at_cursor: bool) -> (RECT, f32) {
    // SAFETY: plain monitor queries; `mi` is a live local with its size set.
    unsafe {
        let mon = if at_cursor {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, (dx.max(96) as f32) / 96.0)
    }
}

/// Put `g` on screen at (x, y) through UpdateLayeredWindow (premultiplied alpha).
pub(crate) fn present(hwnd: HWND, g: &Gfx, x: i32, y: i32, topmost: bool, activate: bool) {
    let (wd, ht) = (g.pm.width() as i32, g.pm.height() as i32);
    let bgra = g.to_bgra();
    // SAFETY: a memory DC and a 32-bit DIB section are created, filled with exactly
    // wd*ht*4 bytes, handed to UpdateLayeredWindow and released before returning.
    unsafe {
        let mut flags = SWP_SHOWWINDOW;
        if !activate {
            flags |= SWP_NOACTIVATE;
        }
        SetWindowPos(
            hwnd,
            if topmost { HWND_TOPMOST } else { null_mut() },
            x,
            y,
            wd,
            ht,
            flags | if topmost { 0 } else { SWP_NOZORDER },
        );
        let screen = GetDC(null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = wd;
        bmi.bmiHeader.biHeight = -ht;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
            let old = SelectObject(mem, bmp);
            let dst = POINT { x, y };
            let sz = SIZE { cx: wd, cy: ht };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(hwnd, screen, &dst, &sz, mem, &src, 0, &blend, ULW_ALPHA);
            SelectObject(mem, old);
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
    }
}

fn render_pill() {
    trace("render_pill", 0, 0);
    let pill = hw(&PILL);
    let (phase, text) = status::get();
    // SAFETY: timers and visibility of our own windows.
    unsafe {
        if phase == Phase::Idle {
            KillTimer(hw(&HOST), TIMER_ANIM);
            ShowWindow(pill, SW_HIDE);
            return;
        }
        if matches!(phase, Phase::Working | Phase::Listening) {
            SetTimer(hw(&HOST), TIMER_ANIM, 40, None);
        } else {
            KillTimer(hw(&HOST), TIMER_ANIM);
        }
    }
    let running = status::is_running();
    let approval = APPROVAL.lock().unwrap().is_some();
    let (area, s) = work_area(false);
    let hover = PILL_S.lock().unwrap().hover;
    let (g, hits) = ui::pill(phase, &text, running, approval, hover, anim_t(), s);
    {
        let mut su = PILL_S.lock().unwrap();
        su.hits = hits;
        su.scale = s;
    }
    let x = area.left + ((area.right - area.left) - g.pm.width() as i32) / 2;
    present(pill, &g, x, area.top, true, false);
    if !running && !approval {
        // Result states fade away on their own.
        // SAFETY: timer on our own host window.
        unsafe { SetTimer(hw(&HOST), TIMER_HIDE, 2600, None) };
    }
}

/// Shared mouse handling: updates hover, returns (clicked button, hover changed).
fn mouse(s: &Mutex<Surf>, h: HWND, m: u32, lp: LPARAM) -> (Option<Btn>, bool) {
    let x = (lp & 0xFFFF) as i16 as f32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
    let mut g = s.lock().unwrap();
    let hv = ui::hit(&g.hits, x / g.scale, y / g.scale);
    match m {
        WM_MOUSEMOVE => {
            if !g.tracking {
                g.tracking = true;
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                // SAFETY: asks Windows for one WM_MOUSELEAVE for our own window.
                unsafe { TrackMouseEvent(&mut t) };
            }
            let changed = hv != g.hover;
            g.hover = hv;
            (None, changed)
        }
        WM_MOUSELEAVE => {
            g.tracking = false;
            let changed = g.hover.is_some();
            g.hover = None;
            (None, changed)
        }
        WM_LBUTTONDOWN => (hv, false),
        _ => (None, false),
    }
}

fn set_cursor(s: &Mutex<Surf>) -> LRESULT {
    let hand = s.lock().unwrap().hover.is_some();
    // SAFETY: loading and setting a stock cursor.
    unsafe {
        SetCursor(LoadCursorW(
            null_mut(),
            if hand { IDC_HAND } else { IDC_ARROW },
        ));
    }
    1
}

fn pill_msg(h: HWND, m: u32, lp: LPARAM) -> Option<LRESULT> {
    match m {
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN => {
            let (click, changed) = mouse(&PILL_S, h, m, lp);
            match click {
                Some(Btn::Stop) => kill_now("stop button"),
                Some(Btn::Allow) => resolve_approval(true),
                Some(Btn::Deny) => resolve_approval(false),
                _ => {}
            }
            if changed || click.is_some() {
                render_pill();
            }
            Some(0)
        }
        WM_SETCURSOR => Some(set_cursor(&PILL_S)),
        WM_MOUSEACTIVATE => Some(MA_NOACTIVATE as LRESULT),
        _ => None,
    }
}

fn kill_now(why: &str) {
    resolve_approval(false);
    if status::is_running() {
        fathom_core::request_kill();
        fathom_core::action_log("kill", serde_json::json!({"why": why}));
        cue(Cue::Stopped);
    } else {
        // Nothing running: still raise the flag briefly so a half-started action stops, but
        // clear it so the next task is not refused. Held keys are released by the action.
        fathom_core::request_kill();
        fathom_core::action_log("kill", serde_json::json!({"why": why, "idle": true}));
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            if !status::is_running() {
                fathom_core::clear_kill();
            }
        });
    }
}

// ---------------------------------------------------------------- ask bar

struct Ask {
    chars: Vec<char>,
    caret: usize,
    caret_on: bool,
    high: Option<u16>,
}

static ASK_ST: Mutex<Ask> = Mutex::new(Ask {
    chars: Vec::new(),
    caret: 0,
    caret_on: true,
    high: None,
});

fn render_ask(activate: bool) {
    let b = hw(&BOXW);
    let (text, caret, on) = {
        let a = ASK_ST.lock().unwrap();
        (a.chars.iter().collect::<String>(), a.caret, a.caret_on)
    };
    let hover = ASK_S.lock().unwrap().hover;
    let (area, s) = work_area(true);
    let (g, hits) = ui::ask_bar(&text, caret, on, hover, s);
    {
        let mut su = ASK_S.lock().unwrap();
        su.hits = hits;
        su.scale = s;
    }
    let x = area.left + ((area.right - area.left) - g.pm.width() as i32) / 2;
    let y = area.top + (area.bottom - area.top) / 5 - (ui::M * s) as i32;
    present(b, &g, x, y, true, activate);
}

fn show_box() {
    let b = hw(&BOXW);
    cue(Cue::Listening);
    {
        let mut a = ASK_ST.lock().unwrap();
        a.chars.clear();
        a.caret = 0;
        a.caret_on = true;
        a.high = None;
    }
    render_ask(true);
    // SAFETY: operations on our own window; a hotkey press lets us take the foreground.
    unsafe {
        SetForegroundWindow(b);
        SetFocus(b);
        SetTimer(b, TIMER_CARET, 530, None);
    }
}

fn hide_box() {
    // SAFETY: hiding our own window and stopping its timer.
    unsafe {
        KillTimer(hw(&BOXW), TIMER_CARET);
        ShowWindow(hw(&BOXW), SW_HIDE);
    }
}

fn submit_from_box() {
    let text: String = ASK_ST.lock().unwrap().chars.iter().collect();
    let text = text.trim().to_string();
    hide_box();
    if text.is_empty() {
        return;
    }
    submit(vec!["do".into(), text], None);
}

fn clipboard_text() -> Option<String> {
    // SAFETY: the clipboard is opened, read as NUL-terminated UTF-16 and closed again; the
    // global handle stays locked only while we copy from it.
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let mut out = None;
        let h = GetClipboardData(13); // CF_UNICODETEXT
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 4096 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

fn word_start(c: &[char], mut i: usize) -> usize {
    while i > 0 && c[i - 1] == ' ' {
        i -= 1;
    }
    while i > 0 && c[i - 1] != ' ' {
        i -= 1;
    }
    i
}

fn word_end(c: &[char], mut i: usize) -> usize {
    while i < c.len() && c[i] == ' ' {
        i += 1;
    }
    while i < c.len() && c[i] != ' ' {
        i += 1;
    }
    i
}

fn ask_key(vk: u32) {
    // SAFETY: reads the Ctrl key state.
    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
    let mut a = ASK_ST.lock().unwrap();
    a.caret_on = true;
    let n = a.chars.len();
    match vk as u16 {
        VK_BACK if a.caret > 0 => {
            let from = if ctrl {
                word_start(&a.chars, a.caret)
            } else {
                a.caret - 1
            };
            let to = a.caret;
            a.chars.drain(from..to);
            a.caret = from;
        }
        VK_DELETE if a.caret < n => {
            let to = if ctrl {
                word_end(&a.chars, a.caret)
            } else {
                a.caret + 1
            };
            let from = a.caret;
            a.chars.drain(from..to);
        }
        VK_LEFT if a.caret > 0 => {
            a.caret = if ctrl {
                word_start(&a.chars, a.caret)
            } else {
                a.caret - 1
            };
        }
        VK_RIGHT if a.caret < n => {
            a.caret = if ctrl {
                word_end(&a.chars, a.caret)
            } else {
                a.caret + 1
            };
        }
        VK_HOME => a.caret = 0,
        VK_END => a.caret = n,
        k if ctrl && k == b'V' as u16 => {
            drop(a);
            if let Some(t) = clipboard_text() {
                let mut a = ASK_ST.lock().unwrap();
                for ch in t.chars().filter(|c| !c.is_control()) {
                    let at = a.caret;
                    a.chars.insert(at, ch);
                    a.caret += 1;
                }
            }
        }
        _ => {}
    }
}

fn ask_msg(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match m {
        WM_CHAR => {
            let c = wp as u32;
            {
                let mut a = ASK_ST.lock().unwrap();
                let ch = if (0xD800..0xDC00).contains(&c) {
                    a.high = Some(c as u16);
                    None
                } else if (0xDC00..0xE000).contains(&c) {
                    a.high
                        .take()
                        .and_then(|hi| char::decode_utf16([hi, c as u16]).next()?.ok())
                } else {
                    char::from_u32(c).filter(|ch| !ch.is_control())
                };
                if let Some(ch) = ch {
                    let at = a.caret;
                    a.chars.insert(at, ch);
                    a.caret += 1;
                    a.caret_on = true;
                }
            }
            render_ask(false);
            Some(0)
        }
        WM_KEYDOWN => {
            match wp as u16 {
                VK_RETURN => submit_from_box(),
                VK_ESCAPE => hide_box(),
                _ => {
                    ask_key(wp as u32);
                    render_ask(false);
                }
            }
            Some(0)
        }
        WM_TIMER if wp == TIMER_CARET => {
            {
                let mut a = ASK_ST.lock().unwrap();
                a.caret_on = !a.caret_on;
            }
            render_ask(false);
            Some(0)
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN => {
            let (click, changed) = mouse(&ASK_S, h, m, lp);
            if click == Some(Btn::Submit) {
                submit_from_box();
            } else if changed {
                render_ask(false);
            }
            Some(0)
        }
        WM_SETCURSOR => Some(set_cursor(&ASK_S)),
        WM_MOUSEACTIVATE => Some(MA_ACTIVATE as LRESULT),
        _ => None,
    }
}

// ---------------------------------------------------------------- first-run setup

static SETUP_ST: Mutex<Option<SetupState>> = Mutex::new(None);

fn read_config() -> serde_json::Value {
    std::fs::read_to_string(fathom_core::home_dir().join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn setup_done() -> bool {
    read_config()["setup"]["done"].as_bool().unwrap_or(false)
}

fn render_setup(activate: bool) {
    let sw = hw(&SETUPW);
    let st = SETUP_ST.lock().unwrap();
    let Some(state) = st.as_ref() else { return };
    let hover = SETUP_S.lock().unwrap().hover;
    let (area, s) = work_area(true);
    let (g, hits) = ui::setup(state, hover, s);
    drop(st);
    {
        let mut su = SETUP_S.lock().unwrap();
        su.hits = hits;
        su.scale = s;
    }
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: reading our own window rectangle.
    let visible = unsafe { IsWindowVisible(sw) != 0 && GetWindowRect(sw, &mut r) != 0 };
    let (x, y) = if visible {
        (r.left, r.top) // keep it where the user dragged it
    } else {
        (
            area.left + ((area.right - area.left) - g.pm.width() as i32) / 2,
            area.top + ((area.bottom - area.top) - g.pm.height() as i32) / 2,
        )
    };
    present(sw, &g, x, y, true, activate);
}

fn show_setup() {
    let key_found = std::env::var_os("ANTHROPIC_API_KEY").is_some()
        || read_config()["claude"]["key"].as_str().is_some();
    let brain = match read_config()["brain"].as_str() {
        Some("claude") => Brain::Claude,
        _ => Brain::Local,
    };
    let mics = crate::voice::devices();
    let mic_sel = crate::voice::selected_mic()
        .and_then(|m| mics.iter().position(|d| *d == m))
        .map_or(0, |i| i + 1);
    *SETUP_ST.lock().unwrap() = Some(SetupState {
        page: 0,
        brain,
        claude_key: key_found,
        open_key: hotkey_text(HK_BOX),
        kill_key: hotkey_text(HK_KILL),
        talk_key: hotkey_text(HK_PTT),
        mics,
        mic_sel,
        level: 0.0,
        wake: crate::voice::wake_enabled(),
        test_msg: String::new(),
        test_running: false,
        voice_ok: crate::voice::available(),
    });
    render_setup(true);
    // SAFETY: bringing our own window forward.
    unsafe { SetForegroundWindow(hw(&SETUPW)) };
}

/// Record that the first-run setup has been shown (it never opens by itself again).
fn mark_setup_done() {
    let mut cfg = read_config();
    cfg["setup"] = serde_json::json!({"done": true});
    let _ = std::fs::create_dir_all(fathom_core::home_dir());
    if let Ok(t) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(fathom_core::home_dir().join("config.json"), t);
    }
}

/// The voice page is visible: run the live level meter and refresh the card while it is.
fn voice_page_enter() {
    crate::voice::meter_start();
    // SAFETY: a timer on our own host window, killed when the page is left.
    unsafe { SetTimer(hw(&HOST), TIMER_SETUP, 100, None) };
}

fn voice_page_leave() {
    crate::voice::meter_stop();
    // SAFETY: killing our own timer.
    unsafe { KillTimer(hw(&HOST), TIMER_SETUP) };
}

fn finish_setup() {
    voice_page_leave();
    let brain = SETUP_ST.lock().unwrap().as_ref().map(|s| s.brain);
    let mut cfg = read_config();
    cfg["setup"] = serde_json::json!({"done": true});
    if let Some(b) = brain {
        cfg["brain"] = serde_json::json!(if b == Brain::Claude {
            "claude"
        } else {
            "local"
        });
    }
    let _ = std::fs::create_dir_all(fathom_core::home_dir());
    if let Ok(t) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(fathom_core::home_dir().join("config.json"), t);
    }
    fathom_core::action_log(
        "setup",
        serde_json::json!({"done": true, "brain": cfg["brain"]}),
    );
    // SAFETY: hiding our own window.
    unsafe { ShowWindow(hw(&SETUPW), SW_HIDE) };
}

fn setup_step(delta: i32) {
    let mut done = false;
    let (mut entered, mut left) = (false, false);
    {
        let mut g = SETUP_ST.lock().unwrap();
        if let Some(s) = g.as_mut() {
            let np = s.page as i32 + delta;
            if np < 0 {
                return;
            }
            left = s.page == ui::VOICE_PAGE;
            if np as usize >= ui::SETUP_PAGES {
                done = true;
            } else {
                s.page = np as usize;
                entered = s.page == ui::VOICE_PAGE;
            }
        }
    }
    if entered {
        voice_page_enter();
    } else if left {
        voice_page_leave();
    }
    if done {
        finish_setup();
    } else {
        render_setup(false);
    }
}

fn setup_msg(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match m {
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN => {
            let (click, changed) = mouse(&SETUP_S, h, m, lp);
            match click {
                Some(Btn::Next) => setup_step(1),
                Some(Btn::Back) => setup_step(-1),
                Some(Btn::Close) => finish_setup(),
                Some(Btn::Mic(i)) => {
                    let i = i as usize;
                    let name = {
                        let mut g = SETUP_ST.lock().unwrap();
                        g.as_mut().and_then(|s| {
                            s.mic_sel = i;
                            (i > 0).then(|| s.mics.get(i - 1).cloned()).flatten()
                        })
                    };
                    crate::voice::set_mic(name.as_deref());
                    crate::voice::reload();
                    crate::voice::meter_start(); // re-open the meter on the new mic
                    render_setup(false);
                }
                Some(Btn::WakeToggle) => {
                    let on = {
                        let mut g = SETUP_ST.lock().unwrap();
                        g.as_mut().map(|s| {
                            s.wake = !s.wake;
                            s.wake
                        })
                    };
                    if let Some(on) = on {
                        crate::voice::set_wake(on);
                        crate::voice::reload();
                    }
                    render_setup(false);
                }
                Some(Btn::TestMic) => {
                    crate::voice::test_start();
                    render_setup(false);
                }
                Some(b @ (Btn::ChoiceLocal | Btn::ChoiceClaude)) => {
                    if let Some(s) = SETUP_ST.lock().unwrap().as_mut() {
                        s.brain = if b == Btn::ChoiceLocal {
                            Brain::Local
                        } else {
                            Brain::Claude
                        };
                    }
                    render_setup(false);
                }
                _ => {
                    if m == WM_LBUTTONDOWN {
                        // Drag the card by its top area.
                        let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
                        let sc = SETUP_S.lock().unwrap().scale;
                        if y / sc < ui::M + 120.0 {
                            // SAFETY: standard "drag a borderless window" sequence.
                            unsafe {
                                ReleaseCapture();
                                SendMessageW(h, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                            }
                        }
                    } else if changed {
                        render_setup(false);
                    }
                }
            }
            Some(0)
        }
        WM_KEYDOWN => {
            match wp as u16 {
                VK_RETURN | VK_RIGHT => setup_step(1),
                VK_LEFT => setup_step(-1),
                VK_ESCAPE => finish_setup(),
                _ => {}
            }
            Some(0)
        }
        WM_SETCURSOR => Some(set_cursor(&SETUP_S)),
        WM_MOUSEACTIVATE => Some(MA_ACTIVATE as LRESULT),
        _ => None,
    }
}

fn submit(argv: Vec<String>, reply: Option<mpsc::Sender<i32>>) {
    // A new request while one is running means the user changed their mind: stop the old one
    // so the new one runs next instead of queueing behind it.
    if status::is_running() && argv.first().map(String::as_str) == Some("do") {
        fathom_core::request_kill();
        fathom_core::action_log(
            "kill",
            serde_json::json!({"why": "superseded by a new request"}),
        );
    }
    if let Some(tx) = JOBS.get() {
        let _ = tx.lock().unwrap().send(Job { argv, reply });
    }
}

fn menu() {
    // SAFETY: popup menu built and destroyed on the UI thread.
    unsafe {
        let m = CreatePopupMenu();
        let sounds_on = SOUND_ON.get().map(|s| *s.lock().unwrap()).unwrap_or(true);
        let ask = w(&format!("Ask Fathom…\t{}", hotkey_text(HK_BOX)));
        let stop = w(&format!("Stop everything\t{}", hotkey_text(HK_KILL)));
        let snd = w(if sounds_on {
            "Sounds: on"
        } else {
            "Sounds: off"
        });
        let setup = w("Set up Fathom…");
        let log = w("Open action log folder");
        let quit = w("Quit Fathom");
        AppendMenuW(m, MF_STRING, ID_ASK, ask.as_ptr());
        AppendMenuW(m, MF_STRING, ID_STOP, stop.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, ID_SOUNDS, snd.as_ptr());
        AppendMenuW(m, MF_STRING, ID_SETUP, setup.as_ptr());
        AppendMenuW(m, MF_STRING, ID_LOG, log.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, ID_QUIT, quit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hw(&HOST));
        TrackPopupMenu(m, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hw(&HOST), null());
        PostMessageW(hw(&HOST), WM_NULL, 0, 0);
        DestroyMenu(m);
    }
}

static HOTKEY_TEXT: OnceLock<[String; 2]> = OnceLock::new();
fn hotkey_text(id: i32) -> String {
    if id == HK_PTT {
        return crate::voice::ptt_text();
    }
    HOTKEY_TEXT
        .get()
        .map(|t| t[(id - 1) as usize].clone())
        .unwrap_or_default()
}

fn command(id: usize) {
    match id {
        ID_ASK => show_box(),
        ID_SETUP => show_setup(),
        ID_STOP => kill_now("tray menu"),
        ID_SOUNDS => {
            if let Some(s) = SOUND_ON.get() {
                let mut g = s.lock().unwrap();
                *g = !*g;
            }
        }
        ID_LOG => {
            let dir = fathom_core::log_dir();
            let _ = std::fs::create_dir_all(&dir);
            let p = w(&dir.to_string_lossy());
            let op = w("open");
            // SAFETY: NUL-terminated strings for a shell open of our log folder.
            unsafe {
                ShellExecuteW(
                    null_mut(),
                    op.as_ptr(),
                    p.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
            }
        }
        ID_QUIT => {
            // SAFETY: closing our own host window ends the message loop.
            unsafe { DestroyWindow(hw(&HOST)) };
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let id = h as usize;
    trace("wndproc", id, m);
    let routed = if id == PILL.load(Ordering::SeqCst) {
        pill_msg(h, m, lp)
    } else if id == BOXW.load(Ordering::SeqCst) {
        ask_msg(h, m, wp, lp)
    } else if id == SETUPW.load(Ordering::SeqCst) {
        setup_msg(h, m, wp, lp)
    } else {
        None
    };
    if let Some(r) = routed {
        return r;
    }
    match m {
        WM_HOTKEY => {
            match wp as i32 {
                HK_BOX => show_box(),
                HK_KILL => kill_now("kill hotkey"),
                HK_PTT => crate::voice::ptt_pressed(),
                _ => {}
            }
            return 0;
        }
        WM_TRAY => {
            if lp as u32 == WM_RBUTTONUP {
                menu();
            } else if lp as u32 == WM_LBUTTONUP {
                show_box();
            }
            return 0;
        }
        WM_COMMAND if id == HOST.load(Ordering::SeqCst) => {
            command(wp & 0xFFFF);
            return 0;
        }
        status::WM_STATUS => {
            render_pill();
            return 0;
        }
        WM_TIMER if wp == TIMER_SETUP => {
            let on_voice_page = {
                let mut g = SETUP_ST.lock().unwrap();
                match g.as_mut() {
                    Some(s) if s.page == ui::VOICE_PAGE => {
                        s.level = ((crate::voice::level_db() + 60.0) / 50.0).clamp(0.0, 1.0);
                        s.test_msg = crate::voice::test_message();
                        s.test_running = crate::voice::test_running();
                        true
                    }
                    _ => false,
                }
            };
            if on_voice_page {
                render_setup(false);
            } else {
                // SAFETY: killing our own timer.
                unsafe { KillTimer(h, TIMER_SETUP) };
            }
            return 0;
        }
        WM_TIMER if wp == TIMER_ANIM => {
            render_pill();
            return 0;
        }
        WM_TIMER if wp == TIMER_HIDE => {
            // SAFETY: killing our own timer and hiding our own windows.
            unsafe {
                KillTimer(h, TIMER_HIDE);
                if !status::is_running() {
                    status::set(Phase::Idle, "");
                }
            }
            return 0;
        }
        0x85 | 0x14 if id != HOST.load(Ordering::SeqCst) => return if m == 0x14 { 1 } else { 0 },
        WM_KILLFOCUS | WM_ACTIVATE if id == BOXW.load(Ordering::SeqCst) => {
            if m == WM_ACTIVATE && (wp & 0xFFFF) == 0 {
                hide_box();
            }
        }
        WM_DESTROY if id == HOST.load(Ordering::SeqCst) => {
            // SAFETY: removing our tray icon and quitting our own message loop.
            unsafe {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = h;
                nid.uID = 1;
                Shell_NotifyIconW(NIM_DELETE, &nid);
                PostQuitMessage(0);
            }
            return 0;
        }
        _ => {}
    }
    // SAFETY: default processing for everything we do not handle.
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn tray_icon() -> HICON {
    // A 32x32 dark disc with a teal ring and a small wave: drawn here, no resource file.
    let n = 32usize;
    let mut px_ = vec![0u32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
            let r = (dx * dx + dy * dy).sqrt();
            let wave = (y as f32 - 16.0 - (x as f32 * 0.55).sin() * 3.5).abs();
            px_[y * n + x] = if r > 15.0 {
                0
            } else if r > 12.5 {
                0xFF2DD4BF
            } else if wave < 1.4 && (6..26).contains(&x) {
                0xFFEDEFF3
            } else {
                0xFF1C1815u32
            };
        }
    }
    // SAFETY: bitmaps are created from our own pixel buffer (copied by the system), the
    // icon copies them, and the bitmaps are deleted afterwards.
    unsafe {
        let color = CreateBitmap(n as i32, n as i32, 1, 32, px_.as_ptr() as *const _);
        let mask = CreateBitmap(n as i32, n as i32, 1, 1, null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

fn add_tray_icon(host: HWND) {
    // SAFETY: NOTIFYICONDATAW is plain data; zeroed then filled; szTip copied within bounds.
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = host;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = tray_icon();
        for (i, c) in w("Fathom").iter().enumerate() {
            nid.szTip[i] = *c;
        }
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

// ---------------------------------------------------------------- Esc twice

static LAST_ESC: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn esc_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && (wp == WM_KEYDOWN as usize || wp == WM_SYSKEYDOWN as usize) {
        // SAFETY: for HC_ACTION, lp points to a valid KBDLLHOOKSTRUCT for this call.
        let e = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        if e.vkCode == VK_ESCAPE as u32 && e.dwExtraInfo != MARKER && status::is_running() {
            let last = LAST_ESC.swap(e.time, Ordering::SeqCst);
            if last != 0 && e.time.wrapping_sub(last) < 700 {
                LAST_ESC.store(0, Ordering::SeqCst);
                kill_now("Esc twice");
            }
        }
    }
    // SAFETY: forwarding the hook chain with the arguments we were given.
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

fn spawn_esc_watch() {
    std::thread::Builder::new()
        .name("fathom-esc-watch".into())
        .spawn(|| {
            // SAFETY: standard LL hook on a dedicated thread with its own message loop.
            unsafe {
                let h =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(esc_hook), GetModuleHandleW(null()), 0);
                if h.is_null() {
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {}
                UnhookWindowsHookEx(h);
            }
        })
        .ok();
}

// ---------------------------------------------------------------- worker + IPC

fn worker(rx: mpsc::Receiver<Job>) {
    while let Ok(job) = rx.recv() {
        fathom_core::clear_kill();
        let label = job_label(&job.argv);
        status::set(Phase::Working, label.clone());
        cue(Cue::Started);
        fathom_core::action_log(
            "task",
            serde_json::json!({"argv_cmd": job.argv.first(), "label": label}),
        );
        let code = match crate::run_argv(&job.argv) {
            Ok(c) => c,
            Err(e) => {
                fathom_core::action_log("task", serde_json::json!({"error": e.to_string()}));
                64
            }
        };
        if fathom_core::is_killed() {
            status::set(Phase::Stopped, "Stopped");
        } else if code == 0 {
            status::set(Phase::Done, "Done");
            cue(Cue::Done);
        } else {
            status::set(Phase::Error, format!("Couldn't finish (code {code})"));
            cue(if code == 2 { Cue::Approval } else { Cue::Error });
        }
        fathom_core::clear_kill();
        fathom_core::action_log("task", serde_json::json!({"finished": code}));
        if let Some(r) = job.reply {
            let _ = r.send(code);
        }
    }
}

fn job_label(argv: &[String]) -> String {
    match argv.first().map(String::as_str) {
        Some("do") => argv.get(1).cloned().unwrap_or_default(),
        Some(c) => {
            argv.join(" ").chars().take(60).collect::<String>()
                + &format!(" ({c})").replace(" ()", "")
        }
        None => String::new(),
    }
}

fn port_file() -> std::path::PathBuf {
    fathom_core::home_dir().join("tray.port")
}

fn serve(listener: TcpListener) {
    for conn in listener.incoming().flatten() {
        std::thread::spawn(move || handle(conn));
    }
}

fn handle(conn: TcpStream) {
    let mut line = String::new();
    let mut r = BufReader::new(&conn);
    if r.read_line(&mut line).is_err() {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
        return;
    };
    // There is deliberately no message that approves anything: approvals only come from the
    // on-screen prompt.
    let reply = match v.get("cmd").and_then(|c| c.as_str()) {
        Some("ping") => serde_json::json!({"ok": true, "pid": std::process::id()}),
        Some("stop") => {
            kill_now("cli stop");
            serde_json::json!({"ok": true})
        }
        Some("quit") => {
            // SAFETY: asking our host window to close (message is posted, thread-safe).
            unsafe { PostMessageW(hw(&HOST), WM_COMMAND, ID_QUIT, 0) };
            serde_json::json!({"ok": true})
        }
        // Visual testing only (needs FATHOM_SHOW_IN_CAPTURE): put the pill in a given state.
        Some("demo") if std::env::var_os("FATHOM_SHOW_IN_CAPTURE").is_some() => {
            let text = v["text"].as_str().unwrap_or("").to_string();
            fathom_core::clear_kill();
            match v["phase"].as_str().unwrap_or("") {
                "working" => status::set(Phase::Working, text),
                "listening" => status::set(Phase::Listening, text),
                "done" => status::set(Phase::Done, text),
                "error" => status::set(Phase::Error, text),
                // SAFETY: posting the tray's own "Ask Fathom" menu command to its host window.
                "ask" => unsafe {
                    PostMessageW(hw(&HOST), WM_COMMAND, ID_ASK, 0);
                },
                "approval" => {
                    std::thread::spawn(move || {
                        use fathom_core::Approver;
                        let yes = PromptApprover.approve(&text);
                        fathom_core::action_log("demo_approval", serde_json::json!({"yes": yes}));
                    });
                }
                _ => status::set(Phase::Idle, ""),
            }
            serde_json::json!({"ok": true})
        }
        Some("status") => {
            let (p, t) = status::get();
            serde_json::json!({"phase": format!("{p:?}"), "text": t, "running": status::is_running()})
        }
        _ => match v.get("argv").and_then(|a| a.as_array()) {
            Some(a) => {
                let argv: Vec<String> = a
                    .iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect();
                let (tx, rx) = mpsc::channel();
                submit(argv, Some(tx));
                serde_json::json!({"exit": rx.recv().unwrap_or(1)})
            }
            None => serde_json::json!({"error": "unknown request"}),
        },
    };
    let mut c = &conn;
    let _ = writeln!(c, "{reply}");
}

fn call(req: &serde_json::Value, wait: Option<Duration>) -> Option<serde_json::Value> {
    let port: u16 = std::fs::read_to_string(port_file())
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(wait).ok()?;
    writeln!(s, "{req}").ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// True when a tray app is running and answering.
pub fn running() -> bool {
    call(
        &serde_json::json!({"cmd": "ping"}),
        Some(Duration::from_millis(500)),
    )
    .is_some()
}

/// Hand a command line to the tray app. `None` when no tray is running.
pub fn forward(argv: &[String]) -> Option<i32> {
    if !running() {
        return None;
    }
    let r = call(&serde_json::json!({"argv": argv}), None)?;
    r.get("exit").and_then(|e| e.as_i64()).map(|e| e as i32)
}

pub fn control(cmd: &str) -> Option<serde_json::Value> {
    call(
        &serde_json::json!({"cmd": cmd}),
        Some(Duration::from_secs(2)),
    )
}

// ---------------------------------------------------------------- entry

pub fn run() -> Result<i32> {
    if running() {
        return Err(anyhow!("Fathom is already running in the tray"));
    }
    // A panic inside a window procedure would abort silently; keep the reason in the log.
    std::panic::set_hook(Box::new(|info| {
        fathom_core::action_log("tray", serde_json::json!({"panic": info.to_string()}));
    }));
    // SAFETY: process-wide DPI mode set once at startup, before any window exists.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    let _ = SOUND_ON.set(Mutex::new(sound::load_settings().master));
    let hk_box = config_hotkey("open", "ctrl+alt+f");
    let hk_kill = config_hotkey("kill", "ctrl+alt+esc");
    let _ = HOTKEY_TEXT.set([hk_box.text.clone(), hk_kill.text.clone()]);

    fathom_core::set_approver(Box::new(PromptApprover));

    let (tx, rx) = mpsc::channel::<Job>();
    let _ = JOBS.set(Mutex::new(tx));
    std::thread::Builder::new()
        .name("fathom-worker".into())
        .spawn(move || worker(rx))?;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::fs::create_dir_all(fathom_core::home_dir())?;
    std::fs::write(port_file(), port.to_string())?;
    std::thread::Builder::new()
        .name("fathom-ipc".into())
        .spawn(move || serve(listener))?;

    register_class("FathomHost", Some(wndproc), null_mut(), false);
    register_class("FathomPill", Some(wndproc), null_mut(), false);
    register_class("FathomBox", Some(wndproc), null_mut(), true);
    register_class("FathomSetup", Some(wndproc), null_mut(), true);

    crate::overlay::install();
    let host = create(0, "FathomHost", WS_POPUP, 0, 0, 0, 0);
    HOST.store(host as usize, Ordering::SeqCst);
    let ex_overlay = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
    let pill = create(ex_overlay, "FathomPill", WS_POPUP, 0, 0, 10, 10);
    let ex_card = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    let boxw = create(ex_card, "FathomBox", WS_POPUP, 0, 0, 10, 10);
    let setupw = create(ex_card, "FathomSetup", WS_POPUP, 0, 0, 10, 10);
    PILL.store(pill as usize, Ordering::SeqCst);
    BOXW.store(boxw as usize, Ordering::SeqCst);
    SETUPW.store(setupw as usize, Ordering::SeqCst);
    // SAFETY: setup calls on windows created above.
    unsafe {
        for h in [pill, boxw, setupw] {
            // Keep the overlay out of every screenshot and screen share.
            let exclude = std::env::var_os("FATHOM_SHOW_IN_CAPTURE").is_none();
            let ok = if exclude {
                SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE)
            } else {
                1 // debug switch: let screenshots see the overlay
            };
            if ok == 0 {
                fathom_core::action_log(
                    "tray",
                    serde_json::json!({"warning": "SetWindowDisplayAffinity failed"}),
                );
            }
        }
        if RegisterHotKey(host, HK_BOX, hk_box.mods, hk_box.vk) == 0 {
            // Taken by another program: try the next free chords and say which one won.
            let mut won = None;
            for alt in ["ctrl+alt+shift+f", "ctrl+alt+shift+space", "ctrl+alt+g"] {
                let h = parse_hotkey(alt).unwrap();
                if RegisterHotKey(host, HK_BOX, h.mods, h.vk) != 0 {
                    won = Some(alt);
                    break;
                }
            }
            eprintln!(
                "warning: hotkey {} is taken by another program; {}",
                hk_box.text,
                match won {
                    Some(a) => format!(
                        "using {a} instead (set \"hotkeys\".\"open\" in config.json to choose)"
                    ),
                    None => "no fallback chord was free either".to_string(),
                }
            );
            fathom_core::action_log(
                "tray",
                serde_json::json!({"open_hotkey_conflict": hk_box.text, "fallback": won}),
            );
        }
        // Push-to-talk: hold to speak, release to send. Falls back to a free chord.
        let hk_ptt = config_hotkey("talk", "ctrl+alt+v");
        let mut ptt_won = (hk_ptt.vk, hk_ptt.text.clone());
        if RegisterHotKey(host, HK_PTT, hk_ptt.mods, hk_ptt.vk) == 0 {
            let mut won = None;
            for alt in ["ctrl+alt+shift+v", "ctrl+alt+b", "ctrl+alt+shift+b"] {
                let h = parse_hotkey(alt).unwrap();
                if RegisterHotKey(host, HK_PTT, h.mods, h.vk) != 0 {
                    won = Some((h.vk, alt.to_string()));
                    break;
                }
            }
            fathom_core::action_log(
                "tray",
                serde_json::json!({"talk_hotkey_conflict": hk_ptt.text, "fallback": won.as_ref().map(|w| &w.1)}),
            );
            ptt_won = won.unwrap_or((0, "none free".to_string()));
        }
        crate::voice::set_ptt_key(ptt_won.0, &ptt_won.1);
        if RegisterHotKey(host, HK_KILL, hk_kill.mods, hk_kill.vk) == 0 {
            eprintln!(
                "warning: hotkey {} is taken by another program",
                hk_kill.text
            );
        }
    }
    status::attach(host as usize);
    if !setup_done() {
        // Shown once: mark it done as soon as it appears, so closing it any way at all
        // (or a crash) never brings it back. The tray menu can reopen it.
        mark_setup_done();
        show_setup();
    }
    add_tray_icon(host);
    spawn_esc_watch();
    crate::voice::start(crate::voice::Hooks {
        submit: Box::new(|t| submit(vec!["do".into(), t], None)),
        kill: Box::new(kill_now),
        running: Box::new(status::is_running),
    });
    fathom_core::action_log(
        "tray",
        serde_json::json!({"started": true, "open_hotkey": hk_box.text, "kill_hotkey": hk_kill.text, "port": port}),
    );
    println!(
        "Fathom is running in the tray. Open: {}   Stop everything: {}   Esc twice also stops. Quit from the tray menu.",
        hk_box.text, hk_kill.text
    );

    // SAFETY: the standard message loop on the thread that created the windows.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnregisterHotKey(host, HK_BOX);
        UnregisterHotKey(host, HK_KILL);
        UnregisterHotKey(host, HK_PTT);
    }
    let _ = std::fs::remove_file(port_file());
    Ok(0)
}
