//! `fathom do`, `continue`, `memory` and `apps`: the request pipeline.
//!
//! Order for a request: habit memory, then Tier-0 phrases (no model, tens of ms), then the
//! model loop. App names go through the app index and matcher; ambiguous or unknown names
//! are never launched silently.

use anyhow::{Result, bail};
use fathom_brain::{BrainConfig, BrainKind, build_model};
use fathom_core::{
    ActOptions, Action, AgentConfig, AppEntry, AppMatch, Cancel, Effort, Memory, Model, ModelState,
    ObserveRequest, Pattern, Platform, Stop, TaskState, UiNode, clean_query, decide, home_dir,
    norm, parse_phrase, rank, resolve_this, run_agent, strip_polite,
};
use std::{
    io::{BufRead, IsTerminal, Write},
    time::Instant,
};

pub const EXIT_APP_UNRESOLVED: i32 = 6;
pub const EXIT_UNFINISHED: i32 = 7;

pub struct DoOpts {
    pub request: String,
    pub model: Option<BrainKind>,
    pub model_name: Option<String>,
    pub effort: Effort,
    pub dry_run: bool,
    pub max_steps: Option<u32>,
    pub window: Option<String>,
    pub no_memory: bool,
    pub no_model_fallback: bool,
    pub act: ActOptions,
    pub json: bool,
}

pub fn memory_path() -> std::path::PathBuf {
    home_dir().join("memory.json")
}

