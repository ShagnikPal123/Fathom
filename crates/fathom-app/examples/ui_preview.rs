//! Renders every Fathom screen to PNG so the design can be checked without Windows.
//! `cargo run -p fathom-app --example ui_preview -- out_dir`
#[path = "../src/gfx.rs"]
#[allow(dead_code)]
mod gfx;
#[path = "../src/status.rs"]
#[allow(dead_code)]
mod status;
#[path = "../src/ui.rs"]
#[allow(dead_code)]
mod ui;

use status::Phase;
use ui::{Brain, SetupState};

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    std::fs::create_dir_all(&dir).unwrap();
    let s = 2.0;
    let save = |g: &gfx::Gfx, n: &str| g.pm.save_png(format!("{dir}/{n}.png")).unwrap();
    let t = "Open Notepad and type hello";
    for (n, ph, running, appr) in [
        ("pill-working", Phase::Working, true, false),
        ("pill-listening", Phase::Listening, false, false),
        ("pill-approval", Phase::Approval, true, true),
        ("pill-done", Phase::Done, false, false),
        ("pill-stopped", Phase::Stopped, false, false),
        ("pill-error", Phase::Error, false, false),
    ] {
        let txt = match ph {
            Phase::Listening => "",
            Phase::Approval => "Click Delete in Downloads",
            Phase::Done => "Typed hello in Notepad",
            Phase::Stopped => "Stopped by you",
            Phase::Error => "Notepad did not respond",
            _ => t,
        };
        let (g, _) = ui::pill(ph, txt, running, appr, None, 0.4, s);
        save(&g, n);
    }
    let (g, _) = ui::ask_bar("", 0, true, None, s);
    save(&g, "ask-empty");
    let (g, _) = ui::ask_bar(t, t.len(), true, None, s);
    save(&g, "ask-typed");
    for page in 0..ui::SETUP_PAGES {
        let st = SetupState {
            page,
            brain: Brain::Local,
            claude_key: false,
            open_key: "ctrl+alt+f".into(),
            kill_key: "ctrl+alt+esc".into(),
            talk_key: "ctrl+alt+v".into(),
            mics: vec![
                "Headset Microphone (DualSense Wireless Controller)".into(),
                "Microphone Array (Realtek Audio)".into(),
            ],
            mic_sel: 0,
            level: 0.55,
            wake: true,
            test_msg: String::new(),
            test_running: false,
            voice_ok: true,
        };
        let (g, _) = ui::setup(&st, None, s);
        save(&g, &format!("setup-{}", page + 1));
    }
}
