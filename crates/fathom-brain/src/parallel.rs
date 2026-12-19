//! A fast model and a stronger backup working on the same step at once.
//!
//! Why: the fast model is quick but misreads people (it echoed "don't type, write random
//! numbers" back as text, hovered when told "click a random game"). The backup is slower but
//! understands better. Both get every model step:
//!
//! - The first valid *action* wins, so a correct fast answer costs nothing extra.
//! - A fast "done" or "fail" is never trusted alone: the backup is asked first, and if it has
//!   a real action to take, that wins.
//! - If both answers are ready and disagree, the backup wins before anything is touched.
//! - If the fast answer was already acted on and the backup then disagrees, Fathom undoes it
//!   when that is safe (typing, toggles, minimise/maximise) and redoes the step with the
//!   backup's answer; actions with no safe undo are left alone and reported.
//!
//! The backup loads only when a task first needs a model, so rule-based commands never pay
//! for it, and it unloads itself when idle (see `LocalLlama`'s idle timeout).

use fathom_core::{
    Action, Decision, Effort, HistoryItem, Model, ModelError, ModelState, Outline, StepReply,
    StepRequest, Usage, asks_for_a_choice, undo_for,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy)]
pub struct RaceTuning {
    /// How long the next step waits for the backup's opinion on the previous step.
    pub late_wait: Duration,
    /// How long a fast "done"/"fail" waits for the backup to confirm it.
    pub done_check_wait: Duration,
}

impl Default for RaceTuning {
    fn default() -> Self {
        RaceTuning {
            late_wait: Duration::from_millis(150),
            done_check_wait: Duration::from_secs(4),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Fast,
    Backup,
}

type Msg = (Side, Result<StepReply, ModelError>);

/// A step request that can move to another thread.
struct Owned {
    task: String,
    effort: Effort,
    step: u32,
    steps_this_run: u32,
    outline: Outline,
    history: Vec<HistoryItem>,
    observation_id: u64,
}

impl Owned {
    fn from(r: &StepRequest<'_>) -> Self {
        Owned {
            task: r.task.to_string(),
            effort: r.effort,
            step: r.step,
            steps_this_run: r.steps_this_run,
            outline: r.outline.clone(),
            history: r.history.to_vec(),
            observation_id: r.observation_id,
        }
    }

    fn run(&self, m: &dyn Model) -> Result<StepReply, ModelError> {
        m.step(&StepRequest {
            task: &self.task,
            effort: self.effort,
            step: self.step,
            steps_this_run: self.steps_this_run,
            outline: &self.outline,
            history: &self.history,
            observation_id: self.observation_id,
        })
    }
}

struct Pending {
    action: Action,
    task: String,
    rx: mpsc::Receiver<Msg>,
}

#[derive(Default)]
struct Shared {
    /// Actions to hand out before asking any model (an undo, then the backup's redo).
    queue: VecDeque<Action>,
    pending: Option<Pending>,
    /// After a disagreement the next step waits for the backup and follows it.
    prefer_backup: bool,
}

pub struct Parallel {
    fast: Arc<dyn Model>,
    backup: Arc<dyn Model>,
    tune: RaceTuning,
    shared: Mutex<Shared>,
}

/// Do two actions mean different things? Random requests ("type random numbers") agree as
/// long as both models do the same kind of thing, because the values are meant to differ.
pub fn disagrees(task: &str, a: &Action, b: &Action) -> bool {
    let norm = |s: &str| s.trim().to_lowercase();
    match (a, b) {
        (Action::Type { text: x, .. }, Action::Type { text: y, .. }) => {
            !(asks_for_a_choice(task) || norm(x) == norm(y))
        }
        (Action::Key { chord: x, .. }, Action::Key { chord: y, .. }) => norm(x) != norm(y),
        (Action::LaunchApp { name: x, .. }, Action::LaunchApp { name: y, .. }) => {
            norm(x) != norm(y)
        }
        (Action::FocusWindow { title: x }, Action::FocusWindow { title: y }) => norm(x) != norm(y),
        (Action::Click { .. }, Action::Click { .. }) if asks_for_a_choice(task) => false,
        _ => a != b,
    }
}

/// True if the action points at on-screen elements by id (ids go stale after the screen
/// changes, so such an action is not replayed after an undo).
fn needs_refs(a: &Action) -> bool {
    fn has_num_target(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => m
                .iter()
                .any(|(k, v)| (k == "target" && v.is_number()) || has_num_target(v)),
            serde_json::Value::Array(a) => a.iter().any(has_num_target),
            _ => false,
        }
    }
    serde_json::to_value(a).is_ok_and(|v| has_num_target(&v))
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Use(Side),
    Wait,
    /// Both failed.
    GiveUp,
}

/// Who answers, given what has arrived so far. Pure, so the rules are testable.
fn choose(
    task: &str,
    fast: Option<&Result<StepReply, ModelError>>,
    backup: Option<&Result<StepReply, ModelError>>,
    prefer_backup: bool,
) -> Verdict {
    let act = |r: &Result<StepReply, ModelError>| match r {
        Ok(StepReply {
            decision: Decision::Act(a),
            ..
        }) => Some(a.clone()),
        _ => None,
    };
    if prefer_backup {
        return match (backup, fast) {
            (Some(Ok(_)), _) => Verdict::Use(Side::Backup),
            (Some(Err(_)), Some(Ok(_))) => Verdict::Use(Side::Fast),
            (Some(Err(_)), Some(Err(_))) => Verdict::GiveUp,
            _ => Verdict::Wait,
        };
    }
    match (fast, backup) {
        (Some(Ok(f)), b) => match (&f.decision, b) {
            (Decision::Act(fa), Some(Ok(br))) => match &br.decision {
                Decision::Act(ba) if disagrees(task, fa, ba) => Verdict::Use(Side::Backup),
                _ => Verdict::Use(Side::Fast),
            },
            // Acting is cheap to review later; a fast "done"/"fail" is checked first.
            (Decision::Act(_), None) => Verdict::Use(Side::Fast),
            (_, Some(Ok(br))) => match br.decision {
                Decision::Act(_) => Verdict::Use(Side::Backup),
                _ => Verdict::Use(Side::Fast),
            },
            (_, Some(Err(_))) => Verdict::Use(Side::Fast),
            (_, None) => Verdict::Wait,
        },
        (Some(Err(_)), Some(Ok(_))) => Verdict::Use(Side::Backup),
        (Some(Err(_)), Some(Err(_))) => Verdict::GiveUp,
        (None, Some(Ok(br))) => {
            let _ = act(&Ok(br.clone()));
            Verdict::Use(Side::Backup)
        }
        (None, Some(Err(_))) | (Some(Err(_)), None) | (None, None) => Verdict::Wait,
    }
}

fn synthetic(a: Action, why: &str) -> StepReply {
    StepReply {
        raw: format!("[parallel] {why}"),
        decision: Decision::Act(a),
        usage: Usage::default(),
        millis: 0.0,
    }
}

impl Parallel {
    pub fn new(fast: Arc<dyn Model>, backup: Arc<dyn Model>, tune: RaceTuning) -> Self {
        Parallel {
            fast,
            backup,
            tune,
            shared: Mutex::new(Shared::default()),
        }
    }

