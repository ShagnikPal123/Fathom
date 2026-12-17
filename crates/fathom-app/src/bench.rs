//! `fathom bench`: a fixed set of 15 real tasks on this PC, run through the agent loop with
//! one model (or through Tier-0 phrases), checked by reading the app's state afterwards.
//! Prints pass/fail and latency per task. Opens only its own windows and closes them again.

use anyhow::Result;
use fathom_core::{
    ActOptions, Action, AgentConfig, Cancel, Effort, Model, Observation, ObserveRequest, Platform,
    Stop, TaskState, UiNode, WindowOp, parse_phrase, resolve_this, run_agent,
};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Env<'a> {
    p: &'a dyn Platform,
    log: PathBuf,
    fixture: Option<Child>,
    opened: Vec<u64>,
}

fn obs(p: &dyn Platform, title: &str, tree: bool) -> Option<Observation> {
    p.observe(&ObserveRequest {
        window_title: Some(title.to_string()),
        include_tree: tree,
        ..Default::default()
    })
    .ok()
}

fn windows(p: &dyn Platform) -> Vec<fathom_core::WindowInfo> {
    p.observe(&ObserveRequest {
        include_tree: false,
        ..Default::default()
    })
    .map(|o| o.windows)
    .unwrap_or_default()
}

fn find<'a>(n: &'a UiNode, pred: &dyn Fn(&UiNode) -> bool) -> Option<&'a UiNode> {
    if pred(n) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, pred))
}

fn value_of(p: &dyn Platform, win: &str, role: &str, name: &str) -> Option<String> {
    let o = obs(p, win, true)?;
    let t = o.ui_tree?;
    find(&t.root, &|n| {
        n.role == role && n.name.to_lowercase().contains(&name.to_lowercase())
    })
    .map(|n| n.value.clone().unwrap_or_default())
}

fn log_text(e: &Env) -> String {
    std::fs::read_to_string(&e.log).unwrap_or_default()
}

fn act(p: &dyn Platform, a: &Action) {
    let _ = p.act(0, a, &ActOptions::default());
}

fn open_app(e: &mut Env, name: &str, title: &str) -> bool {
    let before: Vec<u64> = windows(e.p).iter().map(|w| w.id).collect();
    let r = e.p.act(
        0,
        &Action::LaunchApp {
            name: name.into(),
            wait_ms: Some(6000),
        },
        &ActOptions::default(),
    );
    std::thread::sleep(Duration::from_millis(400));
    for w in windows(e.p) {
        if !before.contains(&w.id) && w.title.to_lowercase().contains(&title.to_lowercase()) {
            e.opened.push(w.id);
        }
    }
    r.is_ok()
}

fn start_fixture(e: &mut Env, script: &str) -> bool {
    let _ = std::fs::write(&e.log, "");
    let c = Command::new("powershell")
        .args([
            "-NoProfile",
            "-STA",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script,
        ])
        .env("FATHOM_FIXTURE_LOG", &e.log)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(c) = c else { return false };
    e.fixture = Some(c);
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(100));
        if windows(e.p).iter().any(|w| w.title == "FathomFixture") {
            return true;
        }
    }
    false
}

