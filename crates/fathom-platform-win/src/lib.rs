//! Windows backend for Fathom. On other targets this crate is empty.
#![cfg(windows)]

mod act;
pub mod apps;
mod capture;
mod clipboard;
mod dpi;
mod input;
mod launch;
mod monitors;
mod uia;
mod windows;
mod winmgmt;

use fathom_core::{
    ActError, ActOptions, ActResult, Action, Observation, ObserveRequest, Platform, PlatformError,
    Timing, UiTree, WindowInfo,
};
use std::{
    cell::{Cell, RefCell},
    time::Instant,
};
use uiautomation::{UIAutomation, UIElement};

pub use capture::{CaptureMethod, capture_bounds, write_png};
pub use dpi::PhysicalPixels;

/// What the last `observe` saw. Element refs are only valid against this snapshot.
pub(crate) struct Snapshot {
    pub id: u64,
    pub window: Option<WindowInfo>,
    pub tree: Option<UiTree>,
    /// Live elements, index = ref_id - 1.
    pub elements: Vec<UIElement>,
    /// The target window is elevated: no tree, every element action is refused.
    pub elevated: bool,
    /// Keeps the UIAutomation instance (and its COM state) alive for the elements.
    pub _auto: Option<UIAutomation>,
}

pub struct WinPlatform {
    next_obs: Cell<u64>,
    pub(crate) snap: RefCell<Option<Snapshot>>,
}

impl WinPlatform {
    pub fn new() -> Self {
        WinPlatform {
            next_obs: Cell::new(1),
            snap: RefCell::new(None),
        }
    }

    pub fn monitors(&self) -> Result<Vec<fathom_core::MonitorInfo>, PlatformError> {
        let _px = PhysicalPixels::enter().map_err(be)?;
        monitors::list().map_err(be)
    }

    pub fn windows(&self) -> Result<Vec<WindowInfo>, PlatformError> {
        let _px = PhysicalPixels::enter().map_err(be)?;
        let mons = monitors::list().map_err(be)?;
        Ok(windows::list(&mons))
    }
}

impl Default for WinPlatform {
    fn default() -> Self {
        Self::new()
    }
}

