//! The tray app: owns the agent runtime. Hotkeys, tray icon, status pill, Stop button, input
//! box, kill switch, approval prompts, and a loopback socket the CLI uses to hand work over.
//!
//! Plain Win32 through `windows-sys` (no GUI toolkit): a hidden host window receives hotkeys
//! and tray messages; the pill and Stop button are small topmost windows excluded from screen
//! capture, so Fathom never sees its own overlay and screenshots stay clean.

use crate::sound::{self, Cue};
use crate::status::{self, Phase};
use anyhow::{Result, anyhow};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    ptr::{null, null_mut},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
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
const HK_KILL: i32 = 2;
const TIMER_HIDE: usize = 1;
/// Marks events Fathom injects itself (same value as the input module's marker).
const MARKER: usize = 0x4654_484D;

static HOST: AtomicUsize = AtomicUsize::new(0);
static PILL: AtomicUsize = AtomicUsize::new(0);
static STOPW: AtomicUsize = AtomicUsize::new(0);
static BOXW: AtomicUsize = AtomicUsize::new(0);
static EDIT: AtomicUsize = AtomicUsize::new(0);
static EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
static SCALE: AtomicU32 = AtomicU32::new(100);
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
fn px(v: i32) -> i32 {
    v * SCALE.load(Ordering::SeqCst) as i32 / 100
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
        status::set(Phase::Approval, format!("Waiting for your OK: {what}"));
        cue(Cue::Approval);
        let body = w(&format!(
            "Fathom wants to {what}.\n\nAllow it? Choose No to stop it. Nothing happens until you answer."
        ));
        let title = w("Fathom needs your OK");
        // SAFETY: both strings are NUL-terminated and outlive the call. This thread (the
        // worker) has no window; the box is system-modal and topmost so it cannot be missed.
        let r = unsafe {
            MessageBoxW(
                null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
            )
        };
        let yes = r == IDYES;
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

fn register_class(name: &str, proc_: WNDPROC, bg: HBRUSH, cursor_arrow: bool) {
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

fn create(ex: u32, class: &str, style: u32, x: i32, y: i32, wd: i32, ht: i32) -> HWND {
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

fn phase_color(p: Phase) -> u32 {
    // COLORREF is 0x00BBGGRR.
    match p {
        Phase::Working => 0xBFD42D,   // teal
        Phase::Listening => 0xFAB04F, // blue
        Phase::Approval => 0x24B3F5,  // amber
        Phase::Done => 0x7EC84A,      // green
        Phase::Stopped => 0x6C6CF0,   // red
        Phase::Error => 0x6C6CF0,
        Phase::Idle => 0x999999,
    }
}

fn font() -> HFONT {
    let face = w("Segoe UI");
    // SAFETY: plain GDI font creation.
    unsafe { CreateFontW(-px(15), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

fn text_width(hdc: HDC, s: &[u16]) -> i32 {
    let mut sz = SIZE { cx: 0, cy: 0 };
    // SAFETY: slice pointer and length are valid; sz is a live local.
    unsafe { GetTextExtentPoint32W(hdc, s.as_ptr(), s.len() as i32, &mut sz) };
    sz.cx
}

fn layout_overlays() {
    trace("layout", 0, 0);
    let (phase, text) = status::get();
    let pill = hw(&PILL);
    let stop = hw(&STOPW);
    if phase == Phase::Idle || phase == Phase::Listening && text.is_empty() {
        // SAFETY: hiding our own windows.
        unsafe {
            ShowWindow(pill, SW_HIDE);
            ShowWindow(stop, SW_HIDE);
        }
        return;
    }
    let shown: String = if text.chars().count() > 70 {
        text.chars().take(69).collect::<String>() + "…"
    } else {
        text
    };
    let wide: Vec<u16> = shown.encode_utf16().collect();
    // SAFETY: GDI measurement on our own window's DC; every created object is released.
    unsafe {
        let hdc = GetDC(pill);
        let f = font();
        let old = SelectObject(hdc, f);
        let tw = text_width(hdc, &wide);
        SelectObject(hdc, old);
        DeleteObject(f);
        ReleaseDC(pill, hdc);
        let ht = px(40);
        let wd = tw + px(60);
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let running = status::is_running();
        let stop_w = if running { px(84) } else { 0 };
        let total = wd + if running { px(8) } else { 0 } + stop_w;
        let x = (sw - total) / 2;
        let y = px(18);
        SetWindowPos(
            pill,
            HWND_TOPMOST,
            x,
            y,
            wd,
            ht,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetWindowRgn(pill, CreateRoundRectRgn(0, 0, wd + 1, ht + 1, ht, ht), 1);
        InvalidateRect(pill, null(), 1);
        if running {
            SetWindowPos(
                stop,
                HWND_TOPMOST,
                x + wd + px(8),
                y,
                stop_w,
                ht,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            SetWindowRgn(
                stop,
                CreateRoundRectRgn(0, 0, stop_w + 1, ht + 1, ht, ht),
                1,
            );
            InvalidateRect(stop, null(), 1);
        } else {
            ShowWindow(stop, SW_HIDE);
            // Result states fade away on their own.
            SetTimer(hw(&HOST), TIMER_HIDE, 2200, None);
        }
    }
}

fn paint_pill(hwnd: HWND, is_stop: bool) {
    trace("paint", hwnd as usize, is_stop as u32);
    // SAFETY: BeginPaint/EndPaint pair on our own window; GDI objects are deleted.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        GetClientRect(hwnd, &mut rc);
        let (phase, text) = status::get();
        let bg = CreateSolidBrush(if is_stop { 0x3A3AC8 } else { 0x1C1815 });
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, 1);
        SetTextColor(hdc, 0xF3EFED);
        let f = font();
        let old = SelectObject(hdc, f);
        if is_stop {
            let t = w("■  Stop");
            let mut r2 = rc;
            DrawTextW(
                hdc,
                t.as_ptr(),
                -1,
                &mut r2,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let dot = CreateSolidBrush(phase_color(phase));
            let pen_old = SelectObject(hdc, dot);
            let d = px(10);
            let cy = (rc.bottom - d) / 2;
            Ellipse(hdc, px(18), cy, px(18) + d, cy + d);
            SelectObject(hdc, pen_old);
            DeleteObject(dot);
            let shown: String = if text.chars().count() > 70 {
                text.chars().take(69).collect::<String>() + "…"
            } else {
                text
            };
            let t: Vec<u16> = shown.encode_utf16().collect();
            let mut r2 = RECT { left: px(38), ..rc };
            if t.is_empty() {
                // DrawTextW reads the pointer even for length 0; an empty Vec's is dangling.
                SelectObject(hdc, old);
                DeleteObject(f);
                EndPaint(hwnd, &ps);
                return;
            }
            DrawTextW(
                hdc,
                t.as_ptr(),
                t.len() as i32,
                &mut r2,
                DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        SelectObject(hdc, old);
        DeleteObject(f);
        EndPaint(hwnd, &ps);
    }
}

fn kill_now(why: &str) {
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

fn show_box() {
    let b = hw(&BOXW);
    let e = hw(&EDIT);
    cue(Cue::Listening);
    // SAFETY: operations on our own windows.
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let (wd, ht) = (px(560), px(52));
        SetWindowPos(
            b,
            HWND_TOPMOST,
            (sw - wd) / 2,
            sh / 4,
            wd,
            ht,
            SWP_SHOWWINDOW,
        );
        SetWindowRgn(
            b,
            CreateRoundRectRgn(0, 0, wd + 1, ht + 1, px(16), px(16)),
            1,
        );
        SetWindowPos(
            e,
            null_mut(),
            px(18),
            px(13),
            wd - px(36),
            ht - px(24),
            SWP_NOZORDER,
        );
        SetWindowTextW(e, w("").as_ptr());
        // A hotkey press lets us take the foreground.
        SetForegroundWindow(b);
        SetFocus(e);
    }
}

fn hide_box() {
    // SAFETY: hiding our own window.
    unsafe { ShowWindow(hw(&BOXW), SW_HIDE) };
}

fn submit_from_box() {
    let e = hw(&EDIT);
    let mut buf = vec![0u16; 1024];
    // SAFETY: buffer length passed matches its size.
    let n = unsafe { GetWindowTextW(e, buf.as_mut_ptr(), buf.len() as i32) };
    let text = String::from_utf16_lossy(&buf[..n.max(0) as usize])
        .trim()
        .to_string();
    hide_box();
    if text.is_empty() {
        return;
    }
    submit(vec!["do".into(), text], None);
}

fn submit(argv: Vec<String>, reply: Option<mpsc::Sender<i32>>) {
    if let Some(tx) = JOBS.get() {
        let _ = tx.lock().unwrap().send(Job { argv, reply });
    }
}

unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    trace("edit", h as usize, m);
    if m == WM_KEYDOWN && wp == VK_RETURN as usize {
        submit_from_box();
        return 0;
    }
    if m == WM_KEYDOWN && wp == VK_ESCAPE as usize {
        hide_box();
        return 0;
    }
    if m == WM_CHAR && (wp == 13 || wp == 27) {
        return 0; // no beep
    }
    // SAFETY: forwarding to the original edit control procedure saved at subclass time.
    unsafe {
        CallWindowProcW(
            std::mem::transmute::<isize, WNDPROC>(EDIT_PROC.load(Ordering::SeqCst)),
            h,
            m,
            wp,
            lp,
        )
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
        let log = w("Open action log folder");
        let quit = w("Quit Fathom");
        AppendMenuW(m, MF_STRING, ID_ASK, ask.as_ptr());
        AppendMenuW(m, MF_STRING, ID_STOP, stop.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, null());
        AppendMenuW(m, MF_STRING, ID_SOUNDS, snd.as_ptr());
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
    HOTKEY_TEXT
        .get()
        .map(|t| t[(id - 1) as usize].clone())
        .unwrap_or_default()
}

fn command(id: usize) {
    match id {
        ID_ASK => show_box(),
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
    match m {
        WM_HOTKEY => {
            match wp as i32 {
                HK_BOX => show_box(),
                HK_KILL => kill_now("kill hotkey"),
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
            layout_overlays();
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
        WM_PAINT if id == PILL.load(Ordering::SeqCst) => {
            paint_pill(h, false);
            return 0;
        }
        WM_PAINT if id == STOPW.load(Ordering::SeqCst) => {
            paint_pill(h, true);
            return 0;
        }
        WM_LBUTTONUP if id == STOPW.load(Ordering::SeqCst) => {
            kill_now("stop button");
            return 0;
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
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
    let dpi = unsafe { GetDpiForSystem() };
    SCALE.store(dpi * 100 / 96, Ordering::SeqCst);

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
    register_class("FathomStop", Some(wndproc), null_mut(), true);
    register_class("FathomBox", Some(wndproc), null_mut(), true);

    let host = create(0, "FathomHost", WS_POPUP, 0, 0, 0, 0);
    HOST.store(host as usize, Ordering::SeqCst);
    let ex_overlay = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
    let pill = create(
        ex_overlay | WS_EX_TRANSPARENT,
        "FathomPill",
        WS_POPUP,
        0,
        0,
        10,
        10,
    );
    let stop = create(ex_overlay, "FathomStop", WS_POPUP, 0, 0, 10, 10);
    let boxw = create(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        "FathomBox",
        WS_POPUP,
        0,
        0,
        10,
        10,
    );
    PILL.store(pill as usize, Ordering::SeqCst);
    STOPW.store(stop as usize, Ordering::SeqCst);
    BOXW.store(boxw as usize, Ordering::SeqCst);
    // SAFETY: setup calls on windows created above; the edit class is a system class.
    unsafe {
        for h in [pill, stop, boxw] {
            // Keep the overlay out of every screenshot and screen share.
            let ok = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            if ok == 0 {
                fathom_core::action_log(
                    "tray",
                    serde_json::json!({"warning": "SetWindowDisplayAffinity failed"}),
                );
            }
            SetLayeredWindowAttributes(h, 0, if h == boxw { 245 } else { 232 }, LWA_ALPHA);
        }
        let cls = w("EDIT");
        let edit = CreateWindowExW(
            0,
            cls.as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
            0,
            0,
            10,
            10,
            boxw,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        let f = font();
        SendMessageW(edit, WM_SETFONT, f as usize, 1);
        EDIT.store(edit as usize, Ordering::SeqCst);
        let proc_fn: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT = edit_proc;
        let orig = SetWindowLongPtrW(edit, GWLP_WNDPROC, proc_fn as usize as isize);
        EDIT_PROC.store(orig, Ordering::SeqCst);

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
        if RegisterHotKey(host, HK_KILL, hk_kill.mods, hk_kill.vk) == 0 {
            eprintln!(
                "warning: hotkey {} is taken by another program",
                hk_kill.text
            );
        }
    }
    status::attach(host as usize);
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
    }
    let _ = std::fs::remove_file(port_file());
    Ok(0)
}