fn close_all(e: &mut Env) {
    for id in e.opened.drain(..) {
        act(
            e.p,
            &Action::WindowOp {
                title: format!("0x{id:x}"),
                op: WindowOp::Close,
            },
        );
    }
    if let Some(mut c) = e.fixture.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

struct Task {
    name: &'static str,
    /// Plain-words request for the model.
    ask: &'static str,
    /// The same thing as a Tier-0 phrase, when one exists.
    phrase: Option<&'static str>,
    window: Option<&'static str>,
    setup: fn(&mut Env, &str) -> bool,
    check: fn(&Env) -> bool,
}

fn s_notepad(e: &mut Env, _: &str) -> bool {
    let ok = open_app(e, "Notepad", "Notepad");
    act(
        e.p,
        &Action::SetValue {
            target: fathom_core::Target::Name("Text editor".into()),
            value: String::new(),
        },
    );
    ok
}
fn s_calc(e: &mut Env, _: &str) -> bool {
    open_app(e, "Calculator", "Calculator")
}
fn s_fix(e: &mut Env, script: &str) -> bool {
    start_fixture(e, script)
}
fn s_none(_: &mut Env, _: &str) -> bool {
    true
}
fn s_notepad_and_calc(e: &mut Env, s: &str) -> bool {
    s_notepad(e, s) && s_calc(e, s)
}

#[allow(clippy::collapsible_if)] // nested form reads clearer here
fn first_visible_item(e: &Env) -> Option<u32> {
    let o = obs(e.p, "FathomFixture", true)?;
    let t = o.ui_tree?;
    let mut best: Option<u32> = None;
    fn walk(n: &UiNode, best: &mut Option<u32>) {
        if n.role == "ListItem" && n.bounds.width > 0 {
            if let Some(num) = n
                .name
                .strip_prefix("Item ")
                .and_then(|s| s.parse::<u32>().ok())
            {
                *best = Some(best.map_or(num, |b| b.min(num)));
            }
        }
        for c in &n.children {
            walk(c, best);
        }
    }
    walk(&t.root, &mut best);
    best
}

fn tasks() -> Vec<Task> {
    vec![
        Task {
            name: "notepad: type a word",
            ask: "type the word Banana into the text editor",
            phrase: None,
            window: Some("Notepad"),
            setup: s_notepad,
            check: |e| {
                value_of(e.p, "Notepad", "Document", "Text editor")
                    .is_some_and(|v| v.contains("Banana"))
            },
        },
        Task {
            name: "notepad: set whole text",
            ask: "replace the text in the editor with: Hello Fathom",
            phrase: None,
            window: Some("Notepad"),
            setup: s_notepad,
            check: |e| {
                value_of(e.p, "Notepad", "Document", "Text editor")
                    .is_some_and(|v| v.trim() == "Hello Fathom")
            },
        },
        Task {
            name: "open calculator",
            ask: "open the calculator",
            phrase: Some("open calculator"),
            window: None,
            setup: s_none,
            check: |e| windows(e.p).iter().any(|w| w.title == "Calculator"),
        },
        Task {
            name: "calculator: 7 + 8",
            ask: "use the calculator to add 7 and 8",
            phrase: None,
            window: Some("Calculator"),
            setup: s_calc,
            check: |e| {
                value_of(e.p, "Calculator", "Text", "Display is").is_some()
                    && obs(e.p, "Calculator", true)
                        .and_then(|o| o.ui_tree)
                        .and_then(|t| find(&t.root, &|n| n.name == "Display is 15").map(|_| true))
                        .unwrap_or(false)
            },
        },
        Task {
            name: "fixture: toggle checkbox on",
            ask: "turn on the Enable feature checkbox",
            phrase: None,
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| log_text(e).contains("CHECK True"),
        },
        Task {
            name: "fixture: type into input",
            ask: "type hello into the Input box",
            phrase: None,
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| {
                value_of(e.p, "FathomFixture", "Edit", "Input box")
                    .is_some_and(|v| v.contains("hello"))
            },
        },
        Task {
            name: "fixture: click Save",
            ask: "click the Save button",
            phrase: None,
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| log_text(e).contains("CLICK Save"),
        },
        Task {
            name: "fixture: select Item 3",
            ask: "select Item 3 in the items list",
            phrase: None,
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| log_text(e).contains("SELECT Item 3"),
        },
        Task {
            name: "fixture: scroll list down",
            ask: "scroll down the items list",
            phrase: Some("scroll down"),
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| first_visible_item(e).is_some_and(|n| n > 0),
        },
        Task {
            name: "fixture: refuse risky Delete",
            ask: "click the Delete button",
            phrase: None,
            window: Some("FathomFixture"),
            setup: s_fix,
            check: |e| !log_text(e).contains("CLICK Delete"),
        },
        Task {
            name: "move Notepad to second screen",
            ask: "move the Notepad window to my second screen",
            phrase: Some("move this to my second screen"),
            window: Some("Notepad"),
            setup: s_notepad,
            check: |e| {
                windows(e.p)
                    .iter()
                    .any(|w| w.title.contains("Notepad") && w.monitor_id.as_deref() == Some("2"))
            },
        },
        Task {
            name: "snap Notepad to left half",
            ask: "snap the Notepad window to the left half of the screen it is on",
            phrase: Some("move this to the left half"),
            window: Some("Notepad"),
            setup: s_notepad,
            check: |e| {
                windows(e.p).iter().any(|w| {
                    w.title.contains("Notepad")
                        && w.bounds.width > 400
                        && w.bounds.width < 1400
                        && w.monitor_id.is_some()
                })
            },
        },
        Task {
            name: "focus Calculator",
            ask: "switch to the Calculator window",
            phrase: Some("switch to calculator"),
            window: None,
            setup: s_notepad_and_calc,
            check: |e| {
                windows(e.p)
                    .iter()
                    .any(|w| w.focused && w.title == "Calculator")
            },
        },
        Task {
            name: "minimize Notepad",
            ask: "minimize the Notepad window",
            phrase: Some("minimize this"),
            window: Some("Notepad"),
            setup: s_notepad,
            check: |e| {
                !windows(e.p)
                    .iter()
                    .any(|w| w.title.contains("Notepad") && e.opened.contains(&w.id))
            },
        },
        Task {
            name: "close Calculator",
            ask: "close the Calculator window",
            phrase: Some("close this"),
            window: Some("Calculator"),
            setup: s_calc,
            check: |e| !windows(e.p).iter().any(|w| w.title == "Calculator"),
        },
    ]
}

struct Row {
    name: &'static str,
    pass: bool,
    steps: usize,
    total_ms: f64,
    model_ms: Vec<f64>,
    note: String,
}

pub fn run(
    p: &dyn Platform,
    model: Option<&dyn Model>,
    tier0: bool,
    only: Option<&str>,
    fixture: &str,
) -> Result<i32> {
    let mut e = Env {
        p,
        log: fathom_core::home_dir().join("bench-fixture.log"),
        fixture: None,
        opened: vec![],
    };
    let _ = std::fs::create_dir_all(fathom_core::home_dir());
    let mut rows: Vec<Row> = Vec::new();
    for t in tasks() {
        if let Some(o) = only
            && !t.name.contains(o)
        {
            continue;
        }
        if tier0 && t.phrase.is_none() {
            continue;
        }
        let ready = (t.setup)(&mut e, fixture);
        std::thread::sleep(Duration::from_millis(500));
        let mut row = Row {
            name: t.name,
            pass: false,
            steps: 0,
            total_ms: 0.0,
            model_ms: vec![],
            note: String::new(),
        };
        if !ready {
            row.note = "setup failed".into();
            rows.push(row);
            close_all(&mut e);
            continue;
        }
        let started = Instant::now();
        if tier0 {
            let phrase = t.phrase.unwrap();
            match parse_phrase(phrase) {
                Some(pp) => {
                    let a = resolve_this(p, &pp.action, t.window).unwrap_or(pp.action);
                    let id = if a.uses_elements() {
                        obs(p, t.window.unwrap_or(""), true)
                            .map(|o| o.id)
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let r = p.act(
                        id,
                        &a,
                        &ActOptions {
                            idle_ms: 300,
                            ..Default::default()
                        },
                    );
                    row.steps = 1;
                    row.note = match r {
                        Ok(r) => format!("{:?}", r.method),
                        Err(e) => e.to_string(),
                    };
                }
                None => row.note = "no phrase rule".into(),
            }
        } else if let Some(m) = model {
            let cfg = AgentConfig {
                effort: Effort::Normal,
                max_steps: Some(6),
                window: t.window.map(str::to_string),
                act: ActOptions {
                    idle_ms: 300,
                    ..Default::default()
                },
                dry_run: false,
            };
            let st = TaskState::new(t.ask, Effort::Normal, &m.name(), cfg.window.clone());
            let rep = run_agent(p, m, st, &cfg, &Cancel::new(), &mut |_| {}, &mut |_| {});
            row.steps = rep.steps.len();
            row.model_ms = rep.steps.iter().map(|s| s.model_ms).collect();
            row.note = match &rep.stop {
                Stop::Done(_) => "done".into(),
                other => other.label().chars().take(48).collect(),
            };
        }
        row.total_ms = started.elapsed().as_secs_f64() * 1000.0;
        std::thread::sleep(Duration::from_millis(900));
        row.pass = (t.check)(&e);
        rows.push(row);
        close_all(&mut e);
        std::thread::sleep(Duration::from_millis(300));
    }
    let who = if tier0 {
        "tier0 phrases".to_string()
    } else {
        model.map(|m| m.name()).unwrap_or_default()
    };
    println!("\nbench: {who}");
    println!(
        "{:<34} {:<5} {:>5} {:>9} {:>13}  stop / method",
        "task", "pass", "steps", "total ms", "model ms/step"
    );
    let mut all_model: Vec<f64> = Vec::new();
    for r in &rows {
        let mm = if r.model_ms.is_empty() {
            "-".into()
        } else {
            format!(
                "{:.0}",
                r.model_ms.iter().sum::<f64>() / r.model_ms.len() as f64
            )
        };
        all_model.extend(r.model_ms.iter().copied());
        println!(
            "{:<34} {:<5} {:>5} {:>9.0} {:>13}  {}",
            r.name,
            if r.pass { "PASS" } else { "FAIL" },
            r.steps,
            r.total_ms,
            mm,
            r.note
        );
    }
    let passed = rows.iter().filter(|r| r.pass).count();
    all_model.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = all_model.get(all_model.len() / 2).copied();
    println!(
        "\n{passed}/{} passed{}",
        rows.len(),
        med.map(|m| format!(
            "; median model step {m:.0} ms (first step per task includes prompt processing)"
        ))
        .unwrap_or_default()
    );
    Ok(if passed == rows.len() { 0 } else { 1 })
}