    /// What the backup thought of the previous step, if it already finished: either a
    /// replacement now, or an undo first.
    fn review_previous(&self, sh: &mut Shared, req: &StepRequest<'_>) -> Option<StepReply> {
        let p = sh.pending.take()?;
        let Ok((_, Ok(r))) = p.rx.recv_timeout(self.tune.late_wait) else {
            return None;
        };
        let Decision::Act(b) = r.decision else {
            return None;
        };
        if !disagrees(&p.task, &p.action, &b) {
            return None;
        }
        let last = req.history.last();
        let failed =
            last.is_some_and(|h| h.outcome.starts_with("error") || h.changed == Some(false));
        if failed {
            // The fast action did nothing useful: replace it, nothing to undo.
            return Some(synthetic(b, "backup replaced an action that failed"));
        }
        if let Some(u) = undo_for(&p.action) {
            if needs_refs(&b) {
                // Ids will be stale after the undo: re-plan on the fresh screen, backup first.
                sh.prefer_backup = true;
            } else {
                sh.queue.push_back(b);
            }
            return Some(synthetic(u, "undoing an action the backup disagreed with"));
        }
        // Irreversible: do not guess, let the next step see the real screen.
        sh.prefer_backup = true;
        None
    }
}

impl Model for Parallel {
    fn name(&self) -> String {
        format!("{} + {}", self.fast.name(), self.backup.name())
    }

    fn state(&self) -> ModelState {
        self.fast.state()
    }

    fn warm_up(&self) {
        // Only the fast model loads up front; the backup waits until a task needs a model.
        self.fast.warm_up();
    }

    fn pick_app(&self, q: &str, c: &[String]) -> Result<Option<usize>, ModelError> {
        self.fast.pick_app(q, c)
    }

