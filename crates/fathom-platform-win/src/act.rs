//! Acting on the desktop. Method order for every action:
//! UI Automation pattern, then window message, then window management where relevant,
//! then simulated input LAST (and only after the user has been idle).
//!
//! New code. Design ideas from DeskDive (observation-id fence) and opendive (risky labels)
//! are noted in docs/REFERENCES.md.

use crate::{Snapshot, WinPlatform, apps, clipboard, input, launch, monitors, windows, winmgmt};
use fathom_core::{
    ActError, ActOptions, ActResult, Action, Bounds, Direction, Method, MouseButton, Pattern,
    Place, Target, UiNode, WindowInfo, find_by_name, find_ref, fuzzy_score, parse_chord,
    resolve_monitor, risky_label,
};
use std::time::{Duration, Instant};
use uiautomation::{
    UIElement,
    patterns::{
        UIExpandCollapsePattern, UIInvokePattern, UIScrollItemPattern, UIScrollPattern,
        UISelectionItemPattern, UITogglePattern, UIValuePattern,
    },
    types::{ExpandCollapseState, ScrollAmount, ToggleState},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GetForegroundWindow, IsWindow, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
        WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_MOUSEWHEEL, WM_PASTE, WM_SETTEXT,
    },
};

type Act = Result<ActResult, ActError>;

fn res(method: Method, verified: bool, note: impl Into<String>) -> ActResult {
    ActResult {
        method,
        verified,
        note: note.into(),
        millis: 0.0,
    }
}

fn uia_err(verb: &str, e: uiautomation::Error) -> ActError {
    // UIA_E_ELEMENTNOTAVAILABLE: the element went away since the observation.
    if e.code() == 0x8004_0201u32 as i32 {
        ActError::NotFound(format!(
            "{verb}: the element is gone from the screen; observe again"
        ))
    } else {
        ActError::Backend(format!("{verb} failed: {e}"))
    }
}

