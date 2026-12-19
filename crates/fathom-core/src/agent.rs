//! The agent loop: observe -> plan (model) -> act -> verify (re-read the screen), with a step
//! limit, a repeat-action guard, a cancel flag and a state file written after every step so a
//! killed run can be continued. No OS code: everything goes through `Platform` and `Model`.

use crate::{
    ActError, ActOptions, Action, CURRENT_MONITOR, Decision, Effort, HistoryItem, Method, Model,
    ModelError, Observation, ObserveRequest, Platform, StepRequest, THIS, Trimmer, Usage,
    protocol::describe,
};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

/// The Nth identical action in a row is refused (3 are allowed).
pub const REPEAT_LIMIT: u32 = 4;
const MAX_CONSECUTIVE_ERRORS: u32 = 3;

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst) || crate::is_killed()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskState {
    pub id: String,
    pub task: String,
    pub effort: Effort,
    pub model: String,
    /// `--window` the task was started with.
    pub window: Option<String>,
    /// Steps completed so far, across resumes.
    pub step: u32,
    pub history: Vec<HistoryItem>,
    /// "running", "done", or "stopped: <why>".
    pub status: String,
    /// An action chosen but not yet confirmed finished (set while it runs).
    pub pending: Option<Action>,
    pub updated_unix: u64,
    pub last_key: String,
    pub streak: u32,
}