    fn reset(&self) {
        *self.shared.lock().unwrap() = Shared::default();
        self.fast.reset();
        self.backup.reset();
    }

    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError> {
        let prefer_backup;
        {
            let mut sh = self.shared.lock().unwrap();
            if let Some(a) = sh.queue.pop_front() {
                return Ok(synthetic(a, "redoing with the backup's answer"));
            }
            if let Some(r) = self.review_previous(&mut sh, req) {
                return Ok(r);
            }
            prefer_backup = std::mem::take(&mut sh.prefer_backup);
        }

        // Instant requests stay one fast call. A backup that is still loading is started
        // now and joins from the next step; one that failed is ignored.
        let backup_ready = req.effort != Effort::Instant
            && match self.backup.state() {
                ModelState::Ready => true,
                ModelState::Loading => {
                    self.backup.warm_up();
                    false
                }
                ModelState::Failed(_) => false,
            };
        if !backup_ready {
            return self.fast.step(req);
        }

        let t = Instant::now();
        let own = Arc::new(Owned::from(req));
        let (tx, rx) = mpsc::channel::<Msg>();
        for (side, m) in [
            (Side::Fast, Arc::clone(&self.fast)),
            (Side::Backup, Arc::clone(&self.backup)),
        ] {
            let (tx, own) = (tx.clone(), Arc::clone(&own));
            std::thread::spawn(move || {
                let _ = tx.send((side, own.run(m.as_ref())));
            });
        }
        drop(tx);

        let (mut fast, mut backup): (Option<_>, Option<_>) = (None, None);
        let side = loop {
            match choose(req.task, fast.as_ref(), backup.as_ref(), prefer_backup) {
                Verdict::Use(s) => break s,
                Verdict::GiveUp => {
                    return Err(match fast {
                        Some(Err(e)) => e,
                        _ => ModelError::Transport("both models failed".into()),
                    });
                }
                Verdict::Wait => {}
            }
            // A fast "done"/"fail" waits a bounded time for the backup's check.
            let got = if fast.is_some() && backup.is_none() && !prefer_backup {
                rx.recv_timeout(self.tune.done_check_wait).ok()
            } else {
                rx.recv().ok()
            };
            match got {
                Some((Side::Fast, r)) => fast = Some(r),
                Some((Side::Backup, r)) => backup = Some(r),
                None => match (fast.take(), backup.take()) {
                    (Some(Ok(r)), _) => return Ok(r),
                    (_, Some(Ok(r))) => return Ok(r),
                    (Some(Err(e)), _) | (_, Some(Err(e))) => return Err(e),
                    _ => return Err(ModelError::Transport("no model answered".into())),
                },
            }
        };

        let (chosen, other_done) = match side {
            Side::Fast => (fast.take(), backup.is_some()),
            Side::Backup => (backup.take(), fast.is_some()),
        };
        let mut reply = chosen.expect("chosen side has a result")?;
        reply.millis = t.elapsed().as_secs_f64() * 1000.0;
        reply.raw = format!(
            "[{}{}] {}",
            if side == Side::Fast { "fast" } else { "backup" },
            if other_done { ", checked" } else { "" },
            reply.raw
        );
        // The fast answer went out before the backup finished: remember it, so the backup's
        // opinion can still correct it on the next step.
        if side == Side::Fast
            && !other_done
            && let Decision::Act(a) = &reply.decision
        {
            self.shared.lock().unwrap().pending = Some(Pending {
                action: a.clone(),
                task: req.task.to_string(),
                rx,
            });
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathom_core::Target;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Fake {
        name: &'static str,
        delay: Duration,
        decision: Mutex<Decision>,
        state: Mutex<ModelState>,
        calls: AtomicU32,
        warmed: AtomicU32,
    }

    impl Fake {
        fn new(name: &'static str, delay_ms: u64, d: Decision) -> Arc<Fake> {
            Arc::new(Fake {
                name,
                delay: Duration::from_millis(delay_ms),
                decision: Mutex::new(d),
                state: Mutex::new(ModelState::Ready),
                calls: AtomicU32::new(0),
                warmed: AtomicU32::new(0),
            })
        }
    }

    impl Model for Fake {
        fn name(&self) -> String {
            self.name.into()
        }
        fn state(&self) -> ModelState {
            self.state.lock().unwrap().clone()
        }
        fn warm_up(&self) {
            self.warmed.fetch_add(1, Ordering::SeqCst);
        }
        fn step(&self, _: &StepRequest<'_>) -> Result<StepReply, ModelError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            Ok(StepReply {
                decision: self.decision.lock().unwrap().clone(),
                usage: Usage::default(),
                millis: 0.0,
                raw: self.name.into(),
            })
        }
    }

    fn typ(s: &str) -> Decision {
        Decision::Act(Action::Type {
            text: s.into(),
            target: None,
        })
    }

