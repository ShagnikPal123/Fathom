use crate::{
    ax::{self, Element},
    display,
    input::{self, Input},
    types::*,
};
use objc2_app_kit::NSWorkspace;
use objc2_core_graphics::CGPreflightScreenCaptureAccess;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

struct Snapshot {
    id: ObservationId,
    pid: i32,
    elements: HashMap<u32, Element>,
    windows: HashMap<u32, Element>,
}

pub struct MacPlatform {
    next_obs: AtomicU64,
    snap: Mutex<Option<Snapshot>>,
    input: Input,
}

fn frontmost_pid() -> Option<i32> {
    // SAFETY-free: NSWorkspace calls are safe in objc2-app-kit 0.3.
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
}

fn app_name(pid: i32) -> String {
    objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|a| a.localizedName())
        .map(|n| n.to_string())
        .unwrap_or_default()
}

impl MacPlatform {
    pub fn new() -> Result<Self> {
        Ok(Self {
            next_obs: AtomicU64::new(1),
            snap: Mutex::new(None),
            input: Input::new(),
        })
    }

    /// "second screen", "left monitor", ... -> display id, or `None` when it must be asked.
    pub fn resolve_monitor(&self, phrase: &str) -> Option<u32> {
        display::resolve(&display::monitors(), phrase)
    }

    fn lookup<T: Clone>(
        &self,
        obs: ObservationId,
        pick: impl FnOnce(&Snapshot) -> Option<T>,
    ) -> Result<(T, i32)> {
        let g = self.snap.lock().unwrap();
        let s = g
            .as_ref()
            .filter(|s| s.id == obs)
            .ok_or(Error::StaleObservation)?;
        Ok((pick(s).ok_or(Error::StaleObservation)?, s.pid))
    }

    fn element(&self, obs: ObservationId, id: u32) -> Result<(Element, i32)> {
        self.lookup(obs, |s| s.elements.get(&id).cloned())
            .map_err(|e| match e {
                Error::StaleObservation => {
                    // Distinguish "old observation" from "bad id".
                    let g = self.snap.lock().unwrap();
                    if g.as_ref().is_some_and(|s| s.id == obs) {
                        Error::UnknownTarget(id)
                    } else {
                        e
                    }
                }
                other => other,
            })
    }

    fn ax_ok(&self, el: &Element, action: &str) -> Result<ActResult> {
        el.perform(action)?;
        Ok(ActResult {
            method: Method::Accessibility,
            verified: false,
            note: format!("{action} sent; re-observe to verify"),
        })
    }
}

impl Platform for MacPlatform {
    fn observe(&self, req: ObserveRequest) -> Result<Observation> {
        if !ax::is_trusted() {
            return Err(Error::AccessibilityNotTrusted);
        }
        let pid = req
            .pid
            .or_else(frontmost_pid)
            .ok_or_else(|| Error::Os("no frontmost app".into()))?;
        let app = Element::app(pid);
        let focused_win = app.raw_focused_window_bounds();
        let mut next_id = 1u32;
        let mut elements = vec![];
        let mut budget = req.max_nodes.unwrap_or(400);
        let mut tree = vec![];
        let mut windows = vec![];
        let mut win_map = HashMap::new();
        for w in app.windows() {
            let wid = next_id;
            if let Some(node) = ax::build_tree(&w, &mut next_id, &mut elements, &mut budget, 0) {
                windows.push(WindowInfo {
                    ref_id: wid,
                    pid,
                    app: app_name(pid),
                    title: node.name.clone(),
                    bounds: node.bounds.unwrap_or_default(),
                    focused: focused_win.is_some() && focused_win == node.bounds,
                });
                win_map.insert(wid, w);
                tree.push(node);
            }
        }
        let truncated = budget == 0;
        let id = ObservationId(self.next_obs.fetch_add(1, Ordering::SeqCst));
        let monitors = display::monitors();

        #[cfg(feature = "capture")]
        let screenshot = if req.screenshot {
            if !CGPreflightScreenCaptureAccess() {
                return Err(Error::ScreenRecordingDenied);
            }
            Some(crate::capture::screenshot(
                monitors.iter().find(|m| m.primary).map(|m| m.id),
            )?)
        } else {
            None
        };
        #[cfg(not(feature = "capture"))]
        let screenshot = None;

        *self.snap.lock().unwrap() = Some(Snapshot {
            id,
            pid,
            elements: elements.into_iter().collect(),
            windows: win_map,
        });
        Ok(Observation {
            id,
            monitors,
            windows,
            tree,
            screenshot,
            truncated,
        })
    }