fn virtual_bounds() -> Result<Bounds, ActError> {
    let mons = monitors::list().map_err(|e| ActError::Backend(e.to_string()))?;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in &mons {
        x0 = x0.min(m.bounds.x);
        y0 = y0.min(m.bounds.y);
        x1 = x1.max(m.bounds.right());
        y1 = y1.max(m.bounds.bottom());
    }
    Ok(Bounds {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

fn center(b: &Bounds) -> Option<(i32, i32)> {
    (b.width > 0 && b.height > 0).then(|| (b.x + (b.width / 2) as i32, b.y + (b.height / 2) as i32))
}

/// A live element together with the node the caller saw.
struct Hit<'a> {
    node: &'a UiNode,
    el: &'a UIElement,
}

impl WinPlatform {
    pub(crate) fn act_inner(&self, obs_id: u64, action: &Action, opts: &ActOptions) -> Act {
        let started = Instant::now();
        // SAFETY: simple foreground query.
        let fg_before = unsafe { GetForegroundWindow() };
        let mut r = match action {
            Action::FocusWindow { title } => self.focus(title),
            Action::LaunchApp { name, wait_ms } => self.launch_app(name, *wait_ms),
            Action::WindowMove {
                title,
                monitor,
                side,
            } => self.window_move(title, monitor, *side),
            Action::WindowOp { title, op } => {
                let w = self.find_window(title)?;
                let ok = winmgmt::window_op(&w, *op);
                Ok(res(
                    Method::WindowMgmt,
                    ok,
                    format!(
                        "{op:?} '{}'{}",
                        w.title,
                        if ok {
                            ""
                        } else if matches!(op, fathom_core::WindowOp::Close) {
                            " (still open: it is probably asking to save; nothing was discarded)"
                        } else {
                            " (not confirmed)"
                        }
                    ),
                ))
            }
            Action::ReleaseAll => {
                let n = input::release_everything();
                Ok(res(
                    Method::SimulatedInput,
                    false,
                    format!("sent {n} key/button release events for modifiers and mouse buttons"),
                ))
            }
            Action::Click {
                target: None,
                x,
                y,
                button,
                count,
            } => match (x, y) {
                (Some(x), Some(y)) => self.sim_click(*x, *y, *button, *count, opts, "point"),
                _ => Err(ActError::Unsupported(
                    "click needs a target or both x and y".into(),
                )),
            },
            Action::Drag {
                from: Place::Point { x: x1, y: y1 },
                to: Place::Point { x: x2, y: y2 },
                button,
            } => self.sim_drag((*x1, *y1), (*x2, *y2), *button, opts),
            Action::Hold { key } => {
                let virt = virtual_bounds()?;
                let (_, note) = input::run(opts, virt, |s| {
                    s.keep_held = true;
                    s.hold(key)
                })?;
                Ok(res(
                    Method::SimulatedInput,
                    false,
                    format!("holding '{key}' until released; {note}"),
                ))
            }
            Action::Release { key } => {
                input::release_named(key)?;
                Ok(res(
                    Method::SimulatedInput,
                    false,
                    format!("released '{key}'"),
                ))
            }
            Action::Key { chord, window } => self.key(chord, window.as_deref(), opts),
            _ => self.element_action(obs_id, action, opts),
        }?;
        // Some apps (Notepad, for one) activate their own window when UI Automation changes
        // their text. Quiet methods must not move the user's focus, so put it back.
        if matches!(r.method, Method::Uia | Method::WindowMsg)
            && !matches!(
                action,
                Action::FocusWindow { .. } | Action::LaunchApp { .. } | Action::WindowMove { .. }
            )
        {
            // SAFETY: handle queries; force_foreground only runs for a live window.
            let moved = unsafe { GetForegroundWindow() != fg_before };
            if moved && !fg_before.is_null() && unsafe { IsWindow(fg_before) } != 0 {
                let ok = winmgmt::force_foreground(fg_before);
                r.note.push_str(if ok {
                    "; the app took focus itself, focus restored"
                } else {
                    "; the app took focus itself and Windows refused to give it back"
                });
            }
        }
        r.millis = started.elapsed().as_secs_f64() * 1000.0;
        Ok(r)
    }

    // ---------- windows ----------

    /// First window whose title is exactly, else contains, `title` (case-insensitive).
    /// Policy checks that run before every action: app/display limit, Fathom's own windows
    /// are off limits, and closing a window with unsaved changes needs the person's yes.
    pub(crate) fn guard(&self, obs_id: u64, action: &Action) -> Result<(), ActError> {
        if matches!(action, Action::ReleaseAll | Action::Release { .. }) {
            return Ok(());
        }
        let scope = fathom_core::scope();
        let limited = scope != fathom_core::Scope::default();
        let by_title = match action {
            Action::FocusWindow { title }
            | Action::WindowMove { title, .. }
            | Action::WindowOp { title, .. } => Some(title.as_str()),
            Action::Key {
                window: Some(w), ..
            } => Some(w.as_str()),
            _ => None,
        };
        if let (Action::LaunchApp { name, .. }, Some(app)) = (action, &scope.app)
            && !name
                .to_lowercase()
                .contains(&app.to_lowercase().replace(".exe", ""))
        {
            return Err(ActError::OutOfScope(format!(
                "launching '{name}' is outside the app limit '{app}'"
            )));
        }
        let win: Option<WindowInfo> = match by_title {
            Some(t) => self.find_window(t).ok(),
            None if matches!(action, Action::LaunchApp { .. }) => None,
            None => {
                let from_snap = self
                    .snap
                    .borrow()
                    .as_ref()
                    .filter(|s| obs_id == 0 || s.id == obs_id)
                    .and_then(|s| s.window.clone());
                from_snap.filter(|_| action.uses_elements()).or_else(|| {
                    let mons = monitors::list().ok()?;
                    windows::list_with(&mons, true)
                        .into_iter()
                        .find(|w| w.focused)
                })
            }
        };
        if let Some(w) = &win {
            if w.pid == std::process::id() {
                return Err(ActError::Blocked(
                    "Fathom's own windows (approval prompt, stop button) are off limits".into(),
                ));
            }
            if limited {
                fathom_core::check_scope(&w.process_name, &w.title, w.monitor_id.as_deref())
                    .map_err(ActError::OutOfScope)?;
            }
            if matches!(
                action,
                Action::WindowOp {
                    op: fathom_core::WindowOp::Close,
                    ..
                }
            ) && w.title.starts_with('*')
            {
                match fathom_core::ask_approval(&format!(
                    "close '{}' (it has unsaved changes)",
                    w.title
                )) {
                    Some(true) => {}
                    Some(false) => {
                        return Err(ActError::Blocked(format!(
                            "you declined closing '{}'",
                            w.title
                        )));
                    }
                    None => {
                        return Err(ActError::ApprovalRequired {
                            label: w.title.clone(),
                            word: "unsaved".into(),
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn find_window(&self, title: &str) -> Result<WindowInfo, ActError> {
        let mons = monitors::list().map_err(|e| ActError::Backend(e.to_string()))?;
        let wins = windows::list_with(&mons, true);
        let q = title.to_lowercase();
        let w = wins
            .iter()
            .find(|w| w.title.to_lowercase() == q)
            .or_else(|| wins.iter().find(|w| windows::matches_query(w, title)))
            .cloned()
            .ok_or_else(|| ActError::NotFound(format!("no window title contains '{title}'")))?;
        if w.elevated {
            return Err(ActError::Elevated(w.title));
        }
        Ok(w)
    }

    fn focus(&self, title: &str) -> Act {
        let w = self.find_window(title)?;
        let ok = winmgmt::force_foreground(winmgmt::hwnd_of(&w));
        Ok(res(
            Method::WindowMgmt,
            ok,
            format!(
                "focus '{}'{}",
                w.title,
                if ok {
                    ""
                } else {
                    " (Windows refused the foreground change)"
                }
            ),
        ))
    }

    fn window_move(&self, title: &str, monitor: &str, side: fathom_core::Side) -> Act {
        let w = self.find_window(title)?;
        let mons = monitors::list().map_err(|e| ActError::Backend(e.to_string()))?;
        let idx = resolve_monitor(monitor, &mons).map_err(ActError::NotFound)?;
        let m = &mons[idx];
        let moved = winmgmt::move_window(&w, m.work, side).map_err(ActError::Backend)?;
        let (t, a) = (moved.target, moved.actual);
        Ok(res(
            Method::WindowMgmt,
            moved.ok,
            format!(
                "'{}' to monitor {} ({}) {side:?}: wanted {}x{} at ({},{}), now {}x{} at ({},{})",
                w.title, m.id, m.name, t.width, t.height, t.x, t.y, a.width, a.height, a.x, a.y
            ),
        ))
    }

    fn launch_app(&self, name: &str, wait_ms: Option<u64>) -> Act {
        let mons = monitors::list().map_err(|e| ActError::Backend(e.to_string()))?;
        let before_wins = windows::list_with(&mons, true);
        let before: Vec<u64> = before_wins.iter().map(|w| w.id).collect();
        // An exact name from the app index (the caller already matched it) starts directly;
        // anything else goes through the older resolver (paths, URLs, PATH, App Paths).
        let indexed = apps::load(false).ok().and_then(|(es, _)| {
            let q = fathom_core::norm(name);
            let pick = |kind: &str| {
                es.iter()
                    .find(|e| e.kind == kind && fathom_core::norm(&e.name) == q)
                    .cloned()
            };
            pick("lnk").or_else(|| pick("uwp")).or_else(|| pick("exe"))
        });
        let (key, via) = if let Some(e) = &indexed {
            apps::start(e).map_err(ActError::Backend)?;
            (e.name.clone(), "app index")
        } else {
            let r = launch::resolve(name).map_err(ActError::NotFound)?;
            launch::start(&r).map_err(ActError::Backend)?;
            (r.display.clone(), r.via)
        };
        let deadline = Instant::now() + Duration::from_millis(wait_ms.unwrap_or(8000));
        let score = |w: &WindowInfo| {
            fuzzy_score(&key, &w.title)
                .max(fuzzy_score(&key, w.process_name.trim_end_matches(".exe")))
        };
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(60));
            let wins = windows::list_with(&mons, false);
            let new: Vec<&WindowInfo> = wins.iter().filter(|w| !before.contains(&w.id)).collect();
            let mut pick = new.iter().max_by_key(|w| score(w)).copied();
            // A document opened as a new tab changes an existing window's title instead.
            if pick.is_none() {
                pick = wins.iter().find(|w| {
                    score(w) >= 600
                        && before_wins
                            .iter()
                            .any(|b| b.id == w.id && b.title != w.title)
                });
            }
            if let Some(w) = pick {
                return Ok(res(
                    Method::WindowMgmt,
                    true,
                    format!(
                        "started '{}' via {}; window 0x{:x} '{}' ({})",
                        key, via, w.id, w.title, w.process_name
                    ),
                ));
            }
        }
        // Single-instance apps reuse their window instead of opening a new one.
        let wins = windows::list_with(&mons, false);
        if let Some(w) = wins
            .iter()
            .filter(|w| score(w) >= 600)
            .max_by_key(|w| score(w))
        {
            return Ok(res(
                Method::WindowMgmt,
                false,
                format!(
                    "started '{}' via {}; no new window, but '{}' (0x{:x}) is already open",
                    key, via, w.title, w.id
                ),
            ));
        }
        Ok(res(
            Method::WindowMgmt,
            false,
            format!(
                "started '{}' via {}; no window appeared within the wait",
                key, via
            ),
        ))
    }

    // ---------- keys, points ----------

    fn key(&self, chord: &str, window: Option<&str>, opts: &ActOptions) -> Act {
        let c = parse_chord(chord).map_err(ActError::Unsupported)?;
        let win: Option<WindowInfo> = match window {
            Some(t) => Some(self.find_window(t)?),
            None => self.snapshot_window(),
        };
        if let Some(w) = &win
            && w.elevated
        {
            return Err(ActError::Elevated(w.title.clone()));
        }
        if !c.has_modifiers()
            && !opts.force_simulated
            && let (Some(w), Some(vk)) = (&win, input::vk_for(&c.key))
        {
            let h = winmgmt::hwnd_of(w);
            let scan = 0u32;
            let down = 1 | (scan << 16);
            let up = down | (1 << 30) | (1 << 31);
            // SAFETY: posting plain key messages to a window handle.
            let ok = unsafe {
                PostMessageW(h, WM_KEYDOWN, vk as usize, down as isize) != 0
                    && PostMessageW(h, WM_KEYUP, vk as usize, up as isize) != 0
            };
            if ok {
                return Ok(res(
                    Method::WindowMsg,
                    false,
                    format!(
                        "posted WM_KEYDOWN/UP '{}' to '{}' (not verifiable; the app may ignore posted keys)",
                        c.key, w.title
                    ),
                ));
            }
        }
        let virt = virtual_bounds()?;
        let target = win.as_ref().map(winmgmt::hwnd_of);
        let (_, note) = input::run(opts, virt, |s| {
            if let Some(h) = target {
                winmgmt::force_foreground(h);
                std::thread::sleep(Duration::from_millis(60));
            }
            s.chord(&c)
        })?;
        Ok(res(
            Method::SimulatedInput,
            false,
            format!("chord '{chord}': {note}"),
        ))
    }

    fn sim_click(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        count: u32,
        opts: &ActOptions,
        what: &str,
    ) -> Act {
        let virt = virtual_bounds()?;
        let (_, note) = input::run(opts, virt, |s| s.click(x, y, button, count))?;
        Ok(res(
            Method::SimulatedInput,
            false,
            format!(
                "{button:?} click x{} on {what} at ({x},{y}); {note}",
                count.max(1)
            ),
        ))
    }

    fn sim_drag(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        button: MouseButton,
        opts: &ActOptions,
    ) -> Act {
        let virt = virtual_bounds()?;
        let (_, note) = input::run(opts, virt, |s| s.drag(from, to, button))?;
        Ok(res(
            Method::SimulatedInput,
            false,
            format!(
                "dragged ({},{}) -> ({},{}) with {button:?}; {note}",
                from.0, from.1, to.0, to.1
            ),
        ))
    }

    /// Put `text` on the clipboard and paste it. The previous clipboard text is restored.
    fn paste(&self, snap: &Snapshot, h: Option<Hit<'_>>, text: &str, opts: &ActOptions) -> Act {
        if let Some(h) = &h
            && h.el.is_password().unwrap_or(false)
        {
            return Err(ActError::Unsupported(
                "refusing to paste into a password field".into(),
            ));
        }
        if let Some(w) = &snap.window
            && w.elevated
        {
            return Err(ActError::Elevated(w.title.clone()));
        }
        let saved = clipboard::save().map_err(ActError::Backend)?;
        clipboard::set_text(text).map_err(ActError::Backend)?;
        let read_back = |h: &Option<Hit<'_>>| -> Option<String> {
            let h = h.as_ref()?;
            h.el.get_pattern::<UIValuePattern>().ok()?.get_value().ok()
        };
        let before = read_back(&h);
        let outcome: Act = (|| {
            if !opts.force_simulated
                && let Some(hw) = h.as_ref().and_then(|h| native_hwnd(h.el))
            {
                let mut out = 0usize;
                // SAFETY: synchronous message to a control window; aborts if it hangs.
                let r = unsafe {
                    SendMessageTimeoutW(hw, WM_PASTE, 0, 0, SMTO_ABORTIFHUNG, 1000, &mut out)
                };
                if r != 0 {
                    return Ok(res(
                        Method::WindowMsg,
                        false,
                        "WM_PASTE to the control".to_string(),
                    ));
                }
            }
            let virt = virtual_bounds()?;
            let win = snap.window.clone();
            let el = h.as_ref().map(|h| h.el);
            let chord = fathom_core::Chord {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
                key: "v".into(),
            };
            let (_, note) = input::run(opts, virt, |s| {
                if let Some(w) = &win {
                    winmgmt::force_foreground(winmgmt::hwnd_of(w));
                    std::thread::sleep(Duration::from_millis(80));
                }
                if let Some(e) = el {
                    let _ = e.set_focus();
                    std::thread::sleep(Duration::from_millis(40));
                }
                s.chord(&chord)?;
                // Let the app read the clipboard before it is put back.
                std::thread::sleep(Duration::from_millis(250));
                Ok(())
            })?;
            Ok(res(
                Method::SimulatedInput,
                false,
                format!("Ctrl+V; {note}"),
            ))
        })();
        let restored = match &saved.text {
            Some(t) => clipboard::set_text(t).is_ok(),
            None => false,
        };
        let mut r = outcome?;
        let after = read_back(&h);
        r.verified = matches!((&before, &after), (Some(b), Some(a)) if a != b && a.contains(text));
        r.note = format!("pasted {} chars via {}", text.chars().count(), r.note);
        r.note.push_str(&if restored {
            "; clipboard text restored".to_string()
        } else if saved.had_other {
            "; previous non-text clipboard content could not be restored".to_string()
        } else {
            "; clipboard was empty before".to_string()
        });
        Ok(r)
    }

    // ---------- elements ----------

    fn snapshot_window(&self) -> Option<WindowInfo> {
        self.snap.borrow().as_ref().and_then(|s| s.window.clone())
    }

    fn element_action(&self, obs_id: u64, action: &Action, opts: &ActOptions) -> Act {
        let guard = self.snap.borrow();
        let snap = guard
            .as_ref()
            .ok_or_else(|| ActError::NotFound("nothing observed yet: observe first".into()))?;
        let explicit_ref = match action {
            Action::Invoke { target }
            | Action::SetValue { target, .. }
            | Action::Toggle { target }
            | Action::Select { target }
            | Action::Expand { target }
            | Action::Collapse { target }
            | Action::ScrollIntoView { target } => Some(target),
            Action::Scroll { target, .. }
            | Action::Type { target, .. }
            | Action::Click { target, .. }
            | Action::Paste { target, .. } => target.as_ref(),
            _ => None,
        };
        let drag_ref = |p: &Place| matches!(p, Place::Element(Target::Ref(_)));
        // Refs are only meaningful for the observation that produced them. Names and
        // implicit targets may use id 0 for "the latest".
        let strict = matches!(explicit_ref, Some(Target::Ref(_)))
            || matches!(action, Action::Drag { from, to, .. } if drag_ref(from) || drag_ref(to))
            || matches!(action, Action::Annotate { at, to, .. }
                if drag_ref(at) || to.as_ref().is_some_and(drag_ref));
        if obs_id != snap.id && (strict || obs_id != 0) {
            return Err(ActError::Stale {
                given: obs_id,
                current: snap.id,
            });
        }
        if snap.elevated {
            return Err(ActError::Elevated(
                snap.window
                    .as_ref()
                    .map(|w| w.title.clone())
                    .unwrap_or_default(),
            ));
        }
        let tree = snap
            .tree
            .as_ref()
            .ok_or_else(|| ActError::NotFound("the observation has no UI tree".into()))?;
        let lookup = |t: &Target| -> Result<Hit<'_>, ActError> {
            let node = match t {
                Target::Ref(n) => find_ref(&tree.root, *n)
                    .ok_or_else(|| ActError::NotFound(format!("no element with ref {n}")))?,
                Target::Name(q) => *find_by_name(&tree.root, q)
                    .first()
                    .ok_or_else(|| ActError::NotFound(format!("no enabled element named '{q}'")))?,
            };
            let el = snap
                .elements
                .get(node.ref_id as usize - 1)
                .ok_or_else(|| ActError::NotFound("element is not live".into()))?;
            // The drawn agent cursor glides to whatever Fathom is about to work on.
            if let Some((x, y)) = center(&node.bounds) {
                fathom_core::cursor_to(x, y);
            }
            Ok(Hit { node, el })
        };

        // Teach-me mode: point at what to do instead of doing it.
        if fathom_core::is_teach() {
            let hint = match action {
                Action::Invoke { target }
                | Action::Toggle { target }
                | Action::Select { target }
                | Action::Expand { target }
                | Action::Collapse { target }
                | Action::ScrollIntoView { target } => Some((lookup(target)?, None)),
                Action::Click {
                    target: Some(target),
                    ..
                } => Some((lookup(target)?, None)),
                Action::SetValue { target, value } => Some((lookup(target)?, Some(value.as_str()))),
                Action::Type {
                    target: Some(target),
                    text,
                } => Some((lookup(target)?, Some(text.as_str()))),
                Action::Paste {
                    target: Some(target),
                    text,
                } => Some((lookup(target)?, Some(text.as_str()))),
                _ => None,
            };
            if let Some((h, text)) = hint {
                let (x, y) = center(&h.node.bounds).unwrap_or((0, 0));
                let r = (h.node.bounds.width.max(h.node.bounds.height) / 2 + 10) as i32;
                let label = fathom_core::teach_text(action.verb(), &h.node.name, text);
                fathom_core::annotate(fathom_core::Annotation {
                    shape: fathom_core::Shape::Circle,
                    x,
                    y,
                    x2: 0,
                    y2: 0,
                    radius: r.clamp(18, 160),
                    label: label.clone(),
                    ms: 6000,
                });
                return Ok(res(
                    Method::WindowMgmt,
                    false,
                    format!(
                        "teach mode: pointed at '{}' ({label}); nothing was clicked",
                        h.node.name
                    ),
                ));
            }
        }

        match action {
            Action::Invoke { target } => {
                let h = lookup(target)?;
                self.risk_check(h.node, opts)?;
                self.activate(snap, &h, opts)
            }
            Action::Click {
                target: Some(target),
                button,
                count,
                ..
            } => {
                let h = lookup(target)?;
                self.risk_check(h.node, opts)?;
                if *button == MouseButton::Left && *count <= 1 {
                    self.activate(snap, &h, opts)
                } else {
                    // Right/middle/double clicks have no UIA pattern: real cursor.
                    let (x, y) = center(&h.node.bounds).ok_or_else(|| {
                        ActError::Unsupported(format!("'{}' has no on-screen bounds", h.node.name))
                    })?;
                    self.sim_click(x, y, *button, *count, opts, &format!("'{}'", h.node.name))
                }
            }
            Action::Drag { from, to, button } => {
                let xy = |p: &Place| -> Result<(i32, i32), ActError> {
                    match p {
                        Place::Point { x, y } => Ok((*x, *y)),
                        Place::Element(t) => {
                            let h = lookup(t)?;
                            center(&h.node.bounds).ok_or_else(|| {
                                ActError::Unsupported(format!(
                                    "'{}' has no on-screen bounds",
                                    h.node.name
                                ))
                            })
                        }
                    }
                };
                let (a, b) = (xy(from)?, xy(to)?);
                self.sim_drag(a, b, *button, opts)
            }
            Action::Annotate {
                shape,
                at,
                to,
                label,
                ms,
            } => {
                let pt = |p: &Place| -> Result<((i32, i32), i32), ActError> {
                    match p {
                        Place::Point { x, y } => Ok(((*x, *y), 0)),
                        Place::Element(t) => {
                            let h = lookup(t)?;
                            let c = center(&h.node.bounds).ok_or_else(|| {
                                ActError::Unsupported(format!(
                                    "'{}' has no on-screen bounds",
                                    h.node.name
                                ))
                            })?;
                            let r = (h.node.bounds.width.max(h.node.bounds.height) / 2 + 10) as i32;
                            Ok((c, r.clamp(18, 160)))
                        }
                    }
                };
                let ((x, y), radius) = pt(at)?;
                let (x2, y2) = match to {
                    Some(p) => pt(p)?.0,
                    None => (x, y),
                };
                let drawn = fathom_core::annotate(fathom_core::Annotation {
                    shape: *shape,
                    x,
                    y,
                    x2,
                    y2,
                    radius,
                    label: label.clone().unwrap_or_default(),
                    ms: ms.unwrap_or(fathom_core::DEFAULT_MS),
                });
                Ok(res(
                    Method::WindowMgmt,
                    drawn,
                    if drawn {
                        format!("drew {shape:?} at ({x},{y})")
                    } else {
                        "no overlay is running (start `fathom tray`); nothing was drawn".into()
                    },
                ))
            }
            Action::Paste { text, target } => {
                // A model may name the window or a pane instead of the text box: when the
                // named element cannot take text, use the window's text box.
                let h = match target {
                    Some(t) => {
                        let hit = lookup(t)?;
                        if hit.node.patterns.contains(&Pattern::Value)
                            || matches!(hit.node.role.as_str(), "Edit" | "Document" | "ComboBox")
                        {
                            Some(hit)
                        } else {
                            largest_editable(&tree.root)
                                .and_then(|n| {
                                    snap.elements
                                        .get(n.ref_id as usize - 1)
                                        .map(|el| Hit { node: n, el })
                                })
                                .or(Some(hit))
                        }
                    }
                    None => largest_editable(&tree.root).and_then(|n| {
                        snap.elements
                            .get(n.ref_id as usize - 1)
                            .map(|el| Hit { node: n, el })
                    }),
                };
                self.paste(snap, h, text, opts)
            }
            Action::Toggle { target } => {
                let h = lookup(target)?;
                self.risk_check(h.node, opts)?;
                if opts.force_simulated || !h.node.patterns.contains(&Pattern::Toggle) {
                    return self.activate(snap, &h, opts);
                }
                let p =
                    h.el.get_pattern::<UITogglePattern>()
                        .map_err(|e| uia_err("toggle", e))?;
                let before = p.get_toggle_state().ok();
                p.toggle().map_err(|e| uia_err("toggle", e))?;
                let after = p.get_toggle_state().ok();
                let changed = before.is_some() && after.is_some() && before != after;
                Ok(res(
                    Method::Uia,
                    changed,
                    format!(
                        "toggle '{}': {} -> {}",
                        h.node.name,
                        tstate(before),
                        tstate(after)
                    ),
                ))
            }
            Action::Select { target } => {
                let h = lookup(target)?;
                self.risk_check(h.node, opts)?;
                if opts.force_simulated || !h.node.patterns.contains(&Pattern::SelectionItem) {
                    return self.activate(snap, &h, opts);
                }
                let p =
                    h.el.get_pattern::<UISelectionItemPattern>()
                        .map_err(|e| uia_err("select", e))?;
                p.select().map_err(|e| uia_err("select", e))?;
                let sel = p.is_selected().unwrap_or(false);
                Ok(res(
                    Method::Uia,
                    sel,
                    format!("select '{}': selected={sel}", h.node.name),
                ))
            }
            Action::Expand { target } | Action::Collapse { target } => {
                let expand = matches!(action, Action::Expand { .. });
                let h = lookup(target)?;
                let p = h.el.get_pattern::<UIExpandCollapsePattern>().map_err(|_| {
                    ActError::Unsupported(format!(
                        "'{}' has no ExpandCollapse pattern",
                        h.node.name
                    ))
                })?;
                if expand {
                    p.expand().map_err(|e| uia_err("expand", e))?;
                } else {
                    p.collapse().map_err(|e| uia_err("collapse", e))?;
                }
                let want = if expand {
                    ExpandCollapseState::Expanded
                } else {
                    ExpandCollapseState::Collapsed
                };
                let ok = p.get_state().map(|s| s == want).unwrap_or(false);
                Ok(res(
                    Method::Uia,
                    ok,
                    format!(
                        "{} '{}'",
                        if expand { "expand" } else { "collapse" },
                        h.node.name
                    ),
                ))
            }
            Action::ScrollIntoView { target } => {
                let h = lookup(target)?;
                let p = h.el.get_pattern::<UIScrollItemPattern>().map_err(|_| {
                    ActError::Unsupported(format!(
                        "'{}' has no ScrollItem pattern (not a virtualized list item)",
                        h.node.name
                    ))
                })?;
                p.scroll_into_view()
                    .map_err(|e| uia_err("scroll_into_view", e))?;
                Ok(res(
                    Method::Uia,
                    false,
                    format!("scrolled '{}' into view", h.node.name),
                ))
            }
            Action::SetValue { target, value } => {
                let h = lookup(target)?;
                self.set_value(&h, value, opts)
            }
            Action::Scroll {
                target,
                direction,
                pages,
            } => {
                let scroller = match target {
                    Some(t) => Some(lookup(t)?),
                    None => largest_with(&tree.root, Pattern::Scroll).and_then(|n| {
                        snap.elements
                            .get(n.ref_id as usize - 1)
                            .map(|el| Hit { node: n, el })
                    }),
                };
                self.scroll(snap, scroller, *direction, *pages, opts)
            }
            Action::Type { text, target } => {
                // A model may name the window or a pane instead of the text box: when the
                // named element cannot take text, use the window's text box.
                let h = match target {
                    Some(t) => {
                        let hit = lookup(t)?;
                        if hit.node.patterns.contains(&Pattern::Value)
                            || matches!(hit.node.role.as_str(), "Edit" | "Document" | "ComboBox")
                        {
                            Some(hit)
                        } else {
                            largest_editable(&tree.root)
                                .and_then(|n| {
                                    snap.elements
                                        .get(n.ref_id as usize - 1)
                                        .map(|el| Hit { node: n, el })
                                })
                                .or(Some(hit))
                        }
                    }
                    None => largest_editable(&tree.root).and_then(|n| {
                        snap.elements
                            .get(n.ref_id as usize - 1)
                            .map(|el| Hit { node: n, el })
                    }),
                };
                self.type_text(snap, h, text, opts)
            }
            _ => Err(ActError::Unsupported("not an element action".into())),
        }
    }

    fn risk_check(&self, node: &UiNode, opts: &ActOptions) -> Result<(), ActError> {
        if opts.approved {
            return Ok(());
        }
        let Some(word) = risky_label(&node.name) else {
            return Ok(());
        };
        // Only the person at the keyboard can approve, through the tray app's prompt.
        match fathom_core::ask_approval(&format!("click '{}' (looks risky: '{word}')", node.name)) {
            Some(true) => Ok(()),
            Some(false) => Err(ActError::Blocked(format!("you declined '{}'", node.name))),
            None => Err(ActError::ApprovalRequired {
                label: node.name.clone(),
                word: word.to_string(),
            }),
        }
    }

    /// Click / invoke: Invoke pattern, then Toggle, then SelectionItem, then a simulated click.
    fn activate(&self, snap: &Snapshot, h: &Hit<'_>, opts: &ActOptions) -> Act {
        let n = h.node;
        if !opts.force_simulated {
            if n.patterns.contains(&Pattern::Invoke) {
                let p =
                    h.el.get_pattern::<UIInvokePattern>()
                        .map_err(|e| uia_err("invoke", e))?;
                p.invoke().map_err(|e| uia_err("invoke", e))?;
                return Ok(res(
                    Method::Uia,
                    false,
                    format!(
                        "invoked '{}' ({}); no observable post-condition",
                        n.name, n.role
                    ),
                ));
            }
            if n.patterns.contains(&Pattern::Toggle) {
                let p =
                    h.el.get_pattern::<UITogglePattern>()
                        .map_err(|e| uia_err("toggle", e))?;
                let before = p.get_toggle_state().ok();
                p.toggle().map_err(|e| uia_err("toggle", e))?;
                let after = p.get_toggle_state().ok();
                return Ok(res(
                    Method::Uia,
                    before != after,
                    format!(
                        "toggled '{}': {} -> {}",
                        n.name,
                        tstate(before),
                        tstate(after)
                    ),
                ));
            }
            if n.patterns.contains(&Pattern::SelectionItem) {
                let p =
                    h.el.get_pattern::<UISelectionItemPattern>()
                        .map_err(|e| uia_err("select", e))?;
                p.select().map_err(|e| uia_err("select", e))?;
                let sel = p.is_selected().unwrap_or(false);
                return Ok(res(Method::Uia, sel, format!("selected '{}'", n.name)));
            }
        }
        let (x, y) = center(&n.bounds).ok_or_else(|| {
            ActError::Unsupported(format!(
                "'{}' has no clickable pattern and no on-screen bounds",
                n.name
            ))
        })?;
        if let Some(w) = &snap.window
            && w.elevated
        {
            return Err(ActError::Elevated(w.title.clone()));
        }
        self.sim_click(x, y, MouseButton::Left, 1, opts, &format!("'{}'", n.name))
    }

    fn set_value(&self, h: &Hit<'_>, value: &str, opts: &ActOptions) -> Act {
        if h.el.is_password().unwrap_or(false) {
            return Err(ActError::Unsupported(
                "refusing to enter text into a password field".into(),
            ));
        }
        if !opts.force_simulated && h.node.patterns.contains(&Pattern::Value) {
            let p =
                h.el.get_pattern::<UIValuePattern>()
                    .map_err(|e| uia_err("set_value", e))?;
            if p.is_readonly().unwrap_or(false) {
                return Err(ActError::Unsupported(format!(
                    "'{}' is read-only",
                    h.node.name
                )));
            }
            p.set_value(value).map_err(|e| uia_err("set_value", e))?;
            let ok = p.get_value().map(|v| v == value).unwrap_or(false);
            return Ok(res(
                Method::Uia,
                ok,
                format!("set '{}' via ValuePattern", h.node.name),
            ));
        }
        if let Some(hw) = native_hwnd(h.el) {
            let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
            let mut out = 0usize;
            // SAFETY: `wide` is NUL-terminated and outlives the synchronous call.
            let r = unsafe {
                SendMessageTimeoutW(
                    hw,
                    WM_SETTEXT,
                    0,
                    wide.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    1000,
                    &mut out,
                )
            };
            if r != 0 {
                return Ok(res(
                    Method::WindowMsg,
                    false,
                    format!("WM_SETTEXT on '{}'", h.node.name),
                ));
            }
        }
        Err(ActError::Unsupported(format!(
            "'{}' has no ValuePattern and no window handle to set text on",
            h.node.name
        )))
    }

    fn type_text(&self, snap: &Snapshot, h: Option<Hit<'_>>, text: &str, opts: &ActOptions) -> Act {
        if let Some(h) = &h {
            if h.el.is_password().unwrap_or(false) {
                return Err(ActError::Unsupported(
                    "refusing to type into a password field".into(),
                ));
            }
            if !opts.force_simulated {
                // 1. ValuePattern: no focus, no cursor. Appends to the current value.
                if !opts.skip_uia && h.node.patterns.contains(&Pattern::Value) {
                    let p =
                        h.el.get_pattern::<UIValuePattern>()
                            .map_err(|e| uia_err("type", e))?;
                    if !p.is_readonly().unwrap_or(true) {
                        let cur = p.get_value().unwrap_or_default();
                        let new = format!("{cur}{text}");
                        p.set_value(&new).map_err(|e| uia_err("type", e))?;
                        let back = p.get_value().unwrap_or_default();
                        let norm = |s: &str| s.replace("\r\n", "\n");
                        return Ok(res(
                            Method::Uia,
                            norm(&back) == norm(&new),
                            format!(
                                "typed {} chars into '{}' via ValuePattern (appended at end)",
                                text.chars().count(),
                                h.node.name
                            ),
                        ));
                    }
                }
                // 2. WM_CHAR to a real child window handle (classic Win32 / RichEdit controls).
                if let Some(hw) = native_hwnd(h.el) {
                    let mut ok = true;
                    for u in text
                        .replace("\r\n", "\n")
                        .replace('\n', "\r")
                        .encode_utf16()
                    {
                        // SAFETY: posting a character message to a window handle.
                        ok &= unsafe { PostMessageW(hw, WM_CHAR, u as usize, 1) } != 0;
                    }
                    if ok {
                        return Ok(res(
                            Method::WindowMsg,
                            false,
                            format!(
                                "posted {} WM_CHAR messages to the window behind '{}' (not verifiable)",
                                text.encode_utf16().count(),
                                h.node.name
                            ),
                        ));
                    }
                }
            }
        }
        // 3. Simulated keyboard: focus the window (and element), type, restore.
        let win = snap.window.clone();
        if let Some(w) = &win
            && w.elevated
        {
            return Err(ActError::Elevated(w.title.clone()));
        }
        let virt = virtual_bounds()?;
        let el = h.as_ref().map(|h| h.el);
        let (_, note) = input::run(opts, virt, |s| {
            if let Some(w) = &win {
                winmgmt::force_foreground(winmgmt::hwnd_of(w));
                std::thread::sleep(Duration::from_millis(80));
            }
            if let Some(e) = el {
                let _ = e.set_focus();
                std::thread::sleep(Duration::from_millis(40));
            }
            s.type_text(text)
        })?;
        Ok(res(
            Method::SimulatedInput,
            false,
            format!("typed {} chars as keystrokes; {note}", text.chars().count()),
        ))
    }

    fn scroll(
        &self,
        snap: &Snapshot,
        h: Option<Hit<'_>>,
        dir: Direction,
        pages: f64,
        opts: &ActOptions,
    ) -> Act {
        let rounds = pages.abs().round().max(1.0) as u32;
        if let Some(h) = &h
            && !opts.force_simulated
            && !opts.skip_uia
            && h.node.patterns.contains(&Pattern::Scroll)
        {
            let p =
                h.el.get_pattern::<UIScrollPattern>()
                    .map_err(|e| uia_err("scroll", e))?;
            let before = (
                p.get_horizontal_scroll_percent().unwrap_or(-1.0),
                p.get_vertical_scroll_percent().unwrap_or(-1.0),
            );
            let (hz, vt) = match dir {
                Direction::Down => (ScrollAmount::NoAmount, ScrollAmount::LargeIncrement),
                Direction::Up => (ScrollAmount::NoAmount, ScrollAmount::LargeDecrement),
                Direction::Right => (ScrollAmount::LargeIncrement, ScrollAmount::NoAmount),
                Direction::Left => (ScrollAmount::LargeDecrement, ScrollAmount::NoAmount),
            };
            for _ in 0..rounds {
                // An error here usually means nothing to scroll in that direction; the before/after check below reports it.
                let _ = p.scroll(hz, vt);
            }
            let after = (
                p.get_horizontal_scroll_percent().unwrap_or(-1.0),
                p.get_vertical_scroll_percent().unwrap_or(-1.0),
            );
            let moved = before != after;
            return Ok(res(
                Method::Uia,
                moved,
                format!(
                    "scrolled '{}' {dir:?} x{rounds}: scroll% h {:.1}->{:.1}, v {:.1}->{:.1}{}",
                    h.node.name,
                    before.0,
                    after.0,
                    before.1,
                    after.1,
                    if moved {
                        ""
                    } else {
                        " (no movement: already at the end?)"
                    }
                ),
            ));
        }
        // No Scroll pattern: wheel at the centre of the element or window.
        let area = h
            .as_ref()
            .map(|h| h.node.bounds)
            .or_else(|| snap.window.as_ref().map(|w| w.bounds))
            .ok_or_else(|| ActError::NotFound("nothing to scroll".into()))?;
        let (x, y) =
            center(&area).ok_or_else(|| ActError::NotFound("scroll area has no size".into()))?;
        let steps = match dir {
            Direction::Up => rounds as i32 * 3,
            Direction::Down => -(rounds as i32) * 3,
            _ => {
                return Err(ActError::Unsupported(
                    "horizontal scrolling needs a ScrollPattern".into(),
                ));
            }
        };
        if !opts.force_simulated
            && let Some(w) = &snap.window
        {
            // Prefer the element's own window handle: top-level windows of classic
            // controls ignore a wheel message aimed at the frame.
            let hw = h
                .as_ref()
                .and_then(|h| native_hwnd(h.el))
                .unwrap_or_else(|| winmgmt::hwnd_of(w));
            let wparam = ((steps * 120) as i16 as u16 as usize) << 16;
            let lparam = ((y as i16 as u16 as isize) << 16) | (x as i16 as u16 as isize);
            // SAFETY: posting a wheel message to a window handle.
            if unsafe { PostMessageW(hw, WM_MOUSEWHEEL, wparam, lparam) } != 0 {
                return Ok(res(
                    Method::WindowMsg,
                    false,
                    format!(
                        "posted WM_MOUSEWHEEL to '{}' (not verifiable; apps that ignore it need simulated input)",
                        w.title
                    ),
                ));
            }
        }
        let virt = virtual_bounds()?;
        let (_, note) = input::run(opts, virt, |s| {
            for _ in 0..rounds.min(50) {
                s.wheel(x, y, steps.signum() * 3)?;
            }
            Ok(())
        })?;
        Ok(res(
            Method::SimulatedInput,
            false,
            format!("mouse wheel {dir:?} x{rounds} at ({x},{y}); {note}"),
        ))
    }
}

fn tstate(s: Option<ToggleState>) -> &'static str {
    match s {
        Some(ToggleState::On) => "on",
        Some(ToggleState::Off) => "off",
        Some(_) => "indeterminate",
        None => "?",
    }
}

fn native_hwnd(el: &UIElement) -> Option<HWND> {
    let h: isize = el.get_native_window_handle().ok()?.into();
    (h != 0).then_some(h as usize as HWND)
}

fn area(n: &UiNode) -> u64 {
    u64::from(n.bounds.width) * u64::from(n.bounds.height)
}

fn largest_with(root: &UiNode, p: Pattern) -> Option<&UiNode> {
    fn walk<'a>(n: &'a UiNode, p: Pattern, best: &mut Option<&'a UiNode>) {
        if n.patterns.contains(&p) && n.enabled && best.is_none_or(|b| area(n) > area(b)) {
            *best = Some(n);
        }
        for c in &n.children {
            walk(c, p, best);
        }
    }
    let mut best = None;
    walk(root, p, &mut best);
    best
}

/// The biggest enabled Edit/Document that takes text.
fn largest_editable(root: &UiNode) -> Option<&UiNode> {
    fn walk<'a>(n: &'a UiNode, best: &mut Option<&'a UiNode>) {
        let texty = matches!(n.role.as_str(), "Edit" | "Document")
            && n.enabled
            && (n.patterns.contains(&Pattern::Value) || n.patterns.contains(&Pattern::Text));
        if texty && best.is_none_or(|b| area(n) > area(b)) {
            *best = Some(n);
        }
        for c in &n.children {
            walk(c, best);
        }
    }
    let mut best = None;
    walk(root, &mut best);
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        ref_id: u32,
        role: &str,
        w: u32,
        h: u32,
        pats: Vec<Pattern>,
        kids: Vec<UiNode>,
    ) -> UiNode {
        UiNode {
            ref_id,
            role: role.into(),
            name: String::new(),
            value: None,
            bounds: Bounds {
                x: 0,
                y: 0,
                width: w,
                height: h,
            },
            enabled: true,
            patterns: pats,
            children: kids,
        }
    }

    #[test]
    fn picks_largest_editable_and_scroller() {
        let tree = node(
            1,
            "Window",
            100,
            100,
            vec![],
            vec![
                node(2, "Edit", 10, 10, vec![Pattern::Value], vec![]),
                node(3, "Document", 90, 80, vec![Pattern::Text], vec![]),
                node(4, "List", 50, 50, vec![Pattern::Scroll], vec![]),
                node(5, "Pane", 99, 99, vec![Pattern::Scroll], vec![]),
            ],
        );
        assert_eq!(largest_editable(&tree).unwrap().ref_id, 3);
        assert_eq!(largest_with(&tree, Pattern::Scroll).unwrap().ref_id, 5);
        assert!(largest_with(&tree, Pattern::Toggle).is_none());
    }

    #[test]
    fn center_needs_size() {
        assert_eq!(
            center(&Bounds {
                x: 10,
                y: 20,
                width: 100,
                height: 40
            }),
            Some((60, 40))
        );
        assert_eq!(center(&Bounds::default()), None);
    }
}