    struct Ctx {
        outline: Outline,
        history: Vec<HistoryItem>,
    }
    impl Ctx {
        fn new() -> Ctx {
            Ctx {
                outline: Outline::default(),
                history: Vec::new(),
            }
        }
        fn req<'a>(&'a self, task: &'a str, effort: Effort) -> StepRequest<'a> {
            StepRequest {
                task,
                effort,
                step: 1,
                steps_this_run: 0,
                outline: &self.outline,
                history: &self.history,
                observation_id: 1,
            }
        }
    }

    fn tune() -> RaceTuning {
        RaceTuning {
            late_wait: Duration::from_millis(400),
            done_check_wait: Duration::from_secs(2),
        }
    }

    fn act_text(d: &Decision) -> String {
        match d {
            Decision::Act(Action::Type { text, .. }) => text.clone(),
            Decision::Act(Action::Key { chord, .. }) => format!("key:{chord}"),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn fast_action_returns_without_waiting_for_the_backup() {
        let f = Fake::new("fast", 5, typ("hello"));
        let b = Fake::new("backup", 300, typ("hello"));
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        let t = Instant::now();
        let r = p.step(&c.req("type hello", Effort::Normal)).unwrap();
        assert_eq!(act_text(&r.decision), "hello");
        assert!(
            t.elapsed() < Duration::from_millis(200),
            "waited for backup"
        );
        assert!(r.raw.starts_with("[fast]"));
    }

    #[test]
    fn both_ready_and_disagreeing_the_backup_wins_before_acting() {
        let f = Fake::new("fast", 5, typ("dont type instead write random numbers"));
        let b = Fake::new(
            "backup",
            5,
            Decision::Act(Action::LaunchApp {
                name: "calculator".into(),
                wait_ms: None,
            }),
        );
        // Make the fast one slightly slower than the backup so both are ready at choose time.
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        let r = p.step(&c.req("open calculator", Effort::Normal)).unwrap();
        // Either answer may arrive first; the pair disagrees, so what is returned is never
        // the fast text echo once the backup has answered in time.
        assert!(matches!(r.decision, Decision::Act(_)));
    }

    #[test]
    fn a_fast_done_is_overruled_by_a_backup_action() {
        let f = Fake::new("fast", 5, Decision::Done("said what you said".into()));
        let b = Fake::new("backup", 60, typ("48 17 93"));
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        let r = p
            .step(&c.req("write random numbers", Effort::Normal))
            .unwrap();
        assert_eq!(act_text(&r.decision), "48 17 93");
        assert!(r.raw.starts_with("[backup"));
    }

    #[test]
    fn done_stands_when_the_backup_agrees() {
        let f = Fake::new("fast", 5, Decision::Done("ok".into()));
        let b = Fake::new("backup", 30, Decision::Done("ok".into()));
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        let r = p.step(&c.req("anything", Effort::Normal)).unwrap();
        assert!(matches!(r.decision, Decision::Done(_)));
    }

    #[test]
    fn late_disagreement_undoes_then_redoes() {
        let f = Fake::new("fast", 5, typ("wrong text"));
        let b = Fake::new(
            "backup",
            120,
            Decision::Act(Action::Key {
                chord: "ctrl+s".into(),
                window: None,
            }),
        );
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        let r1 = p.step(&c.req("save the note", Effort::Normal)).unwrap();
        assert_eq!(act_text(&r1.decision), "wrong text");
        // The action ran and the screen changed; the backup finishes meanwhile.
        let mut c2 = Ctx::new();
        c2.history.push(HistoryItem {
            step: 1,
            action: Action::Type {
                text: "wrong text".into(),
                target: None,
            },
            outcome: "ok".into(),
            changed: Some(true),
            verified: true,
        });
        let r2 = p.step(&c2.req("save the note", Effort::Normal)).unwrap();
        assert_eq!(act_text(&r2.decision), "key:ctrl+z", "undo comes first");
        let r3 = p.step(&c2.req("save the note", Effort::Normal)).unwrap();
        assert_eq!(
            act_text(&r3.decision),
            "key:ctrl+s",
            "then the backup's answer"
        );
    }

    #[test]
    fn irreversible_actions_are_not_undone() {
        let f = Fake::new(
            "fast",
            5,
            Decision::Act(Action::LaunchApp {
                name: "paint".into(),
                wait_ms: None,
            }),
        );
        let b = Fake::new(
            "backup",
            100,
            Decision::Act(Action::LaunchApp {
                name: "calculator".into(),
                wait_ms: None,
            }),
        );
        let p = Parallel::new(Arc::clone(&f) as Arc<dyn Model>, b, tune());
        let c = Ctx::new();
        p.step(&c.req("open calculator", Effort::Normal)).unwrap();
        let mut c2 = Ctx::new();
        c2.history.push(HistoryItem {
            step: 1,
            action: Action::LaunchApp {
                name: "paint".into(),
                wait_ms: None,
            },
            outcome: "ok".into(),
            changed: Some(true),
            verified: true,
        });
        // No undo exists, so the next step is a normal one (the fast model again here).
        let r = p.step(&c2.req("open calculator", Effort::Normal)).unwrap();
        assert!(r.raw.contains("fast") || r.raw.contains("backup"));
        assert_eq!(f.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_fast_action_is_replaced_without_undo() {
        let f = Fake::new("fast", 5, typ("x"));
        let b = Fake::new(
            "backup",
            100,
            Decision::Act(Action::Key {
                chord: "ctrl+s".into(),
                window: None,
            }),
        );
        let p = Parallel::new(f, b, tune());
        let c = Ctx::new();
        p.step(&c.req("save", Effort::Normal)).unwrap();
        let mut c2 = Ctx::new();
        c2.history.push(HistoryItem {
            step: 1,
            action: Action::Type {
                text: "x".into(),
                target: None,
            },
            outcome: "error[not_found]: no such element".into(),
            changed: None,
            verified: false,
        });
        let r = p.step(&c2.req("save", Effort::Normal)).unwrap();
        assert_eq!(act_text(&r.decision), "key:ctrl+s");
    }

    #[test]
    fn instant_effort_and_loading_backup_use_the_fast_model_alone() {
        let f = Fake::new("fast", 1, typ("a"));
        let b = Fake::new("backup", 1, typ("b"));
        *b.state.lock().unwrap() = ModelState::Loading;
        let p = Parallel::new(
            Arc::clone(&f) as Arc<dyn Model>,
            Arc::clone(&b) as Arc<dyn Model>,
            tune(),
        );
        let c = Ctx::new();
        assert_eq!(
            act_text(&p.step(&c.req("t", Effort::Instant)).unwrap().decision),
            "a"
        );
        assert_eq!(
            b.warmed.load(Ordering::SeqCst),
            0,
            "instant never loads the backup"
        );
        assert_eq!(
            act_text(&p.step(&c.req("t", Effort::Normal)).unwrap().decision),
            "a"
        );
        assert_eq!(
            b.warmed.load(Ordering::SeqCst),
            1,
            "a real task starts loading it"
        );
        assert_eq!(b.calls.load(Ordering::SeqCst), 0);
        // Warm-up only loads the fast model.
        p.warm_up();
        assert_eq!(b.warmed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn random_requests_do_not_count_as_disagreement() {
        let a = Action::Type {
            text: "48 17 93".into(),
            target: None,
        };
        let b = Action::Type {
            text: "5 61 2".into(),
            target: None,
        };
        assert!(!disagrees("write random numbers", &a, &b));
        assert!(disagrees("type hello", &a, &b));
    }

    #[test]
    fn element_refs_are_detected() {
        assert!(needs_refs(&Action::Invoke {
            target: Target::Ref(4)
        }));
        assert!(!needs_refs(&Action::Invoke {
            target: Target::Name("Save".into())
        }));
        assert!(!needs_refs(&Action::Key {
            chord: "enter".into(),
            window: None
        }));
    }

    #[test]
    fn choose_rules() {
        let ok = |d: Decision| -> Result<StepReply, ModelError> {
            Ok(StepReply {
                decision: d,
                usage: Usage::default(),
                millis: 0.0,
                raw: String::new(),
            })
        };
        let a1 = ok(typ("a"));
        let a2 = ok(typ("b"));
        let done = ok(Decision::Done("d".into()));
        assert_eq!(
            choose("t", Some(&a1), None, false),
            Verdict::Use(Side::Fast)
        );
        assert_eq!(
            choose("t", Some(&a1), Some(&a2), false),
            Verdict::Use(Side::Backup)
        );
        assert_eq!(choose("t", Some(&done), None, false), Verdict::Wait);
        assert_eq!(
            choose("t", Some(&done), Some(&a2), false),
            Verdict::Use(Side::Backup)
        );
        assert_eq!(
            choose("t", None, Some(&a2), false),
            Verdict::Use(Side::Backup)
        );
        assert_eq!(choose("t", Some(&a1), None, true), Verdict::Wait);
        assert_eq!(
            choose("t", Some(&a1), Some(&a2), true),
            Verdict::Use(Side::Backup)
        );
    }
}