pub fn task_path() -> std::path::PathBuf {
    home_dir().join("task.json")
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// A path, URL or file name rather than an app name.
fn is_literal_target(s: &str) -> bool {
    let l = s.to_lowercase();
    ["http://", "https://", "mailto:", "file://"]
        .iter()
        .any(|p| l.starts_with(p))
        || s.contains(['\\', '/'])
        || (s.contains('.')
            && !s.contains(' ')
            && s.rsplit('.').next().is_some_and(|e| e.len() <= 5))
}

pub enum Launch {
    Ready {
        name: String,
        how: String,
    },
    /// Needs the user: candidates to choose from.
    Ask {
        query: String,
        candidates: Vec<String>,
        note: String,
    },
    Unknown(String),
}

/// Match an app name against the index. `model` is only consulted when fuzzy matching finds
/// nothing at all.
pub fn resolve_launch(
    p: &dyn Platform,
    query: &str,
    mem: &Memory,
    model: Option<&dyn Model>,
    timings: &mut Vec<(String, f64)>,
) -> Result<Launch> {
    if is_literal_target(query) {
        return Ok(Launch::Ready {
            name: query.to_string(),
            how: "literal path/URL".into(),
        });
    }
    let t = Instant::now();
    let mut index = p.app_index(false).map_err(|e| anyhow::anyhow!("{e}"))?;
    timings.push(("index load".into(), ms(t)));
    let mut ranked = rank(query, &index, &mem.aliases);
    if ranked.is_empty() {
        // Maybe the app was installed after the cache was built.
        let t = Instant::now();
        index = p.app_index(true).map_err(|e| anyhow::anyhow!("{e}"))?;
        timings.push(("index rebuild".into(), ms(t)));
        ranked = rank(query, &index, &mem.aliases);
    }
    let t = Instant::now();
    let verdict = decide(&ranked);
    timings.push(("match".into(), ms(t)));
    match verdict {
        AppMatch::Clear(s) => {
            let e: &AppEntry = &index[s.index];
            let how = match s.why {
                "alias" => "learned alias".to_string(),
                "typo" => "typo-tolerant match".to_string(),
                "keyword" => "matched on its description/exe name".to_string(),
                _ => {
                    if s.score >= 1000 {
                        "exact name".into()
                    } else {
                        "name match".into()
                    }
                }
            };
            Ok(Launch::Ready {
                name: e.name.clone(),
                how,
            })
        }
        AppMatch::Ambiguous(v) => Ok(Launch::Ask {
            query: query.to_string(),
            candidates: v.iter().map(|s| index[s.index].name.clone()).collect(),
            note: "several apps match about equally".into(),
        }),
        AppMatch::NoMatch => {
            if let Some(m) = model {
                let mut names: Vec<String> = Vec::new();
                for e in &index {
                    if !names.iter().any(|n| norm(n) == norm(&e.name)) {
                        names.push(e.name.clone());
                    }
                }
                names.truncate(200);
                let t = Instant::now();
                let pick = m.pick_app(&clean_query(query), &names);
                timings.push(("model re-rank".into(), ms(t)));
                if let Ok(Some(i)) = pick {
                    return Ok(Launch::Ask {
                        query: query.to_string(),
                        candidates: vec![names[i].clone()],
                        note: format!("the model guessed '{}' (nothing matched by name)", names[i]),
                    });
                }
            }
            Ok(Launch::Unknown(format!(
                "no installed app matches '{}' ({} apps indexed)",
                query,
                index.len()
            )))
        }
    }
}

fn ask_user(query: &str, candidates: &[String], note: &str) -> Option<String> {
    if !std::io::stdin().is_terminal() {
        return None;
    }
    eprintln!("'{query}': {note}. Which one did you mean?");
    for (i, c) in candidates.iter().enumerate() {
        eprintln!("  {}) {c}", i + 1);
    }
    eprint!("number (Enter = none): ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    let n: usize = line.trim().parse().ok()?;
    candidates.get(n.checked_sub(1)?).cloned()
}

fn build_brain(kind: BrainKind, name: Option<&str>) -> Result<Box<dyn Model>> {
    build_model(kind, &BrainConfig::load(), name).map_err(|e| anyhow::anyhow!(e))
}

fn fmt_ms(v: f64) -> String {
    if v < 1.0 {
        format!("{:.2} ms", v)
    } else {
        format!("{:.1} ms", v)
    }
}

/// Returns the process exit code.
pub fn do_request(p: &dyn Platform, o: DoOpts) -> Result<i32> {
    let t_all = Instant::now();
    let mut mem = if o.no_memory {
        Memory::default()
    } else {
        Memory::load(&memory_path())
    };
    let phrase = strip_polite(&o.request);

    // ---- Tier 0: habits first (the user's own meaning wins), then built-in phrases ----
    let t = Instant::now();
    let habit = mem.lookup(&phrase).cloned();
    let parsed = habit
        .as_ref()
        .map(|a| (a.clone(), "habit"))
        .or_else(|| parse_phrase(&o.request).map(|pp| (pp.action, pp.rule)));
    let parse_ms = ms(t);

    if let Some((action, rule)) = parsed {
        let mut timings: Vec<(String, f64)> = vec![("parse".into(), parse_ms)];
        let mut learned_alias: Option<(String, String)> = None;
        let mut shown_note = String::new();
        let mut exec = action.clone();
        // Notepad's new tab is Ctrl+N (Ctrl+T is for browsers and Explorer).
        if rule == "tab.new"
            && let Action::Key { chord, .. } = &mut exec
            && foreground_title().ends_with("Notepad")
        {
            *chord = "ctrl+n".into();
        }
        let interactive_model: Option<Box<dyn Model>> = None;
        let mut model_for_apps: Option<Box<dyn Model>> = interactive_model;

        if let Action::LaunchApp { name, .. } = &action {
            // The local model re-ranks only when fuzzy matching found nothing at all.
            if !o.no_model_fallback
                && let Some(kind) = o.model
            {
                model_for_apps = build_brain(kind, o.model_name.as_deref()).ok();
            }
            let mut launch =
                resolve_launch(p, name, &mem, model_for_apps.as_deref(), &mut timings)?;
            if matches!(launch, Launch::Unknown(_))
                && model_for_apps.is_none()
                && !o.no_model_fallback
                && let Ok(b) = build_brain(BrainKind::Local, None)
            {
                // Unknown name and no brain asked for: try the configured local one.
                b.warm_up();
                launch = resolve_launch(p, name, &mem, Some(b.as_ref()), &mut timings)?;
            }
            match launch {
                Launch::Ready { name: n, how } => {
                    shown_note = format!("'{name}' -> '{n}' ({how})");
                    exec = Action::LaunchApp {
                        name: n,
                        wait_ms: None,
                    };
                }
                Launch::Ask {
                    query,
                    candidates,
                    note,
                } => {
                    let chosen = ask_user(&query, &candidates, &note);
                    match chosen {
                        Some(c) => {
                            learned_alias = Some((query.clone(), c.clone()));
                            shown_note = format!("'{query}' -> '{c}' (you chose it)");
                            exec = Action::LaunchApp {
                                name: c,
                                wait_ms: None,
                            };
                        }
                        None => {
                            eprintln!(
                                "not launching: '{query}': {note}. Candidates: {}",
                                candidates.join(" | ")
                            );
                            eprintln!(
                                "tell me which: fathom memory teach \"{query}\" \"open {}\"",
                                candidates[0]
                            );
                            return Ok(EXIT_APP_UNRESOLVED);
                        }
                    }
                }
                Launch::Unknown(m) => {
                    // Long free-form requests that merely start with "open" belong to the model.
                    if o.request.split_whitespace().count() <= 5 {
                        eprintln!("error: {m}");
                        return Ok(EXIT_APP_UNRESOLVED);
                    }
                    return run_model_task(p, o, &mut mem);
                }
            }
        }

        let t = Instant::now();
        exec = resolve_this(p, &exec, o.window.as_deref()).map_err(|e| anyhow::anyhow!(e))?;
        if exec != action && !matches!(action, Action::LaunchApp { .. }) {
            timings.push(("window lookup".into(), ms(t)));
        }
        let mut obs_id = 0;
        if exec.uses_elements() {
            let t = Instant::now();
            let obs = p.observe(&ObserveRequest {
                window_title: o.window.clone(),
                ..Default::default()
            })?;
            obs_id = obs.id;
            timings.push(("observe".into(), ms(t)));
        }
        let t = Instant::now();
        let r = p.act(obs_id, &exec, &o.act);
        timings.push(("act".into(), ms(t)));
        let total = ms(t_all);
        return match r {
            Ok(res) => {
                if !o.no_memory {
                    let newly = mem.record(&phrase, &action_to_store(&action, &exec));
                    if let Some((q, a)) = &learned_alias {
                        mem.learn_alias(q, a);
                    }
                    let _ = mem.save(&memory_path());
                    if newly {
                        eprintln!("(learned: '{phrase}' is now an instant habit)");
                    }
                }
                if o.json {
                    println!(
                        "{}",
                        serde_json::json!({"tier": "0", "rule": rule, "ok": true, "action": exec,
                            "method": res.method, "verified": res.verified, "note": res.note,
                            "match": shown_note, "total_ms": total,
                            "timings": timings.iter().map(|(k, v)| serde_json::json!({k: v})).collect::<Vec<_>>()})
                    );
                } else {
                    let tm: Vec<String> = timings
                        .iter()
                        .map(|(k, v)| format!("{k} {}", fmt_ms(*v)))
                        .collect();
                    println!(
                        "ok  tier0[{rule}] method={:?} verified={}  {}{}",
                        res.method,
                        res.verified,
                        if shown_note.is_empty() {
                            String::new()
                        } else {
                            format!("{shown_note}; ")
                        },
                        res.note
                    );
                    println!("    total {}  ({})", fmt_ms(total), tm.join(", "));
                }
                Ok(0)
            }
            Err(e) => {
                eprintln!("error[{}] {}: {e}", e.kind(), exec.verb());
                Ok(match e {
                    fathom_core::ActError::ApprovalRequired { .. } => 2,
                    fathom_core::ActError::Elevated(_) => 3,
                    fathom_core::ActError::Stale { .. } => 4,
                    fathom_core::ActError::UserActive(_) | fathom_core::ActError::Aborted(_) => 5,
                    _ => 1,
                })
            }
        };
    }
    // Not a phrase: reduce changes of mind / negations to the final intent for the model,
    // and handle "random" here (the user wants a chance pick, not a model guess).
    let mut o = o;
    o.request = fathom_core::normalize_request(&o.request);
    if let Some(noun) = fathom_core::random_pick(&o.request) {
        return random_click(p, &o, &noun);
    }
    run_model_task(p, o, &mut mem)
}

fn clickable_candidates(n: &UiNode, out: &mut Vec<UiNode>) {
    let role = n.role.to_lowercase();
    let name = n.name.trim().to_lowercase();
    let chrome = [
        "minimize", "maximize", "close", "restore", "system", "back", "forward",
    ];
    let actionable = n.patterns.iter().any(|p| {
        matches!(
            p,
            Pattern::Invoke | Pattern::SelectionItem | Pattern::Toggle | Pattern::ExpandCollapse
        )
    });
    if n.enabled
        && n.bounds.width > 4
        && n.bounds.height > 4
        && !name.is_empty()
        && actionable
        && !role.contains("window")
        && !role.contains("titlebar")
        && !chrome.contains(&name.as_str())
    {
        let mut leaf = n.clone();
        leaf.children.clear();
        out.push(leaf);
    }
    for c in &n.children {
        clickable_candidates(c, out);
    }
}

/// "click a random game": observe, keep the clickable things (those whose name mentions the
/// noun if several do, else list-like items), choose one with the RNG and click it.
fn random_click(p: &dyn Platform, o: &DoOpts, noun: &str) -> Result<i32> {
    let obs = p.observe(&ObserveRequest {
        window_title: o.window.clone(),
        ..Default::default()
    })?;
    let Some(tree) = &obs.ui_tree else {
        eprintln!("error: I can't read this window, so I can't pick something from it");
        return Ok(1);
    };
    let mut all = Vec::new();
    clickable_candidates(&tree.root, &mut all);
    let named: Vec<UiNode> = if noun.is_empty() {
        Vec::new()
    } else {
        all.iter()
            .filter(|n| n.name.to_lowercase().contains(noun))
            .cloned()
            .collect()
    };
    let listy: Vec<UiNode> = all
        .iter()
        .filter(|n| {
            let r = n.role.to_lowercase().replace([' ', '_'], "");
            ["listitem", "dataitem", "link", "tabitem"]
                .iter()
                .any(|k| r.contains(k))
        })
        .cloned()
        .collect();
    let pool = if named.len() > 1 {
        named
    } else if listy.len() > 1 {
        listy
    } else {
        all
    };
    if pool.is_empty() {
        eprintln!("error: nothing clickable to pick from in this window");
        return Ok(1);
    }
    let i = fathom_core::random_pick_index(pool.len());
    let pick = &pool[i];
    let action = Action::Click {
        target: Some(fathom_core::Target::Ref(pick.ref_id)),
        x: None,
        y: None,
        button: fathom_core::MouseButton::Left,
        count: 1,
    };
    println!(
        "random pick: \"{}\" (choice {} of {})",
        pick.name.trim(),
        i + 1,
        pool.len()
    );
    match p.act(obs.id, &action, &o.act) {
        Ok(_) => Ok(0),
        Err(e) => {
            eprintln!("error[{}] click: {e}", e.kind());
            Ok(1)
        }
    }
}

/// What gets remembered: the action as the phrase meant it (window sentinels kept, app name
/// as resolved), never typed text.
fn action_to_store(original: &Action, executed: &Action) -> Action {
    match (original, executed) {
        (Action::LaunchApp { .. }, e) => e.clone(),
        (o, _) => o.clone(),
    }
}

fn run_model_task(p: &dyn Platform, o: DoOpts, _mem: &mut Memory) -> Result<i32> {
    let kind = o
        .model
        .or_else(|| {
            let t = std::fs::read_to_string(fathom_core::home_dir().join("config.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&t).ok()?;
            BrainKind::parse(v["brain"].as_str()?)
        })
        .unwrap_or(BrainKind::Local);
    let model = build_brain(kind, o.model_name.as_deref())?;
    model.warm_up();
    let state = TaskState::new(&o.request, o.effort, &model.name(), o.window.clone());
    run_with(p, model.as_ref(), state, &o)
}

fn run_with(p: &dyn Platform, model: &dyn Model, state: TaskState, o: &DoOpts) -> Result<i32> {
    let cfg = AgentConfig {
        effort: state.effort,
        max_steps: o.max_steps,
        window: state.window.clone(),
        act: o.act.clone(),
        dry_run: o.dry_run,
    };
    let cancel = Cancel::new();
    let path = task_path();
    if matches!(model.state(), ModelState::Loading) {
        eprintln!("(getting ready: loading {} ...)", model.name());
    }
    let report = run_agent(
        p,
        model,
        state,
        &cfg,
        &cancel,
        &mut |s| {
            if !o.dry_run {
                let _ = s.save(&path);
            }
        },
        &mut |l| {
            if !o.json {
                println!(
                    "step {:>2}  {:<58} {}",
                    l.step,
                    trunc(&l.action, 58),
                    trunc(&l.outcome, 60)
                );
                println!("          model said: {}", trunc(&l.raw, 110));
            }
        },
    );
    if o.json {
        let steps: Vec<_> = report
            .steps
            .iter()
            .map(|l| {
                serde_json::json!({
                    "step": l.step, "action": l.action, "outcome": l.outcome, "method": l.method,
                    "verified": l.verified, "screen_changed": l.changed,
                    "observe_ms": l.observe_ms, "model_ms": l.model_ms, "act_ms": l.act_ms,
                    "tokens_in": l.usage.input_tokens, "tokens_out": l.usage.output_tokens,
                    "tokens_cached": l.usage.cached_tokens, "outline_nodes": l.outline_nodes, "raw": l.raw,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"model": model.name(), "effort": o.effort.name(), "result": report.stop.label(),
                "ok": report.stop.is_success(), "total_ms": report.total_ms, "steps": steps})
        );
    } else {
        println!(
            "--- per step (ms): observe / model / act, tokens in/out (cached), screen changed?"
        );
        for l in &report.steps {
            println!(
                "  {:>2}  {:>6.1} / {:>6.1} / {:>6.1}   tok {}/{} ({} cached)   changed={}  method={}",
                l.step,
                l.observe_ms,
                l.model_ms,
                l.act_ms,
                l.usage.input_tokens,
                l.usage.output_tokens,
                l.usage.cached_tokens,
                l.changed.map(|c| c.to_string()).unwrap_or("-".into()),
                l.method.map(|m| format!("{m:?}")).unwrap_or("-".into()),
            );
        }
        println!(
            "{}  [{:.0} ms total, model {}]",
            report.stop.label(),
            report.total_ms,
            model.name()
        );
    }
    Ok(match report.stop {
        Stop::Done(_) | Stop::DryRun(_) => 0,
        Stop::NeedsApproval(_) => 2,
        Stop::ActionFailed(ref m) if m.contains("administrator") => 3,
        _ => EXIT_UNFINISHED,
    })
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

pub fn continue_task(
    p: &dyn Platform,
    model: Option<BrainKind>,
    model_name: Option<String>,
    act: ActOptions,
    json: bool,
    max_steps: Option<u32>,
) -> Result<i32> {
    let Some(state) = TaskState::load(&task_path()) else {
        eprintln!(
            "nothing to continue: no saved task at {}",
            task_path().display()
        );
        return Ok(1);
    };
    if state.finished() {
        println!("the last task is already done: \"{}\"", state.task);
        return Ok(0);
    }
    println!(
        "continuing \"{}\" from step {} ({}, {}){}",
        state.task,
        state.step + 1,
        state.model,
        state.effort.name(),
        if state.pending.is_some() {
            "; the last action was interrupted"
        } else {
            ""
        }
    );
    let kind = model.unwrap_or_else(|| {
        if state.model.starts_with("claude") {
            BrainKind::Claude
        } else if state.model.starts_with("openai") {
            BrainKind::OpenAi
        } else {
            BrainKind::Local
        }
    });
    let brain = build_brain(kind, model_name.as_deref())?;
    brain.warm_up();
    let o = DoOpts {
        request: state.task.clone(),
        model: Some(kind),
        model_name,
        effort: state.effort,
        dry_run: false,
        max_steps,
        window: state.window.clone(),
        no_memory: true,
        no_model_fallback: true,
        act,
        json,
    };
    run_with(p, brain.as_ref(), state, &o)
}

// ---------------- memory ----------------

pub fn memory_cmd(action: &str, args: &[String], p: &dyn Platform) -> Result<i32> {
    let path = memory_path();
    let mut m = Memory::load(&path);
    match action {
        "show" => {
            println!("habit memory: {}", path.display());
            println!("phrases ({}):", m.phrases.len());
            for (k, h) in &m.phrases {
                println!(
                    "  {:<34} -> {:<44} x{} {}",
                    format!("\"{k}\""),
                    serde_json::to_string(&h.action)?,
                    h.count,
                    if h.accepted {
                        "[instant habit]"
                    } else {
                        "(not yet a habit)"
                    }
                );
            }
            println!("apps launched: {}", serde_json::to_string(&m.apps)?);
            println!("aliases: {}", serde_json::to_string(&m.aliases)?);
            println!("screen names: {}", serde_json::to_string(&m.screens)?);
            println!("corrections: {}", m.corrections.len());
            println!("(never stored: screen content, typed text, anything from password fields)");
        }
        "forget" => {
            let n = if args.is_empty() {
                m.forget(None)
            } else {
                m.forget(Some(&args.join(" ")))
            };
            m.save(&path)?;
            println!("forgot {n} record(s)");
        }
        "export" => {
            let json = serde_json::to_string_pretty(&m.export())?;
            match args.first() {
                Some(f) => {
                    std::fs::write(f, &json)?;
                    println!("wrote {f}");
                }
                None => println!("{json}"),
            }
        }
        "teach" => {
            if args.len() != 2 {
                bail!(
                    "usage: fathom memory teach \"<phrase>\" \"<what it means, e.g. open crate>\""
                );
            }
            let target = parse_phrase(&args[1])
                .ok_or_else(|| anyhow::anyhow!("'{}' is not a command I understand", args[1]))?;
            let mut action = target.action;
            if let Action::LaunchApp { name, .. } = &action {
                // Store the exact installed name when it can be matched.
                let mut t = vec![];
                if let Launch::Ready { name: n, .. } = resolve_launch(p, name, &m, None, &mut t)? {
                    action = Action::LaunchApp {
                        name: n.clone(),
                        wait_ms: None,
                    };
                    m.learn_alias(&args[0], &n);
                }
            }
            if m.correct(&args[0], &action) {
                m.save(&path)?;
                println!(
                    "ok: \"{}\" now means {}",
                    args[0],
                    serde_json::to_string(&action)?
                );
            } else {
                bail!("that kind of action cannot be remembered");
            }
        }
        other => bail!(
            "unknown memory command '{other}' (show | forget [phrase] | export [file] | teach <phrase> <meaning>)"
        ),
    }
    Ok(0)
}

// ---------------- apps ----------------

pub fn apps_cmd(p: &dyn Platform, refresh: bool, find: Option<String>, json: bool) -> Result<i32> {
    let t = Instant::now();
    let idx = p.app_index(refresh).map_err(|e| anyhow::anyhow!("{e}"))?;
    let load = ms(t);
    let mem = Memory::load(&memory_path());
    if let Some(q) = find {
        let t = Instant::now();
        let ranked = rank(&q, &idx, &mem.aliases);
        let verdict = decide(&ranked);
        let took = ms(t);
        for s in ranked.iter().take(8) {
            let e = &idx[s.index];
            println!(
                "{:>5}  {:<28} [{}] via {} ({})  -> {}",
                s.score, e.name, e.kind, e.source, s.why, e.target
            );
        }
        println!(
            "verdict: {verdict:?}   (load {}, match {})",
            fmt_ms(load),
            fmt_ms(took)
        );
    } else if json {
        println!("{}", serde_json::to_string_pretty(&idx)?);
    } else {
        println!(
            "{} app entries ({} distinct names); {} {}",
            idx.len(),
            idx.iter()
                .map(|e| norm(&e.name))
                .collect::<std::collections::HashSet<_>>()
                .len(),
            if refresh { "rebuilt in" } else { "loaded in" },
            fmt_ms(load)
        );
        for e in &idx {
            println!("  {:<40} [{}] {}", e.name, e.kind, e.source);
        }
    }
    Ok(0)
}

/// Title of the window in front (empty off Windows or when nothing has focus).
#[cfg(windows)]
fn foreground_title() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    let mut buf = [0u16; 256];
    // SAFETY: the buffer length passed matches its size; a null window handle just yields 0.
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

#[cfg(not(windows))]
fn foreground_title() -> String {
    String::new()
}
