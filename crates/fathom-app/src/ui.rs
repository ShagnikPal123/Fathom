//! Fathom's own screens, drawn with [`crate::gfx`]: the status pill, the ask bar and the
//! first-run setup card. Each function returns the finished canvas plus the clickable areas
//! (in logical units, relative to the canvas) so the Windows shell only has to blit and
//! hit-test. Every state is spelled out in words as well as colour and shape.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::gfx::{Gfx, Rect, Weight::*, rgba};
use crate::status::Phase;
use tiny_skia::PathBuilder;

/// Transparent room around each surface for its shadow.
pub const M: f32 = 28.0;

const INK: u32 = 0xF5F5F7;
const INK2: u32 = 0xA1A1AA;
const SURFACE: u32 = 0x17181C;
const ACCENT: u32 = 0x3B82F6;
const TEAL: u32 = 0x2DD4BF;
const AMBER: u32 = 0xFBBF24;
const GREEN: u32 = 0x4ADE80;
const RED: u32 = 0xF87171;
const STOP_RED: u32 = 0xD93A32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Stop,
    Allow,
    Deny,
    Submit,
    Next,
    Back,
    Close,
    ChoiceLocal,
    ChoiceClaude,
    /// A microphone row on the voice page (0 = Windows default).
    Mic(u8),
    WakeToggle,
    TestMic,
}

pub type Hits = Vec<(Btn, Rect)>;

pub fn hit(hits: &Hits, x: f32, y: f32) -> Option<Btn> {
    hits.iter().find(|(_, r)| r.contains(x, y)).map(|(b, _)| *b)
}