fn be(e: std::io::Error) -> PlatformError {
    PlatformError::Backend(e.to_string())
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

impl Platform for WinPlatform {
    fn app_index(&self, refresh: bool) -> Result<Vec<fathom_core::AppEntry>, PlatformError> {
        apps::load(refresh)
            .map(|(e, _)| e)
            .map_err(PlatformError::Backend)
    }

    fn observe(&self, req: &ObserveRequest) -> Result<Observation, PlatformError> {
        let _px = PhysicalPixels::enter().map_err(be)?;
        // Every observation replaces the snapshot, so refs from older ones go stale.
        let mut obs = Observation {
            id: self.next_obs.get(),
            ..Observation::default()
        };
        self.next_obs.set(obs.id + 1);
        let mut snap = Snapshot {
            id: obs.id,
            window: None,
            tree: None,
            elements: Vec::new(),
            elevated: false,
            _auto: None,
        };

        let t = Instant::now();
        let mons = monitors::list().map_err(be)?;
        let wins = windows::list(&mons);
        obs.timings.push(Timing {
            stage: "enumerate".into(),
            millis: ms(t),
        });

        // Target window: title match, else foreground.
        let target = match &req.window_title {
            Some(q) => wins.iter().find(|w| windows::matches_query(w, q)),
            None => wins.iter().find(|w| w.focused),
        };
        snap.window = target.cloned();

        if req.include_tree {
            match target {
                None => {
                    obs.ui_error = Some(match &req.window_title {
                        Some(q) => format!("no visible window title contains '{q}'"),
                        None => "no foreground window".into(),
                    })
                }
                Some(w) if w.elevated => {
                    snap.elevated = true;
                    obs.ui_error = Some(format!(
                        "'{}' is elevated (admin): UI Automation and input are blocked from a normal process",
                        w.title
                    ))
                }
                Some(w) => {
                    let t = Instant::now();
                    match uia::walk(w, req) {
                        Ok(walked) => {
                            obs.ui_tree = Some(walked.tree.clone());
                            snap.tree = Some(walked.tree);
                            snap.elements = walked.elements;
                            snap._auto = Some(walked.auto);
                        }
                        Err(e) => obs.ui_error = Some(format!("UI Automation failed: {e}")),
                    }
                    obs.timings.push(Timing {
                        stage: "uia".into(),
                        millis: ms(t),
                    });
                }
            }
        }

        if let Some(path) = &req.screenshot {
            let t = Instant::now();
            let bounds = match &req.monitor {
                Some(id) => mons
                    .iter()
                    .find(|m| &m.id == id)
                    .map(|m| m.bounds)
                    .ok_or_else(|| PlatformError::Backend(format!("no monitor with id {id}")))?,
                None => match target {
                    Some(w) => w.bounds,
                    None => mons
                        .iter()
                        .find(|m| m.primary)
                        .map(|m| m.bounds)
                        .unwrap_or_default(),
                },
            };
            let (w, h, rgba) = capture_bounds(bounds, CaptureMethod::Gdi).map_err(be)?;
            obs.timings.push(Timing {
                stage: "capture".into(),
                millis: ms(t),
            });
            let t = Instant::now();
            write_png(path, w, h, &rgba).map_err(be)?;
            obs.timings.push(Timing {
                stage: "png".into(),
                millis: ms(t),
            });
            obs.screenshot = Some(path.clone());
        }

        obs.monitors = mons;
        obs.windows = wins;
        *self.snap.borrow_mut() = Some(snap);
        Ok(obs)
    }

    fn act(
        &self,
        observation_id: u64,
        action: &Action,
        opts: &ActOptions,
    ) -> Result<ActResult, ActError> {
        if fathom_core::is_killed()
            && !matches!(action, Action::ReleaseAll | Action::Release { .. })
        {
            return Err(ActError::Aborted("kill switch pressed".into()));
        }
        let _px = PhysicalPixels::enter().map_err(|e| ActError::Backend(e.to_string()))?;
        let started = std::time::Instant::now();
        let r = self
            .guard(observation_id, action)
            .and_then(|_| self.act_inner(observation_id, action, opts));
        log_act(action, &r, started.elapsed().as_secs_f64() * 1000.0);
        r
    }
}

/// One JSONL record per action. Text the user may not want kept (typed, pasted or set
/// values) is reduced to its length.
fn log_act(action: &Action, r: &Result<ActResult, ActError>, ms: f64) {
    let mut a = serde_json::to_value(action).unwrap_or_default();
    if let Some(o) = a.as_object_mut() {
        for k in ["text", "value"] {
            if let Some(v) = o.get(k).and_then(|v| v.as_str()).map(|s| s.chars().count()) {
                o.insert(k.into(), serde_json::json!(format!("<{v} chars>")));
            }
        }
    }
    let rec = match r {
        Ok(x) => serde_json::json!({"action": a, "ok": true, "method": x.method,
            "verified": x.verified, "note": x.note, "ms": ms}),
        Err(e) => serde_json::json!({"action": a, "ok": false, "error": e.kind(),
            "detail": e.to_string(), "ms": ms}),
    };
    fathom_core::action_log("act", rec);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fathom_core::Target;

    /// Needs a desktop session (monitors, windows), so it is skipped on headless CI:
    /// `cargo test -p fathom-platform-win -- --ignored`.
    #[test]
    #[ignore = "needs an interactive desktop session"]
    fn old_observation_ids_are_rejected_as_stale() {
        let p = WinPlatform::new();
        let req = ObserveRequest {
            include_tree: false,
            ..ObserveRequest::default()
        };
        let a = p.observe(&req).unwrap();
        let b = p.observe(&req).unwrap();
        assert!(b.id > a.id);
        let toggle = Action::Toggle {
            target: Target::Ref(1),
        };
        let err = p.act(a.id, &toggle, &ActOptions::default()).unwrap_err();
        assert!(
            matches!(err, ActError::Stale { given, current } if given == a.id && current == b.id),
            "{err}"
        );
        // The current id passes the fence (and then fails later: there is no tree to act on).
        let err = p.act(b.id, &toggle, &ActOptions::default()).unwrap_err();
        assert!(!matches!(err, ActError::Stale { .. }), "{err}");
    }
}
