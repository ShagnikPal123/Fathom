use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand};
use fathom_core::{
    ActError, ActOptions, Action, Direction, ObserveRequest, Platform, Side, Target, WindowOp,
    format_monitors, format_outline, format_windows, resolve_monitor,
};
use std::path::PathBuf;

mod bench;
#[cfg_attr(not(feature = "voice"), allow(dead_code))]
mod dictate;
mod doctor;
mod gfx;
#[cfg(windows)]
mod overlay;
mod runner;
mod shapes;
mod sound;
mod status;
#[cfg(windows)]
mod tray;
mod ui;
#[cfg(windows)]
mod voice;

#[derive(Parser)]
#[command(
    name = "fathom",
    about = "Fathom: see the screen and act on it, quietly, without taking over the mouse"
)]
struct Cli {
    /// Run here even when the tray app is running.
    #[arg(long, global = true)]
    local: bool,
    /// Only act on this app (process name or title fragment).
    #[arg(long, global = true)]
    only_app: Option<String>,
    /// Only act on this display (id, as shown by `fathom monitors`).
    #[arg(long, global = true)]
    only_display: Option<String>,
    /// Teach-me mode: point at what to click or type instead of doing it.
    #[arg(long, global = true)]
    teach: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

/// Flags shared by every command that acts.
#[derive(Args, Clone)]
struct ActFlags {
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
    /// Use simulated input even when a quieter method exists (for testing the fallback).
    #[arg(long)]
    force_input: bool,
    /// Skip UI Automation patterns so the window-message fallbacks run (for testing them).
    #[arg(long)]
    no_uia: bool,
    /// Milliseconds without physical input required before simulated input runs.
    #[arg(long, default_value_t = 1500)]
    idle_ms: u64,
    /// How long to wait for that idle period before giving up.
    #[arg(long, default_value_t = 10_000)]
    idle_wait_ms: u64,
    /// Glide the real cursor to its target over this many milliseconds (0 = jump). Only
    /// matters when simulated input is used.
    #[arg(long, default_value_t = 0)]
    pointer_ms: u64,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run Fathom in the tray: hotkeys, status pill, Stop button, approval prompts.
    Tray,
    /// Stop whatever the tray app is doing right now.
    Stop,
    /// Check this PC and the setup.
    Doctor,
    /// Do what a request says: instant phrases first, then the model loop.
    Do {
        /// What you want, in plain words ("open notes", "move this to my second screen", ...).
        request: String,
        /// local (default) | openai | claude
        #[arg(long)]
        model: Option<String>,
        /// Model name for openai/claude (e.g. claude-sonnet-5-5).
        #[arg(long)]
        model_name: Option<String>,
        /// instant | normal | deep
        #[arg(long, default_value = "normal")]
        effort: String,
        /// Plan the first step and print it without acting.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        max_steps: Option<u32>,
        /// Window the request is about (default: the foreground window).
        #[arg(long)]
        window: Option<String>,
        /// Do not read or write habit memory.
        #[arg(long)]
        no_memory: bool,
        /// Never ask a model to guess an unknown app name.
        #[arg(long)]
        no_model_fallback: bool,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Resume the last interrupted `fathom do` task from its saved state.
    Continue {
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        model_name: Option<String>,
        #[arg(long)]
        max_steps: Option<u32>,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Run 15 real tasks on this PC and print a pass/fail + latency table.
    Bench {
        /// local (default) | openai | claude
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        model_name: Option<String>,
        /// Run the Tier-0 phrase versions instead of using a model.
        #[arg(long)]
        tier0: bool,
        /// Only tasks whose name contains this.
        #[arg(long)]
        only: Option<String>,
        /// Path of the test-window script.
        #[arg(long, default_value = "tools/fixture.ps1")]
        fixture: String,
    },
    /// Habit memory: show | forget [phrase] | export [file] | teach <phrase> <meaning>
    Memory { action: String, args: Vec<String> },
    /// The installed-app index: list it, rebuild it (--refresh) or test a name (--find).
    Apps {
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        find: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// List monitors and their layout relative to the primary.
    Monitors {
        #[arg(long)]
        json: bool,
        /// Resolve a phrase like "second screen" or "left monitor" to a monitor.
        #[arg(long)]
        resolve: Option<String>,
    },
    /// List visible top-level windows.
    Windows {
        #[arg(long)]
        json: bool,
    },
    /// Print the UI Automation tree of a window, optionally with a screenshot.
    Observe {
        /// Window title substring (default: the foreground window).
        #[arg(long)]
        window: Option<String>,
        #[arg(long, default_value_t = 12)]
        depth: usize,
        #[arg(long, default_value_t = 2000)]
        max_nodes: usize,
        /// Time budget for the tree walk, in milliseconds.
        #[arg(long, default_value_t = 3000)]
        budget_ms: u64,
        #[arg(long)]
        json: bool,
        /// Write a PNG screenshot here.
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Screenshot this monitor id instead of the target window.
        #[arg(long)]
        monitor: Option<String>,
        /// Skip the UI tree (monitors, windows, screenshot only).
        #[arg(long)]
        no_tree: bool,
    },
    /// Open an app by (fuzzy) name, or a file, folder or URL, and wait for its window.
    Open {
        app: String,
        /// How long to wait for the window, in milliseconds.
        #[arg(long, default_value_t = 8000)]
        wait_ms: u64,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Type text into a window (UI Automation first, keystrokes last).
    Type {
        text: String,
        /// Window title substring (default: the foreground window).
        #[arg(long)]
        window: Option<String>,
        /// Element ref or name to type into (default: the largest text box).
        #[arg(long)]
        into: Option<String>,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Click an element by ref number or by (fuzzy) name, or a screen point with --at.
    Click {
        /// Ref number or element name. Omit when using --at.
        target: Option<String>,
        #[arg(long)]
        window: Option<String>,
        /// Screen point "x,y" in physical pixels (simulated input).
        #[arg(long)]
        at: Option<String>,
        #[arg(long, value_enum, default_value_t = BtnArg::Left)]
        button: BtnArg,
        /// 2 = double click. Non-left buttons and double clicks use the real cursor.
        #[arg(long, default_value_t = 1)]
        count: u32,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Drag from one place to another with the real cursor. Places are "x,y", a ref or a name.
    Drag {
        from: String,
        to: String,
        #[arg(long)]
        window: Option<String>,
        #[arg(long, value_enum, default_value_t = BtnArg::Left)]
        button: BtnArg,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Draw a ring, arrow or label on screen. Places are "x,y", a ref or a name.
    Annotate {
        /// circle | arrow | label
        shape: String,
        at: String,
        /// End point (arrows).
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        label: Option<String>,
        /// How long it stays on screen.
        #[arg(long, default_value_t = 4000)]
        ms: u64,
        #[arg(long)]
        window: Option<String>,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Make `fathom://` links work (current user): `fathom://do?task=open%20notes`.
    RegisterUrl,
    /// Press and keep holding a key ("shift") or mouse button ("mouse:left").
    Hold {
        key: String,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Release a key or button that `hold` pressed.
    Unhold {
        key: String,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Paste text through the clipboard (the clipboard text is restored afterwards).
    Paste {
        text: String,
        #[arg(long)]
        window: Option<String>,
        #[arg(long)]
        into: Option<String>,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Press a key chord such as enter, ctrl+s or alt+f4.
    Press {
        chord: String,
        #[arg(long)]
        window: Option<String>,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Scroll a window or element.
    Scroll {
        #[arg(long)]
        window: Option<String>,
        /// Element ref or name of the scrollable (default: the largest scrollable).
        #[arg(long)]
        target: Option<String>,
        #[arg(long, value_enum, default_value_t = Dir::Down)]
        direction: Dir,
        #[arg(long, default_value_t = 1.0)]
        pages: f64,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Bring a window to the foreground.
    Focus {
        title: String,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Move a window to a monitor (and snap it to a side).
    Move {
        title: String,
        /// n, primary, secondary, left, right, "second screen"...
        #[arg(long)]
        monitor: String,
        #[arg(long, value_enum, default_value_t = SideArg::Full)]
        side: SideArg,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Minimize, maximize, restore or close a window.
    Window {
        title: String,
        #[arg(value_enum)]
        op: OpArg,
        #[command(flatten)]
        f: ActFlags,
    },
    /// Release any modifier keys and mouse buttons that might be stuck down.
    Release {
        #[command(flatten)]
        f: ActFlags,
    },
    /// Run actions given as JSON: one action object, or {"window": "...", "actions": [...]}.
    /// Element targets are numbers (refs) or strings (names).
    Act {
        /// The JSON (or use --file / stdin).
        json_text: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
        /// Window title to observe first (overrides the one in the JSON).
        #[arg(long)]
        window: Option<String>,
        /// Quote this observation id instead of observing first (rejected as stale when old).
        #[arg(long)]
        observation: Option<u64>,
        #[command(flatten)]
        f: ActFlags,
    },
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum BtnArg {
    Left,
    Right,
    Middle,
}

fn btn(b: BtnArg) -> fathom_core::MouseButton {
    match b {
        BtnArg::Left => fathom_core::MouseButton::Left,
        BtnArg::Right => fathom_core::MouseButton::Right,
        BtnArg::Middle => fathom_core::MouseButton::Middle,
    }
}

/// "x,y" is a point; anything else is an element ref or name.
fn place(s: &str) -> fathom_core::Place {
    if let Some((x, y)) = s.split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse(), y.trim().parse())
    {
        return fathom_core::Place::Point { x, y };
    }
    fathom_core::Place::Element(Target::parse(s))
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum SideArg {
    Left,
    Right,
    Full,
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum OpArg {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[cfg(windows)]
fn platform() -> impl Platform + PlatformExt {
    fathom_platform_win::WinPlatform::new()
}

/// Cheap listings that do not need a full observation.
trait PlatformExt {
    fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>>;
    fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>>;
}

#[cfg(windows)]
impl PlatformExt for fathom_platform_win::WinPlatform {
    fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>> {
        Ok(fathom_platform_win::WinPlatform::monitors(self)?)
    }
    fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>> {
        Ok(fathom_platform_win::WinPlatform::windows(self)?)
    }
}

#[cfg(not(windows))]
fn platform() -> impl Platform + PlatformExt {
    struct Unsupported;
    impl Platform for Unsupported {
        fn observe(
            &self,
            _: &ObserveRequest,
        ) -> Result<fathom_core::Observation, fathom_core::PlatformError> {
            Err(fathom_core::PlatformError::Unavailable(
                "only Windows is implemented so far".into(),
            ))
        }
        fn act(
            &self,
            _: u64,
            _: &Action,
            _: &ActOptions,
        ) -> Result<fathom_core::ActResult, ActError> {
            Err(ActError::Unsupported(
                "only Windows is implemented so far".into(),
            ))
        }
    }
    impl PlatformExt for Unsupported {
        fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>> {
            bail!("only Windows is implemented so far")
        }
        fn windows(&self) -> Result<Vec<fathom_core::WindowInfo>> {
            bail!("only Windows is implemented so far")
        }
    }
    Unsupported
}

fn opts(f: &ActFlags) -> ActOptions {
    ActOptions {
        approved: false,
        idle_ms: f.idle_ms,
        idle_wait_ms: f.idle_wait_ms,
        force_simulated: f.force_input,
        skip_uia: f.no_uia,
        pointer_ms: f.pointer_ms,
    }
}

/// Exit code by failure kind, so scripts can tell a refusal from a crash.
fn exit_code(e: &ActError) -> i32 {
    match e {
        ActError::ApprovalRequired { .. } => 2,
        ActError::Elevated(_) => 3,
        ActError::Stale { .. } => 4,
        ActError::UserActive(_) | ActError::Aborted(_) => 5,
        _ => 1,
    }
}

/// Observe (when any action needs elements), then run the actions in order.
/// Stops at the first failure. Returns the process exit code.
fn run_actions(
    p: &impl Platform,
    window: Option<String>,
    given_obs: Option<u64>,
    actions: Vec<Action>,
    f: &ActFlags,
) -> Result<i32> {
    let o = opts(f);
    let mut obs_id = given_obs.unwrap_or(0);
    if given_obs.is_none() && actions.iter().any(Action::uses_elements) {
        let req = ObserveRequest {
            window_title: window,
            ..ObserveRequest::default()
        };
        let obs = p.observe(&req)?;
        obs_id = obs.id;
        if let Some(e) = &obs.ui_error
            && !f.json
        {
            eprintln!("note: {e}");
        }
    }
    let mut code = 0;
    let mut json_out = Vec::new();
    for a in &actions {
        let r = p.act(obs_id, a, &o);
        match (&r, f.json) {
            (Ok(ok), true) => json_out.push(serde_json::json!({
                "action": a.verb(), "ok": true, "method": ok.method, "verified": ok.verified,
                "millis": ok.millis, "note": ok.note,
            })),
            (Err(e), true) => json_out.push(serde_json::json!({
                "action": a.verb(), "ok": false, "error": e.kind(), "message": e.to_string(),
            })),
            (Ok(ok), false) => println!(
                "ok  {:<16} method={:?} verified={} {:.1} ms  {}",
                a.verb(),
                ok.method,
                ok.verified,
                ok.millis,
                ok.note
            ),
            (Err(e), false) => eprintln!("error[{}] {}: {e}", e.kind(), a.verb()),
        }
        if let Err(e) = r {
            code = exit_code(&e);
            break;
        }
    }
    if f.json {
        println!("{}", serde_json::to_string_pretty(&json_out)?);
    }
    Ok(code)
}

/// Commands that act on the PC: they are handed to the tray app when it is running, so the
/// tray's approval prompts, kill switch and status pill apply.
fn forwardable(c: &Cmd) -> bool {
    matches!(
        c,
        Cmd::Do { .. }
            | Cmd::Continue { .. }
            | Cmd::Act { .. }
            | Cmd::Open { .. }
            | Cmd::Type { .. }
            | Cmd::Click { .. }
            | Cmd::Drag { .. }
            | Cmd::Annotate { .. }
            | Cmd::Hold { .. }
            | Cmd::Unhold { .. }
            | Cmd::Paste { .. }
            | Cmd::Press { .. }
            | Cmd::Scroll { .. }
            | Cmd::Focus { .. }
            | Cmd::Move { .. }
            | Cmd::Window { .. }
            | Cmd::Release { .. }
    )
}

/// Run a command line (without the program name) in this process. Used by the tray worker.
pub fn run_argv(argv: &[String]) -> Result<i32> {
    let cli =
        Cli::try_parse_from(std::iter::once("fathom".to_string()).chain(argv.iter().cloned()))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    dispatch(cli, platform())
}

/// `fathom.exe fathom://do?task=...` (what the URL handler runs) becomes `fathom do ...`.
fn args_with_urls() -> Vec<String> {
    let mut a: Vec<String> = std::env::args().collect();
    if a.get(1)
        .is_some_and(|u| u.to_lowercase().starts_with("fathom://"))
    {
        match fathom_core::url_to_argv(&a[1]) {
            Ok(v) => {
                a.truncate(1);
                a.extend(v);
            }
            Err(e) => {
                eprintln!("fathom: {e}");
                std::process::exit(2);
            }
        }
    }
    a
}

/// Point the `fathom://` scheme at this executable (HKCU, no admin needed).
fn register_url() -> Result<i32> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        let cmd = format!("\"{}\" \"%1\"", exe.display());
        let steps: [Vec<&str>; 3] = [
            vec![
                "add",
                r"HKCU\Software\Classes\fathom",
                "/ve",
                "/d",
                "URL:Fathom",
                "/f",
            ],
            vec![
                "add",
                r"HKCU\Software\Classes\fathom",
                "/v",
                "URL Protocol",
                "/d",
                "",
                "/f",
            ],
            vec![
                "add",
                r"HKCU\Software\Classes\fathom\shell\open\command",
                "/ve",
                "/d",
                &cmd,
                "/f",
            ],
        ];
        for s in steps {
            let out = std::process::Command::new("reg").args(&s).output()?;
            if !out.status.success() {
                anyhow::bail!(
                    "reg {} failed: {}",
                    s.join(" "),
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
        println!("fathom:// links now open {}", exe.display());
        Ok(0)
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("fathom:// registration is only built for Windows")
    }
}

fn main() -> Result<()> {
    let args = args_with_urls();
    let cli = Cli::parse_from(&args);
    #[cfg(windows)]
    if !cli.local && forwardable(&cli.cmd) {
        let argv: Vec<String> = args.iter().skip(1).cloned().collect();
        if let Some(code) = tray::forward(&argv) {
            eprintln!("(ran in the tray app; details are in the action log)");
            if code != 0 {
                std::process::exit(code);
            }
            return Ok(());
        }
    }
    let code = dispatch(cli, platform())?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

fn dispatch(cli: Cli, p: impl Platform + PlatformExt) -> Result<i32> {
    fathom_core::set_teach(cli.teach);
    fathom_core::set_scope(fathom_core::Scope {
        app: cli.only_app.clone(),
        display: cli.only_display.clone(),
    });
    let code = match cli.cmd {
        Cmd::Tray => {
            #[cfg(windows)]
            {
                tray::run()?
            }
            #[cfg(not(windows))]
            {
                bail!("the tray app is Windows-only for now")
            }
        }
        Cmd::Stop => {
            #[cfg(windows)]
            {
                match tray::control("stop") {
                    Some(_) => {
                        println!("stop sent to the tray app");
                        0
                    }
                    None => {
                        eprintln!("no tray app is running");
                        1
                    }
                }
            }
            #[cfg(not(windows))]
            {
                1
            }
        }
        Cmd::Doctor => doctor::run(&p)?,
        Cmd::Do {
            request,
            model,
            model_name,
            effort,
            dry_run,
            max_steps,
            window,
            no_memory,
            no_model_fallback,
            f,
        } => {
            let model = match model.as_deref() {
                None => None,
                Some(m) => Some(fathom_brain::BrainKind::parse(m).ok_or_else(|| {
                    anyhow::anyhow!("unknown --model '{m}' (local | openai | claude)")
                })?),
            };
            let effort = fathom_core::Effort::parse(&effort)
                .ok_or_else(|| anyhow::anyhow!("--effort must be instant, normal or deep"))?;
            runner::do_request(
                &p,
                runner::DoOpts {
                    request,
                    model,
                    model_name,
                    effort,
                    dry_run,
                    max_steps,
                    window,
                    no_memory,
                    no_model_fallback,
                    act: opts(&f),
                    json: f.json,
                },
            )?
        }
        Cmd::Continue {
            model,
            model_name,
            max_steps,
            f,
        } => {
            let model = match model.as_deref() {
                None => None,
                Some(m) => Some(
                    fathom_brain::BrainKind::parse(m)
                        .ok_or_else(|| anyhow::anyhow!("unknown --model '{m}'"))?,
                ),
            };
            runner::continue_task(&p, model, model_name, opts(&f), f.json, max_steps)?
        }
        Cmd::Bench {
            model,
            model_name,
            tier0,
            only,
            fixture,
        } => {
            let kind = match model.as_deref() {
                None => fathom_brain::BrainKind::Local,
                Some(m) => fathom_brain::BrainKind::parse(m)
                    .ok_or_else(|| anyhow::anyhow!("unknown --model '{m}'"))?,
            };
            let brain = if tier0 {
                None
            } else {
                let b = fathom_brain::build_model(
                    kind,
                    &fathom_brain::BrainConfig::load(),
                    model_name.as_deref(),
                )
                .map_err(|e| anyhow::anyhow!(e))?;
                b.warm_up();
                Some(b)
            };
            bench::run(&p, brain.as_deref(), tier0, only.as_deref(), &fixture)?
        }
        Cmd::Memory { action, args } => runner::memory_cmd(&action, &args, &p)?,
        Cmd::Apps {
            refresh,
            find,
            json,
        } => runner::apps_cmd(&p, refresh, find, json)?,
        Cmd::Monitors { json, resolve } => {
            let m = p.monitors()?;
            if let Some(phrase) = resolve {
                match resolve_monitor(&phrase, &m) {
                    Ok(i) => {
                        let mon = &m[i];
                        if json {
                            println!("{}", serde_json::to_string_pretty(mon)?);
                        } else {
                            println!(
                                "'{phrase}' -> monitor {} ({}) {}x{} at ({},{}) {}",
                                mon.id,
                                mon.name,
                                mon.bounds.width,
                                mon.bounds.height,
                                mon.bounds.x,
                                mon.bounds.y,
                                mon.position.as_str()
                            );
                        }
                        0
                    }
                    Err(e) => {
                        eprintln!("error: {e}");
                        1
                    }
                }
            } else {
                if json {
                    println!("{}", serde_json::to_string_pretty(&m)?);
                } else {
                    print!("{}", format_monitors(&m));
                }
                0
            }
        }
        Cmd::Windows { json } => {
            let w = p.windows()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&w)?);
            } else {
                print!("{}", format_windows(&w));
            }
            0
        }
        Cmd::Observe {
            window,
            depth,
            max_nodes,
            budget_ms,
            json,
            screenshot,
            monitor,
            no_tree,
        } => {
            let started = std::time::Instant::now();
            let req = ObserveRequest {
                window_title: window,
                depth,
                max_nodes,
                time_budget_ms: budget_ms,
                include_tree: !no_tree,
                screenshot,
                monitor,
            };
            let obs = p.observe(&req)?;
            let total = started.elapsed().as_secs_f64() * 1000.0;
            if json {
                println!("{}", serde_json::to_string_pretty(&obs)?);
                eprintln!("total {total:.1} ms");
                return Ok(0);
            }
            print!("{}", format_monitors(&obs.monitors));
            if let Some(e) = &obs.ui_error {
                println!("ui: {e}");
            }
            if let Some(t) = &obs.ui_tree {
                println!(
                    "observation {} window 0x{:x} '{}' nodes {}{}",
                    obs.id,
                    t.window_id,
                    t.window_title,
                    t.node_count,
                    t.note
                        .as_deref()
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default()
                );
                print!("{}", format_outline(&t.root));
            }
            if let Some(s) = &obs.screenshot {
                println!("screenshot: {}", s.display());
            }
            println!("timings:");
            print!("{}", obs.format_timings());
            println!("  {:<12} {:>8.1} ms", "total", total);
            0
        }
        Cmd::Open { app, wait_ms, f } => run_actions(
            &p,
            None,
            None,
            vec![Action::LaunchApp {
                name: app,
                wait_ms: Some(wait_ms),
            }],
            &f,
        )?,
        Cmd::Type {
            text,
            window,
            into,
            f,
        } => run_actions(
            &p,
            window,
            None,
            vec![Action::Type {
                text,
                target: into.as_deref().map(Target::parse),
            }],
            &f,
        )?,
        Cmd::Click {
            target,
            window,
            at,
            button,
            count,
            f,
        } => {
            let action = match (target, at) {
                (Some(t), None) => Action::Click {
                    target: Some(Target::parse(&t)),
                    x: None,
                    y: None,
                    button: btn(button),
                    count,
                },
                (None, Some(at)) => {
                    let Some((x, y)) = at.split_once(',') else {
                        bail!("--at wants x,y");
                    };
                    Action::Click {
                        target: None,
                        x: Some(x.trim().parse()?),
                        y: Some(y.trim().parse()?),
                        button: btn(button),
                        count,
                    }
                }
                _ => bail!("give either a target or --at x,y"),
            };
            run_actions(&p, window, None, vec![action], &f)?
        }
        Cmd::Drag {
            from,
            to,
            window,
            button,
            f,
        } => run_actions(
            &p,
            window,
            None,
            vec![Action::Drag {
                from: place(&from),
                to: place(&to),
                button: btn(button),
            }],
            &f,
        )?,
        Cmd::Annotate {
            shape,
            at,
            to,
            label,
            ms,
            window,
            f,
        } => {
            let shape = match shape.to_lowercase().as_str() {
                "circle" | "ring" => fathom_core::Shape::Circle,
                "arrow" => fathom_core::Shape::Arrow,
                "label" | "text" => fathom_core::Shape::Label,
                o => anyhow::bail!("unknown shape '{o}' (circle | arrow | label)"),
            };
            run_actions(
                &p,
                window,
                None,
                vec![Action::Annotate {
                    shape,
                    at: place(&at),
                    to: to.as_deref().map(place),
                    label,
                    ms: Some(ms),
                }],
                &f,
            )?
        }
        Cmd::RegisterUrl => register_url()?,
        Cmd::Hold { key, f } => run_actions(&p, None, None, vec![Action::Hold { key }], &f)?,
        Cmd::Unhold { key, f } => run_actions(&p, None, None, vec![Action::Release { key }], &f)?,
        Cmd::Paste {
            text,
            window,
            into,
            f,
        } => run_actions(
            &p,
            window,
            None,
            vec![Action::Paste {
                text,
                target: into.as_deref().map(Target::parse),
            }],
            &f,
        )?,
        Cmd::Press { chord, window, f } => run_actions(
            &p,
            window.clone(),
            None,
            vec![Action::Key { chord, window }],
            &f,
        )?,
        Cmd::Scroll {
            window,
            target,
            direction,
            pages,
            f,
        } => run_actions(
            &p,
            window,
            None,
            vec![Action::Scroll {
                target: target.as_deref().map(Target::parse),
                direction: match direction {
                    Dir::Up => Direction::Up,
                    Dir::Down => Direction::Down,
                    Dir::Left => Direction::Left,
                    Dir::Right => Direction::Right,
                },
                pages,
            }],
            &f,
        )?,
        Cmd::Focus { title, f } => {
            run_actions(&p, None, None, vec![Action::FocusWindow { title }], &f)?
        }
        Cmd::Move {
            title,
            monitor,
            side,
            f,
        } => run_actions(
            &p,
            None,
            None,
            vec![Action::WindowMove {
                title,
                monitor,
                side: match side {
                    SideArg::Left => Side::Left,
                    SideArg::Right => Side::Right,
                    SideArg::Full => Side::Full,
                },
            }],
            &f,
        )?,
        Cmd::Window { title, op, f } => run_actions(
            &p,
            None,
            None,
            vec![Action::WindowOp {
                title,
                op: match op {
                    OpArg::Minimize => WindowOp::Minimize,
                    OpArg::Maximize => WindowOp::Maximize,
                    OpArg::Restore => WindowOp::Restore,
                    OpArg::Close => WindowOp::Close,
                },
            }],
            &f,
        )?,
        Cmd::Release { f } => run_actions(&p, None, None, vec![Action::ReleaseAll], &f)?,
        Cmd::Act {
            json_text,
            file,
            window,
            observation,
            f,
        } => {
            let text = match (json_text, file) {
                (Some(t), _) => t,
                (None, Some(path)) => std::fs::read_to_string(path)?,
                (None, None) => std::io::read_to_string(std::io::stdin())?,
            };
            let v: serde_json::Value = serde_json::from_str(&text)?;
            let (win, actions): (Option<String>, Vec<Action>) = if v.get("actions").is_some() {
                let w = v.get("window").and_then(|w| w.as_str()).map(str::to_string);
                (w, serde_json::from_value(v["actions"].clone())?)
            } else if v.is_array() {
                (None, serde_json::from_value(v)?)
            } else {
                (None, vec![serde_json::from_value(v)?])
            };
            run_actions(&p, window.or(win), observation, actions, &f)?
        }
    };
    Ok(code)
}