impl TaskState {
    pub fn new(task: &str, effort: Effort, model: &str, window: Option<String>) -> Self {
        let now = unix_now();
        TaskState {
            id: format!("t{now}"),
            task: task.to_string(),
            effort,
            model: model.to_string(),
            window,
            step: 0,
            history: vec![],
            status: "running".into(),
            pending: None,
            updated_unix: now,
            last_key: String::new(),
            streak: 0,
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(tmp, path)
    }

    pub fn load(path: &Path) -> Option<TaskState> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn finished(&self) -> bool {
        self.status == "done"
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub effort: Effort,
    /// Overrides the effort's step limit.
    pub max_steps: Option<u32>,
    /// Observe this window instead of the foreground one.
    pub window: Option<String>,
    pub act: ActOptions,
    /// Plan one step and print it without acting.
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    Done(String),
    MaxSteps(u32),
    RepeatGuard(String),
    Cancelled,
    NeedsApproval(String),
    /// The model said it cannot do the task, or could not be reached.
    ModelFailed(String),
    ActionFailed(String),
    DryRun(Action),
    ObserveFailed(String),
}

impl Stop {
    pub fn is_success(&self) -> bool {
        matches!(self, Stop::Done(_) | Stop::DryRun(_))
    }
    pub fn label(&self) -> String {
        match self {
            Stop::Done(s) => format!("done: {s}"),
            Stop::MaxSteps(n) => format!("stopped: reached the step limit ({n})"),
            Stop::RepeatGuard(a) => {
                format!("stopped: the same action came up {REPEAT_LIMIT} times in a row ({a})")
            }
            Stop::Cancelled => "stopped: cancelled".into(),
            Stop::NeedsApproval(l) => format!("stopped: needs approval to touch '{l}' (use --yes)"),
            Stop::ModelFailed(m) => format!("stopped: {m}"),
            Stop::ActionFailed(m) => format!("stopped: {m}"),
            Stop::DryRun(a) => format!("dry run: would {}", describe(a)),
            Stop::ObserveFailed(m) => format!("stopped: could not read the screen: {m}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StepLog {
    pub step: u32,
    pub action: String,
    pub outcome: String,
    pub method: Option<Method>,
    pub verified: bool,
    pub changed: Option<bool>,
    pub observe_ms: f64,
    pub model_ms: f64,
    pub act_ms: f64,
    pub usage: Usage,
    pub outline_nodes: usize,
    /// The model's raw answer.
    pub raw: String,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub stop: Stop,
    pub steps: Vec<StepLog>,
    pub total_ms: f64,
    pub state: TaskState,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Replace the `THIS` / `CURRENT_MONITOR` sentinels with the foreground (or named) window.
pub fn resolve_this(
    platform: &dyn Platform,
    action: &Action,
    window: Option<&str>,
) -> Result<Action, String> {
    let needs = matches!(action, Action::WindowOp { title, .. } if title == THIS)
        || matches!(action, Action::WindowMove { title, .. } if title == THIS);
    if !needs {
        return Ok(action.clone());
    }
    let obs = platform
        .observe(&ObserveRequest {
            include_tree: false,
            ..Default::default()
        })
        .map_err(|e| e.to_string())?;
    let win = match window {
        Some(q) => obs
            .windows
            .iter()
            .find(|w| w.title.to_lowercase().contains(&q.to_lowercase())),
        None => obs.windows.iter().find(|w| w.focused),
    }
    .ok_or("no foreground window to act on")?;
    let handle = format!("0x{:x}", win.id);
    Ok(match action {
        Action::WindowOp { op, .. } => Action::WindowOp {
            title: handle,
            op: *op,
        },
        Action::WindowMove { monitor, side, .. } => Action::WindowMove {
            title: handle,
            monitor: if monitor == CURRENT_MONITOR {
                win.monitor_id.clone().unwrap_or_else(|| "primary".into())
            } else {
                monitor.clone()
            },
            side: *side,
        },
        other => other.clone(),
    })
}

fn observe(platform: &dyn Platform, cfg: &AgentConfig) -> Result<Observation, String> {
    platform
        .observe(&ObserveRequest {
            window_title: cfg.window.clone(),
            depth: cfg.effort.max_depth() + 4,
            max_nodes: cfg.effort.max_nodes() * 3,
            ..Default::default()
        })
        .map_err(|e| e.to_string())
}

pub fn run(
    platform: &dyn Platform,
    model: &dyn Model,
    mut state: TaskState,
    cfg: &AgentConfig,
    cancel: &Cancel,
    on_state: &mut dyn FnMut(&TaskState),
    on_step: &mut dyn FnMut(&StepLog),
) -> Report {
    let started = Instant::now();
    let mut trimmer = Trimmer::new(cfg.effort.max_nodes(), cfg.effort.max_depth());
    let max = cfg.max_steps.unwrap_or(cfg.effort.max_steps());
    let mut logs: Vec<StepLog> = Vec::new();
    let mut steps_this_run = 0u32;
    let mut prev_digest: Option<u64> = None;
    let mut errors_in_a_row = 0u32;
    model.reset();
    // Follow only the user's last live instruction ("no wait, ...", "don't X, instead Y").
    let live = crate::intent::normalize(&state.task);
    if live != state.task {
        state.task = live;
    }

    // A killed run left an action in flight: its outcome is unknown.
    if let Some(a) = state.pending.take() {
        state.step += 1;
        state.history.push(HistoryItem {
            step: state.step,
            action: a,
            outcome: "interrupted before it finished; check the screen".into(),
            changed: None,
            verified: false,
        });
    }
    state.status = "running".into();
    on_state(&state);

    let stop = loop {
        if cancel.is_cancelled() {
            break Stop::Cancelled;
        }
        if steps_this_run >= max {
            break Stop::MaxSteps(max);
        }
        let t = Instant::now();
        let obs = match observe(platform, cfg) {
            Ok(o) => o,
            Err(e) => break Stop::ObserveFailed(e),
        };
        let observe_ms = ms(t);
        let outline = trimmer.render(&obs);
        // Verify the previous action by comparing what the screen looked like.
        if cfg.effort.verifies()
            && let (Some(pd), Some(last)) = (prev_digest, state.history.last_mut())
            && last.changed.is_none()
        {
            last.changed = Some(outline.digest != pd);
        }
        let req = StepRequest {
            task: &state.task,
            effort: cfg.effort,
            step: state.step + 1,
            steps_this_run,
            outline: &outline,
            history: &state.history,
            observation_id: obs.id,
        };
        let t = Instant::now();
        let reply = match model.step(&req) {
            Ok(r) => r,
            Err(e @ (ModelError::NotReady(_) | ModelError::Auth(_) | ModelError::Transport(_))) => {
                break Stop::ModelFailed(e.to_string());
            }
            Err(e) => {
                // A malformed reply costs a step but not the task.
                errors_in_a_row += 1;
                if errors_in_a_row >= MAX_CONSECUTIVE_ERRORS {
                    break Stop::ModelFailed(e.to_string());
                }
                steps_this_run += 1;
                continue;
            }
        };
        let model_ms = ms(t);
        let action = match reply.decision {
            Decision::Done(s) => break Stop::Done(s),
            Decision::Fail(r) => break Stop::ModelFailed(format!("the model gave up: {r}")),
            Decision::Act(a) => a,
        };
        let key = describe(&action);
        if key == state.last_key {
            state.streak += 1;
        } else {
            state.last_key = key.clone();
            state.streak = 1;
        }
        if state.streak >= REPEAT_LIMIT {
            break Stop::RepeatGuard(key);
        }
        if cfg.dry_run {
            logs.push(StepLog {
                step: state.step + 1,
                action: key,
                outcome: "dry run".into(),
                method: None,
                verified: false,
                changed: None,
                observe_ms,
                model_ms,
                act_ms: 0.0,
                usage: reply.usage,
                outline_nodes: outline.nodes,
                raw: reply.raw.clone(),
            });
            break Stop::DryRun(action);
        }
        state.pending = Some(action.clone());
        on_state(&state);
        let t = Instant::now();
        let result = platform.act(obs.id, &action, &cfg.act);
        let act_ms = ms(t);
        state.pending = None;
        state.step += 1;
        steps_this_run += 1;
        prev_digest = Some(outline.digest);
        let (outcome, method, verified, fatal) = match &result {
            Ok(r) => {
                errors_in_a_row = 0;
                (format!("ok: {}", r.note), Some(r.method), r.verified, None)
            }
            Err(e) => {
                errors_in_a_row += 1;
                let fatal = match e {
                    ActError::Elevated(w) => Some(Stop::ActionFailed(format!(
                        "'{w}' runs as administrator; Fathom cannot control it"
                    ))),
                    ActError::ApprovalRequired { label, .. } => {
                        Some(Stop::NeedsApproval(label.clone()))
                    }
                    ActError::Aborted(m) | ActError::UserActive(m) => {
                        Some(Stop::ActionFailed(format!("you were using the PC: {m}")))
                    }
                    _ => None,
                };
                (format!("error[{}]: {e}", e.kind()), None, false, fatal)
            }
        };
        state.history.push(HistoryItem {
            step: state.step,
            action: action.clone(),
            outcome: outcome.clone(),
            changed: None,
            verified,
        });
        let log = StepLog {
            step: state.step,
            action: key,
            outcome,
            method,
            verified,
            changed: None,
            observe_ms,
            model_ms,
            act_ms,
            usage: reply.usage,
            outline_nodes: outline.nodes,
            raw: reply.raw.clone(),
        };
        on_step(&log);
        logs.push(log);
        on_state(&state);
        if let Some(f) = fatal {
            break f;
        }
        if errors_in_a_row >= MAX_CONSECUTIVE_ERRORS {
            break Stop::ActionFailed(format!(
                "{MAX_CONSECUTIVE_ERRORS} failed actions in a row; last: {}",
                state
                    .history
                    .last()
                    .map(|h| h.outcome.as_str())
                    .unwrap_or("")
            ));
        }
        // Quiet methods land at once; give window messages and keystrokes a moment.
        if !matches!(method, Some(Method::Uia)) {
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    };

    // `changed` of the very last step needs one more look.
    if cfg.effort.verifies()
        && !cfg.dry_run
        && matches!(stop, Stop::Done(_))
        && let (Some(pd), Some(last)) = (prev_digest, state.history.last_mut())
        && last.changed.is_none()
        && let Ok(o) = observe(platform, cfg)
    {
        last.changed = Some(trimmer.render(&o).digest != pd);
    }
    // Back-fill `changed` into the logs from the history.
    for l in &mut logs {
        l.changed = state
            .history
            .iter()
            .find(|h| h.step == l.step)
            .and_then(|h| h.changed);
    }
    state.status = match &stop {
        Stop::Done(_) => "done".into(),
        other => other.label(),
    };
    state.updated_unix = unix_now();
    on_state(&state);
    Report {
        stop,
        steps: logs,
        total_ms: ms(started),
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::cell::RefCell;
    use std::sync::Mutex;

    /// A platform where every action succeeds and the screen never changes.
    struct Fake {
        acts: RefCell<Vec<Action>>,
    }

    impl Platform for Fake {
        fn observe(&self, _: &ObserveRequest) -> Result<Observation, PlatformError> {
            Ok(Observation {
                id: 1,
                ..Default::default()
            })
        }
        fn act(&self, _: u64, a: &Action, _: &ActOptions) -> Result<ActResult, ActError> {
            self.acts.borrow_mut().push(a.clone());
            Ok(ActResult {
                method: Method::Uia,
                verified: true,
                note: "fake".into(),
                millis: 0.0,
            })
        }
    }

    struct Script(Mutex<Vec<Decision>>);

    impl Model for Script {
        fn name(&self) -> String {
            "script".into()
        }
        fn step(&self, _: &StepRequest<'_>) -> Result<StepReply, ModelError> {
            let mut v = self.0.lock().unwrap();
            let d = if v.is_empty() {
                Decision::Done("end".into())
            } else {
                v.remove(0)
            };
            Ok(StepReply {
                decision: d,
                usage: Usage::default(),
                millis: 0.0,
                raw: String::new(),
            })
        }
    }

    fn key(c: &str) -> Decision {
        Decision::Act(Action::Key {
            chord: c.into(),
            window: None,
        })
    }

    fn go(m: &Script, effort: Effort, max: Option<u32>, cancel: &Cancel) -> Report {
        let p = Fake {
            acts: RefCell::new(vec![]),
        };
        let cfg = AgentConfig {
            effort,
            max_steps: max,
            window: None,
            act: ActOptions::default(),
            dry_run: false,
        };
        let st = TaskState::new("t", effort, "script", None);
        run(&p, m, st, &cfg, cancel, &mut |_| {}, &mut |_| {})
    }

    #[test]
    fn runs_to_done_and_verifies() {
        let m = Script(Mutex::new(vec![key("a"), key("b")]));
        let r = go(&m, Effort::Normal, None, &Cancel::new());
        assert!(matches!(r.stop, Stop::Done(_)));
        assert_eq!(r.state.step, 2);
        // The fake screen never changes, so verification reports "no change".
        assert!(r.state.history.iter().all(|h| h.changed == Some(false)));
        assert_eq!(r.state.status, "done");
    }

    #[test]
    fn repeat_guard_stops_on_fourth_identical() {
        let m = Script(Mutex::new(vec![
            key("a"),
            key("a"),
            key("a"),
            key("a"),
            key("a"),
        ]));
        let r = go(&m, Effort::Normal, None, &Cancel::new());
        assert!(matches!(r.stop, Stop::RepeatGuard(_)), "{:?}", r.stop);
        assert_eq!(r.state.step, 3, "three allowed, fourth refused");
    }

    #[test]
    fn different_actions_reset_the_streak() {
        let m = Script(Mutex::new(vec![
            key("a"),
            key("a"),
            key("b"),
            key("a"),
            key("a"),
        ]));
        let r = go(&m, Effort::Normal, None, &Cancel::new());
        assert!(matches!(r.stop, Stop::Done(_)));
    }

    #[test]
    fn step_limit_and_cancel() {
        let acts: Vec<Decision> = (0..20).map(|i| key(&format!("f{}", i % 12 + 1))).collect();
        let r = go(
            &Script(Mutex::new(acts.clone())),
            Effort::Normal,
            Some(5),
            &Cancel::new(),
        );
        assert_eq!(r.stop, Stop::MaxSteps(5));
        assert_eq!(r.state.step, 5);
        let c = Cancel::new();
        c.cancel();
        let r = go(&Script(Mutex::new(acts)), Effort::Normal, None, &c);
        assert_eq!(r.stop, Stop::Cancelled);
        assert_eq!(r.state.step, 0);
    }

    #[test]
    fn instant_is_one_step() {
        let m = Script(Mutex::new(vec![key("a"), key("b")]));
        let r = go(&m, Effort::Instant, None, &Cancel::new());
        assert_eq!(r.stop, Stop::MaxSteps(1));
        assert_eq!(
            r.state.history[0].changed, None,
            "instant does not re-read the screen"
        );
    }

    #[test]
    fn resume_marks_interrupted_action() {
        let mut st = TaskState::new("t", Effort::Normal, "script", None);
        st.pending = Some(Action::ReleaseAll);
        st.step = 2;
        let p = Fake {
            acts: RefCell::new(vec![]),
        };
        let cfg = AgentConfig {
            effort: Effort::Normal,
            max_steps: None,
            window: None,
            act: ActOptions::default(),
            dry_run: false,
        };
        let m = Script(Mutex::new(vec![]));
        let r = run(&p, &m, st, &cfg, &Cancel::new(), &mut |_| {}, &mut |_| {});
        assert_eq!(r.state.history[0].step, 3);
        assert!(r.state.history[0].outcome.contains("interrupted"));
        assert!(r.state.pending.is_none());
    }

    #[test]
    fn state_round_trips() {
        let dir = std::env::temp_dir().join(format!("fathom-state-{}", std::process::id()));
        let p = dir.join("task.json");
        let mut st = TaskState::new("open notes", Effort::Deep, "m", Some("Notepad".into()));
        st.pending = Some(Action::ReleaseAll);
        st.save(&p).unwrap();
        let back = TaskState::load(&p).unwrap();
        assert_eq!(back.task, "open notes");
        assert_eq!(back.effort, Effort::Deep);
        assert_eq!(back.pending, Some(Action::ReleaseAll));
        let _ = std::fs::remove_dir_all(dir);
    }
}