    fn act(&self, obs: ObservationId, action: Action) -> Result<ActResult> {
        if !ax::is_trusted() {
            return Err(Error::AccessibilityNotTrusted);
        }
        match action {
            Action::Invoke { target } | Action::Toggle { target } => {
                let (el, _) = self.element(obs, target)?;
                self.ax_ok(&el, "AXPress")
            }
            Action::ScrollIntoView { target } => {
                let (el, _) = self.element(obs, target)?;
                self.ax_ok(&el, "AXScrollToVisible")
            }
            Action::SetValue { target, text } => {
                let (el, _) = self.element(obs, target)?;
                let secure = el.string("AXRole").as_deref() == Some("AXSecureTextField")
                    || el.string("AXSubrole").as_deref() == Some("AXSecureTextField");
                if secure {
                    return Err(Error::SecureField);
                }
                el.set_string("AXValue", &text)?;
                let verified = el.string("AXValue").as_deref() == Some(text.as_str());
                Ok(ActResult {
                    method: Method::Accessibility,
                    verified,
                    note: "set AXValue".into(),
                })
            }
            Action::FocusWindow { window } => {
                let (w, pid) = self.lookup(obs, |s| s.windows.get(&window).cloned())?;
                w.perform("AXRaise")?;
                let _ = w.set_bool("AXMain", true);
                // Bringing a window to the front is the one thing that changes focus by design.
                let _ = Element::app(pid).set_bool("AXFrontmost", true);
                Ok(ActResult {
                    method: Method::Accessibility,
                    verified: false,
                    note: "raised; focus changed by request".into(),
                })
            }
            Action::MoveWindow { window, bounds } => {
                let (w, _) = self.lookup(obs, |s| s.windows.get(&window).cloned())?;
                w.set_position(bounds.x, bounds.y)?;
                w.set_size(bounds.w, bounds.h)?;
                let verified = w
                    .bounds()
                    .is_some_and(|b| (b.x - bounds.x).abs() < 2.0 && (b.y - bounds.y).abs() < 2.0);
                Ok(ActResult {
                    method: Method::Accessibility,
                    verified,
                    note: "window moved via AXPosition/AXSize".into(),
                })
            }
            Action::Key { chord } => {
                let (_, pid) = self.lookup(obs, |_| Some(()))?;
                self.input.key_chord(&chord, Some(pid))?;
                Ok(ActResult {
                    method: Method::PidEvent,
                    verified: false,
                    note: "posted to app pid; some apps ignore background key events".into(),
                })
            }
            Action::Type { text } => {
                let (_, pid) = self.lookup(obs, |_| Some(()))?;
                self.input.type_text(&text, Some(pid))?;
                Ok(ActResult {
                    method: Method::PidEvent,
                    verified: false,
                    note: "posted to app pid".into(),
                })
            }
            Action::Scroll { dx, dy } => {
                let (_, pid) = self.lookup(obs, |_| Some(()))?;
                self.input.scroll(dx, dy, Some(pid))?;
                Ok(ActResult {
                    method: Method::PidEvent,
                    verified: false,
                    note: "scroll posted to app pid".into(),
                })
            }
            Action::Click { x, y } => {
                self.lookup(obs, |_| Some(()))?;
                self.input.click(x, y)?;
                Ok(ActResult {
                    method: Method::SimulatedInput,
                    verified: false,
                    note: "real cursor used; restored afterwards".into(),
                })
            }
            Action::Drag { from, to } => {
                self.lookup(obs, |_| Some(()))?;
                self.input.drag(from, to)?;
                Ok(ActResult {
                    method: Method::SimulatedInput,
                    verified: false,
                    note: "real cursor used; restored afterwards".into(),
                })
            }
            Action::Wait { ms } => {
                std::thread::sleep(Duration::from_millis(ms.min(30_000)));
                Ok(ActResult {
                    method: Method::None,
                    verified: true,
                    note: String::new(),
                })
            }
        }
    }

    fn release_all(&self) {
        self.input.release();
    }

    fn capabilities(&self) -> Capabilities {
        let trusted = ax::is_trusted();
        let rec = CGPreflightScreenCaptureAccess();
        let mut notes = vec![
            "Secure text fields are never read or written.".to_string(),
            "Sandboxed/Electron apps may expose a thin AX tree; Chromium needs AXEnhancedUserInterface/AXManualAccessibility set.".to_string(),
            format!("idle {:.1}s", input::idle_seconds().min(9999.0)),
        ];
        if !trusted {
            notes.push(
                "Grant Accessibility: System Settings > Privacy & Security > Accessibility".into(),
            );
        }
        if !rec {
            notes.push("Grant Screen Recording for screenshots".into());
        }
        Capabilities {
            accessibility_trusted: trusted,
            screen_recording: rec,
            background_input: true,
            notes,
        }
    }
}