/// Fathom's mark: a depth-sounding disc, teal to blue, with two sonar rings.
pub fn mark(g: &mut Gfx, cx: f32, cy: f32, r: f32) {
    use tiny_skia::{GradientStop, LinearGradient, Paint, Point, SpreadMode, Transform};
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(sh) = LinearGradient::new(
        Point::from_xy(cx - r, cy - r),
        Point::from_xy(cx + r, cy + r),
        vec![
            GradientStop::new(0.0, rgba(0x34E0C8, 1.0)),
            GradientStop::new(1.0, rgba(0x2F62F0, 1.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = sh;
    }
    if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
        g.pm.fill_path(
            &p,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::from_scale(g.scale, g.scale),
            None,
        );
    }
    // Rings and the drop point, white on the gradient.
    for (k, a) in [(0.62, 0.35), (0.38, 0.6)] {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r * k) {
            g.stroke_path(&p, r * 0.11, rgba(0xFFFFFF, a));
        }
    }
    g.fill_circle(cx, cy, r * 0.15, rgba(0xFFFFFF, 0.95));
}

fn panel(g: &mut Gfx, r: Rect, rad: f32) {
    g.shadow(r, rad, 26.0, 10.0, 0.38);
    g.shadow(r, rad, 6.0, 2.0, 0.30);
    g.fill_rrect(r, rad, rgba(SURFACE, 0.93));
    g.fill_rrect_vgrad(r, rad, rgba(0xFFFFFF, 0.07), rgba(0xFFFFFF, 0.0));
    g.stroke_rrect(r, rad, 1.0, rgba(0xFFFFFF, 0.13));
}

fn mic(g: &mut Gfx, cx: f32, cy: f32, c: u32) {
    g.fill_rrect(Rect::new(cx - 3.2, cy - 8.0, 6.4, 11.0), 3.2, rgba(c, 1.0));
    let mut b = PathBuilder::new();
    b.move_to(cx - 6.2, cy - 1.0);
    b.cubic_to(cx - 6.2, cy + 5.5, cx + 6.2, cy + 5.5, cx + 6.2, cy - 1.0);
    if let Some(p) = b.finish() {
        g.stroke_path(&p, 1.6, rgba(c, 1.0));
    }
    g.line(cx, cy + 4.6, cx, cy + 8.0, 1.6, rgba(c, 1.0));
}

fn check(g: &mut Gfx, cx: f32, cy: f32, c: u32) {
    let mut b = PathBuilder::new();
    b.move_to(cx - 5.0, cy + 0.5);
    b.line_to(cx - 1.5, cy + 4.0);
    b.line_to(cx + 5.5, cy - 4.0);
    if let Some(p) = b.finish() {
        g.stroke_path(&p, 2.2, rgba(c, 1.0));
    }
}

fn spinner(g: &mut Gfx, cx: f32, cy: f32, t: f32, c: u32) {
    let n = 12;
    let head = (t * 1.1 * n as f32) as i32;
    for i in 0..n {
        let ang = (i as f32 / n as f32) * std::f32::consts::TAU;
        let age = (head - i).rem_euclid(n) as f32 / n as f32;
        let a = (1.0 - age).powf(1.6).max(0.12);
        let (s, co) = ang.sin_cos();
        g.line(
            cx + s * 5.0,
            cy - co * 5.0,
            cx + s * 9.0,
            cy - co * 9.0,
            2.2,
            rgba(c, a),
        );
    }
}

fn phase_style(p: Phase) -> (&'static str, u32) {
    match p {
        Phase::Working => ("WORKING", TEAL),
        Phase::Listening => ("LISTENING", 0x60A5FA),
        Phase::Approval => ("NEEDS YOUR OK", AMBER),
        Phase::Done => ("DONE", GREEN),
        Phase::Stopped => ("STOPPED", RED),
        Phase::Error => ("COULDN'T FINISH", RED),
        Phase::Idle => ("READY", INK2),
    }
}

fn badge(g: &mut Gfx, cx: f32, cy: f32, p: Phase, t: f32) {
    let (_, c) = phase_style(p);
    g.fill_circle(cx, cy, 16.0, rgba(c, 0.16));
    match p {
        Phase::Working => spinner(g, cx, cy, t, c),
        Phase::Listening => mic(g, cx, cy, c),
        Phase::Approval => {
            g.text_centered(cx, cy + 5.5, "!", 17.0, Semibold, rgba(c, 1.0));
        }
        Phase::Done => check(g, cx, cy, c),
        Phase::Stopped => {
            g.fill_rrect(Rect::new(cx - 5.0, cy - 5.0, 10.0, 10.0), 2.5, rgba(c, 1.0))
        }
        Phase::Error => g.text_centered(cx, cy + 5.5, "!", 17.0, Semibold, rgba(c, 1.0)),
        Phase::Idle => g.fill_circle(cx, cy, 3.5, rgba(c, 1.0)),
    }
}

fn button(g: &mut Gfx, r: Rect, label: &str, fill: u32, ink: u32, hover: bool, ghost: bool) {
    let rad = r.h / 2.0;
    if ghost {
        g.fill_rrect(r, rad, rgba(0xFFFFFF, if hover { 0.16 } else { 0.09 }));
    } else {
        g.fill_rrect(r, rad, rgba(fill, if hover { 1.0 } else { 0.92 }));
        g.fill_rrect_vgrad(r, rad, rgba(0xFFFFFF, 0.14), rgba(0xFFFFFF, 0.0));
    }
    g.text_centered(
        r.x + r.w / 2.0,
        r.y + r.h / 2.0 + 4.7,
        label,
        13.5,
        Semibold,
        rgba(ink, 1.0),
    );
}

/// The status pill. `t` is seconds, for the spinner and the voice bars.
pub fn pill(
    phase: Phase,
    text: &str,
    running: bool,
    approval: bool,
    hover: Option<Btn>,
    t: f32,
    scale: f32,
) -> (Gfx, Hits) {
    let (caption, accent) = phase_style(phase);
    let line = if text.is_empty() {
        match phase {
            Phase::Listening => "Speak or type a task",
            _ => "",
        }
    } else {
        text
    };
    let text_w = Gfx::measure(line, 13.5, Medium)
        .max(Gfx::measure(caption, 11.0, Semibold))
        .min(300.0);
    let btns_w = if approval {
        72.0 + 8.0 + 80.0
    } else if running {
        86.0
    } else if phase == Phase::Listening {
        40.0
    } else {
        0.0
    };
    let w = (54.0 + text_w + 14.0 + btns_w + 12.0).max(200.0);
    let h = 52.0;
    let mut g = Gfx::new(w + 2.0 * M, h + 2.0 * M, scale);
    let r = Rect::new(M, M, w, h);
    panel(&mut g, r, h / 2.0);
    badge(&mut g, M + 10.0 + 16.0, M + h / 2.0, phase, t);
    let tx = M + 54.0;
    if line.is_empty() {
        g.text(
            tx,
            M + h / 2.0 + 4.0,
            caption,
            11.5,
            Semibold,
            rgba(accent, 1.0),
        );
    } else {
        g.text(tx, M + 21.0, caption, 10.5, Semibold, rgba(accent, 1.0));
        let fitted = Gfx::fit(line, 13.5, Medium, 300.0);
        g.text(tx, M + 38.0, &fitted, 13.5, Medium, rgba(INK, 1.0));
    }
    let mut hits: Hits = Vec::new();
    let by = M + (h - 34.0) / 2.0;
    if approval {
        let allow = Rect::new(M + w - 12.0 - 80.0, by, 80.0, 34.0);
        let deny = Rect::new(allow.x - 8.0 - 72.0, by, 72.0, 34.0);
        button(&mut g, deny, "Deny", 0, INK, hover == Some(Btn::Deny), true);
        button(
            &mut g,
            allow,
            "Allow",
            ACCENT,
            0xFFFFFF,
            hover == Some(Btn::Allow),
            false,
        );
        hits.push((Btn::Deny, deny));
        hits.push((Btn::Allow, allow));
    } else if running {
        let stop = Rect::new(M + w - 8.0 - 86.0 + 2.0, by, 82.0, 34.0);
        let hov = hover == Some(Btn::Stop);
        button(&mut g, stop, "", STOP_RED, 0xFFFFFF, hov, false);
        g.fill_rrect(
            Rect::new(stop.x + 15.0, stop.y + 12.0, 10.0, 10.0),
            2.0,
            rgba(0xFFFFFF, 1.0),
        );
        g.text(
            stop.x + 32.0,
            stop.y + 22.0,
            "Stop",
            13.5,
            Semibold,
            rgba(0xFFFFFF, 1.0),
        );
        hits.push((Btn::Stop, stop));
    } else if phase == Phase::Listening {
        for i in 0..5 {
            let lvl = ((t * 7.0 + i as f32 * 1.3).sin() * 0.5 + 0.5) * 0.7 + 0.25;
            let bh = 6.0 + 16.0 * lvl;
            let bx = M + w - 14.0 - 32.0 + i as f32 * 7.0;
            g.fill_rrect(
                Rect::new(bx, M + h / 2.0 - bh / 2.0, 3.6, bh),
                1.8,
                rgba(ACCENT, 1.0),
            );
        }
    }
    (g, hits)
}

/// The ask bar. `caret_on` blinks; `voice` shows the mic as live.
pub fn ask_bar(
    text: &str,
    caret: usize,
    caret_on: bool,
    hover: Option<Btn>,
    scale: f32,
) -> (Gfx, Hits) {
    let (w, h) = (560.0, 60.0);
    let mut g = Gfx::new(w + 2.0 * M, h + 2.0 * M, scale);
    let r = Rect::new(M, M, w, h);
    panel(&mut g, r, h / 2.0);
    mark(&mut g, M + 32.0, M + h / 2.0, 12.0);
    let x0 = M + 58.0;
    let avail = w - 58.0 - 100.0;
    let base = M + h / 2.0 + 5.5;
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    if chars.is_empty() {
        g.text(
            x0,
            base,
            "Ask Fathom to do something",
            16.5,
            Medium,
            rgba(0x8E8E96, 1.0),
        );
        if caret_on {
            g.fill_rrect(
                Rect::new(x0 - 1.0, M + 19.0, 1.8, 22.0),
                0.9,
                rgba(ACCENT, 1.0),
            );
        }
    } else {
        let mut start = 0;
        while start < caret
            && Gfx::measure(
                &chars[start..caret].iter().collect::<String>(),
                16.5,
                Medium,
            ) > avail - 6.0
        {
            start += 1;
        }
        let mut end = chars.len();
        while end > caret
            && Gfx::measure(&chars[start..end].iter().collect::<String>(), 16.5, Medium) > avail
        {
            end -= 1;
        }
        let vis: String = chars[start..end].iter().collect();
        g.text(x0, base, &vis, 16.5, Medium, rgba(INK, 1.0));
        if caret_on {
            let cw = Gfx::measure(
                &chars[start..caret].iter().collect::<String>(),
                16.5,
                Medium,
            );
            g.fill_rrect(
                Rect::new(x0 + cw - 0.5, M + 19.0, 1.8, 22.0),
                0.9,
                rgba(ACCENT, 1.0),
            );
        }
    }
    // Keys, spelled out.
    let chip = Rect::new(M + w - 18.0 - 70.0, M + (h - 30.0) / 2.0, 70.0, 30.0);
    let can = !text.trim().is_empty();
    let hov = hover == Some(Btn::Submit);
    button(
        &mut g,
        chip,
        if can { "Send" } else { "Esc" },
        ACCENT,
        if can { 0xFFFFFF } else { INK2 },
        hov,
        !can,
    );
    (g, vec![(Btn::Submit, chip)])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Brain {
    Local,
    Claude,
}

pub struct SetupState {
    pub page: usize,
    pub brain: Brain,
    pub claude_key: bool,
    pub open_key: String,
    pub kill_key: String,
    pub talk_key: String,
    /// Input device names (the Windows default is always offered first).
    pub mics: Vec<String>,
    /// Selected row: 0 = Windows default, n = `mics[n - 1]`.
    pub mic_sel: usize,
    /// Live input level, 0.0 to 1.0.
    pub level: f32,
    pub wake: bool,
    pub test_msg: String,
    pub test_running: bool,
    pub voice_ok: bool,
}

pub const SETUP_PAGES: usize = 5;
/// The page with the microphone picker and level meter.
pub const VOICE_PAGE: usize = 2;

pub fn setup(s: &SetupState, hover: Option<Btn>, scale: f32) -> (Gfx, Hits) {
    let (w, h) = (460.0, 520.0);
    let mut g = Gfx::new(w + 2.0 * M, h + 2.0 * M, scale);
    let card = Rect::new(M, M, w, h);
    panel(&mut g, card, 26.0);
    let (x, y) = (M + 32.0, M + 34.0);
    let mut hits: Hits = Vec::new();
    let close = Rect::new(M + w - 46.0, M + 14.0, 32.0, 32.0);
    g.line(
        close.x + 11.0,
        close.y + 11.0,
        close.x + 21.0,
        close.y + 21.0,
        1.8,
        rgba(INK2, 1.0),
    );
    g.line(
        close.x + 21.0,
        close.y + 11.0,
        close.x + 11.0,
        close.y + 21.0,
        1.8,
        rgba(INK2, 1.0),
    );
    hits.push((Btn::Close, close));
    mark(&mut g, x + 18.0, y + 18.0, 18.0);
    let (title, sub): (&str, &str) = match s.page {
        0 => (
            "Welcome to Fathom",
            "A quiet helper that works your PC for you. Say or type what you need, and it clicks and types in your apps.",
        ),
        1 => (
            "Choose its brain",
            "Fathom can think on this PC, or ask Claude. You can change this later from the tray icon.",
        ),
        2 => (
            "Voice",
            "Pick your microphone, then hold the talk key to speak, or just say \"Hey Fathom\".",
        ),
        3 => (
            "Your controls",
            "You are always in charge. These keys work from anywhere.",
        ),
        _ => (
            "You're ready",
            "Fathom now lives in the system tray, next to the clock. It stays out of your way until you call it.",
        ),
    };
    let ty = y + 70.0;
    g.text(x, ty, title, 25.0, Semibold, rgba(INK, 1.0));
    // Wrap the subtitle by hand.
    let mut ly = ty + 26.0;
    let mut line = String::new();
    for word in sub.split(' ') {
        let t = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if Gfx::measure(&t, 14.0, Medium) > w - 64.0 {
            g.text(x, ly, &line, 14.0, Medium, rgba(INK2, 1.0));
            ly += 21.0;
            line = word.to_string();
        } else {
            line = t;
        }
    }
    g.text(x, ly, &line, 14.0, Medium, rgba(INK2, 1.0));
    let cy = ly + 28.0;
    let cw = w - 64.0;
    match s.page {
        0 => {
            for (i, (a, b)) in [
                (
                    "Speak or type",
                    "Ask in plain words, like \"open Notepad and type hello\".",
                ),
                (
                    "Quiet by design",
                    "A small pill shows progress. It never covers your work.",
                ),
                (
                    "Asks before risky steps",
                    "Sending, deleting, buying and installing need your OK.",
                ),
            ]
            .iter()
            .enumerate()
            {
                let r = Rect::new(x, cy + i as f32 * 74.0, cw, 62.0);
                g.fill_rrect(r, 16.0, rgba(0xFFFFFF, 0.06));
                g.fill_circle(r.x + 26.0, r.y + 31.0, 11.0, rgba(ACCENT, 0.2));
                g.text_centered(
                    r.x + 26.0,
                    r.y + 36.0,
                    &(i + 1).to_string(),
                    12.5,
                    Semibold,
                    rgba(ACCENT, 1.0),
                );
                g.text(r.x + 52.0, r.y + 26.0, a, 14.5, Semibold, rgba(INK, 1.0));
                let fb = Gfx::fit(b, 12.5, Medium, cw - 66.0);
                g.text(r.x + 52.0, r.y + 46.0, &fb, 12.5, Medium, rgba(INK2, 1.0));
            }
        }
        1 => {
            let opts = [
                (
                    Btn::ChoiceLocal,
                    Brain::Local,
                    "On this PC",
                    "Recommended",
                    "Private and fast. Nothing leaves your computer. No account needed.",
                ),
                (
                    Btn::ChoiceClaude,
                    Brain::Claude,
                    "Claude",
                    "Optional",
                    "Smarter on hard tasks. Needs an Anthropic key and sends screen text online.",
                ),
            ];
            for (i, (btn, b, name, tag, desc)) in opts.iter().enumerate() {
                let r = Rect::new(x, cy + i as f32 * 118.0, cw, 106.0);
                let sel = s.brain == *b;
                g.fill_rrect(
                    r,
                    18.0,
                    rgba(0xFFFFFF, if hover == Some(*btn) { 0.10 } else { 0.06 }),
                );
                if sel {
                    g.stroke_rrect(r, 18.0, 2.0, rgba(ACCENT, 1.0));
                }
                g.text(r.x + 18.0, r.y + 30.0, name, 16.0, Semibold, rgba(INK, 1.0));
                let tw = Gfx::measure(tag, 10.5, Semibold);
                let tg = Rect::new(
                    r.x + 18.0 + Gfx::measure(name, 16.0, Semibold) + 10.0,
                    r.y + 16.0,
                    tw + 14.0,
                    20.0,
                );
                g.fill_rrect(
                    tg,
                    10.0,
                    rgba(if *b == Brain::Local { GREEN } else { INK2 }, 0.18),
                );
                g.text(
                    tg.x + 7.0,
                    tg.y + 14.0,
                    tag,
                    10.5,
                    Semibold,
                    rgba(if *b == Brain::Local { GREEN } else { INK2 }, 1.0),
                );
                // Wrap desc in two lines.
                let mut l1 = String::new();
                let mut l2 = String::new();
                for word in desc.split(' ') {
                    let t = if l1.is_empty() {
                        word.to_string()
                    } else {
                        format!("{l1} {word}")
                    };
                    if l2.is_empty() && Gfx::measure(&t, 12.5, Medium) <= cw - 40.0 {
                        l1 = t;
                    } else {
                        l2 = if l2.is_empty() {
                            word.to_string()
                        } else {
                            format!("{l2} {word}")
                        };
                    }
                }
                g.text(r.x + 18.0, r.y + 54.0, &l1, 12.5, Medium, rgba(INK2, 1.0));
                g.text(r.x + 18.0, r.y + 72.0, &l2, 12.5, Medium, rgba(INK2, 1.0));
                if *b == Brain::Claude {
                    let (label, c) = if s.claude_key {
                        ("Key found", GREEN)
                    } else {
                        ("No key found yet (set ANTHROPIC_API_KEY)", AMBER)
                    };
                    g.text(r.x + 18.0, r.y + 94.0, label, 11.5, Semibold, rgba(c, 1.0));
                }
                if sel {
                    g.fill_circle(r.x + cw - 26.0, r.y + 28.0, 11.0, rgba(ACCENT, 1.0));
                    check(&mut g, r.x + cw - 26.0, r.y + 28.0, 0xFFFFFF);
                    g.text(
                        r.x + cw - 46.0 - Gfx::measure("Selected", 11.5, Semibold),
                        r.y + 33.0,
                        "Selected",
                        11.5,
                        Semibold,
                        rgba(ACCENT, 1.0),
                    );
                }
                hits.push((*btn, r));
            }
        }
        VOICE_PAGE => {
            if !s.voice_ok {
                g.text(
                    x,
                    cy + 20.0,
                    "Voice isn't included in this build.",
                    13.0,
                    Medium,
                    rgba(AMBER, 1.0),
                );
            } else {
                // Microphone rows: the Windows default first, then up to three devices.
                let n = (s.mics.len() + 1).min(4);
                for i in 0..n {
                    let r = Rect::new(x, cy + i as f32 * 36.0, cw, 32.0);
                    let sel = s.mic_sel == i;
                    let hov = hover == Some(Btn::Mic(i as u8));
                    g.fill_rrect(r, 12.0, rgba(0xFFFFFF, if hov { 0.10 } else { 0.06 }));
                    if sel {
                        g.stroke_rrect(r, 12.0, 2.0, rgba(ACCENT, 1.0));
                    }
                    let name = if i == 0 {
                        "Windows default microphone".to_string()
                    } else {
                        Gfx::fit(&s.mics[i - 1], 12.5, Medium, cw - 70.0)
                    };
                    g.text(
                        r.x + 14.0,
                        r.y + 20.5,
                        &name,
                        12.5,
                        Semibold,
                        rgba(INK, 1.0),
                    );
                    if sel {
                        g.fill_circle(r.x + cw - 20.0, r.y + 16.0, 8.0, rgba(ACCENT, 1.0));
                        check(&mut g, r.x + cw - 20.0, r.y + 16.0, 0xFFFFFF);
                    }
                    hits.push((Btn::Mic(i as u8), r));
                }
                // Level meter.
                let my = cy + n as f32 * 36.0 + 6.0;
                g.text(x, my + 9.0, "Level", 11.5, Semibold, rgba(INK2, 1.0));
                let bar = Rect::new(x + 48.0, my + 1.0, cw - 48.0, 9.0);
                g.fill_rrect(bar, 4.5, rgba(0xFFFFFF, 0.10));
                let lw = (bar.w * s.level.clamp(0.0, 1.0)).max(0.0);
                if lw > 4.0 {
                    g.fill_rrect(
                        Rect::new(bar.x, bar.y, lw, bar.h),
                        4.5,
                        rgba(if s.level > 0.92 { AMBER } else { GREEN }, 1.0),
                    );
                }
                // Test button and its message.
                let ty2 = my + 24.0;
                let tb = Rect::new(x, ty2, 112.0, 32.0);
                button(
                    &mut g,
                    tb,
                    if s.test_running {
                        "Listening…"
                    } else {
                        "Test mic"
                    },
                    0,
                    INK,
                    hover == Some(Btn::TestMic),
                    true,
                );
                hits.push((Btn::TestMic, tb));
                let msg = if s.test_msg.is_empty() {
                    "2 s quiet, then say a sentence".to_string()
                } else {
                    Gfx::fit(&s.test_msg, 11.5, Medium, cw - 124.0)
                };
                g.text(x + 124.0, ty2 + 20.0, &msg, 11.5, Medium, rgba(INK2, 1.0));
                // Hands-free toggle.
                let wr = Rect::new(x, ty2 + 42.0, cw, 36.0);
                let whov = hover == Some(Btn::WakeToggle);
                g.fill_rrect(wr, 12.0, rgba(0xFFFFFF, if whov { 0.10 } else { 0.06 }));
                g.text(
                    wr.x + 14.0,
                    wr.y + 23.0,
                    "Hands-free: say \"Hey Fathom\"",
                    12.5,
                    Semibold,
                    rgba(INK, 1.0),
                );
                let sw = Rect::new(wr.x + cw - 54.0, wr.y + 8.0, 40.0, 20.0);
                g.fill_rrect(
                    sw,
                    10.0,
                    rgba(
                        if s.wake { ACCENT } else { 0xFFFFFF },
                        if s.wake { 1.0 } else { 0.2 },
                    ),
                );
                let kx = if s.wake { sw.x + 30.0 } else { sw.x + 10.0 };
                g.fill_circle(kx, sw.y + 10.0, 8.0, rgba(0xFFFFFF, 1.0));
                hits.push((Btn::WakeToggle, wr));
            }
        }
        3 => {
            let rows = [
                (s.open_key.as_str(), "Open the ask bar"),
                (s.talk_key.as_str(), "Hold to talk, release to send"),
                (s.kill_key.as_str(), "Stop everything, instantly"),
                ("Esc  Esc", "Press Escape twice to stop"),
                ("Stop button", "Always on the pill while Fathom works"),
            ];
            for (i, (k, d)) in rows.iter().enumerate() {
                let r = Rect::new(x, cy + i as f32 * 50.0, cw, 44.0);
                g.fill_rrect(r, 14.0, rgba(0xFFFFFF, 0.06));
                let kt = pretty_key(k);
                let kw = Gfx::measure(&kt, 12.5, Semibold) + 20.0;
                let kr = Rect::new(r.x + 12.0, r.y + 7.0, kw, 30.0);
                g.fill_rrect(kr, 9.0, rgba(0xFFFFFF, 0.12));
                g.text(
                    kr.x + 10.0,
                    kr.y + 19.5,
                    &kt,
                    12.5,
                    Semibold,
                    rgba(INK, 1.0),
                );
                g.text(
                    kr.x + kw + 12.0,
                    r.y + 27.0,
                    d,
                    13.0,
                    Medium,
                    rgba(INK2, 1.0),
                );
            }
        }
        _ => {
            g.fill_circle(M + w / 2.0, cy + 40.0, 34.0, rgba(GREEN, 0.16));
            check(&mut g, M + w / 2.0, cy + 40.0, GREEN);
            g.text_centered(
                M + w / 2.0,
                cy + 112.0,
                "Try it: press the open key and type",
                13.5,
                Medium,
                rgba(INK2, 1.0),
            );
            g.text_centered(
                M + w / 2.0,
                cy + 136.0,
                "\"open Notepad and type hello\"",
                15.0,
                Semibold,
                rgba(INK, 1.0),
            );
        }
    }
    // Footer.
    let fy = M + h - 66.0;
    let step = format!("Step {} of {}", s.page + 1, SETUP_PAGES);
    g.text(x, fy + 26.0, &step, 12.0, Medium, rgba(INK2, 1.0));
    for i in 0..SETUP_PAGES {
        let on = i == s.page;
        g.fill_rrect(
            Rect::new(
                x + 70.0 + i as f32 * 14.0,
                fy + 20.0,
                if on { 10.0 } else { 6.0 },
                6.0,
            ),
            3.0,
            rgba(
                if on { ACCENT } else { 0xFFFFFF },
                if on { 1.0 } else { 0.25 },
            ),
        );
    }
    let next_label = if s.page + 1 == SETUP_PAGES {
        "Finish"
    } else {
        "Continue"
    };
    let next = Rect::new(M + w - 32.0 - 112.0, fy + 6.0, 112.0, 40.0);
    button(
        &mut g,
        next,
        next_label,
        ACCENT,
        0xFFFFFF,
        hover == Some(Btn::Next),
        false,
    );
    hits.push((Btn::Next, next));
    if s.page > 0 {
        let back = Rect::new(next.x - 8.0 - 84.0, fy + 6.0, 84.0, 40.0);
        button(&mut g, back, "Back", 0, INK, hover == Some(Btn::Back), true);
        hits.push((Btn::Back, back));
    }
    (g, hits)
}

fn pretty_key(k: &str) -> String {
    k.split('+')
        .map(|p| {
            let p = p.trim();
            let mut c = p.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}
