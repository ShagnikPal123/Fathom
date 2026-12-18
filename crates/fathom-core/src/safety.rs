//! Process-wide safety state shared by every backend: the kill switch, the scope limit and
//! the approval gate. All of it lives here so no caller (CLI, model, a future MCP server)
//! has a way to switch it off: approvals can only come from a registered `Approver`, which
//! the tray app backs with an on-screen prompt.

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

static KILL: AtomicBool = AtomicBool::new(false);

/// Stop everything now: running actions abort, held keys are released, loops end.
pub fn request_kill() {
    KILL.store(true, Ordering::SeqCst);
}
/// Start fresh (called when a new task begins).
pub fn clear_kill() {
    KILL.store(false, Ordering::SeqCst);
}
pub fn is_killed() -> bool {
    KILL.load(Ordering::SeqCst)
}

/// Limit what Fathom may touch to one app and/or one display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    /// Process name (e.g. `notepad.exe`) or a title fragment.
    pub app: Option<String>,
    /// Monitor id or name as shown by `fathom monitors`.
    pub display: Option<String>,
}

static SCOPE: Mutex<Scope> = Mutex::new(Scope {
    app: None,
    display: None,
});

pub fn set_scope(s: Scope) {
    *SCOPE.lock().unwrap() = s;
}
pub fn scope() -> Scope {
    SCOPE.lock().unwrap().clone()
}

/// `Err(reason)` when a window (process, title, monitor) is outside the scope.
pub fn check_scope(process: &str, title: &str, monitor: Option<&str>) -> Result<(), String> {
    let s = scope();
    if let Some(app) = &s.app {
        let a = app.to_lowercase();
        let a = a.trim_end_matches(".exe");
        let p = process.to_lowercase();
        let p = p.trim_end_matches(".exe");
        if p != a && !title.to_lowercase().contains(a) {
            return Err(format!(
                "'{title}' ({process}) is outside the app limit '{app}'"
            ));
        }
    }
    if let Some(d) = &s.display
        && monitor.map(|m| m.eq_ignore_ascii_case(d)) != Some(true)
        && !monitor.is_some_and(|m| m.to_lowercase().contains(&d.to_lowercase()))
    {
        return Err(format!(
            "'{title}' is on {} which is outside the display limit '{d}'",
            monitor.unwrap_or("an unknown display")
        ));
    }
    Ok(())
}

/// Something that can ask the person at the keyboard. Implemented by the tray app only.
pub trait Approver: Send + Sync {
    fn approve(&self, what: &str) -> bool;
}

static APPROVER: OnceLock<Box<dyn Approver>> = OnceLock::new();

pub fn set_approver(a: Box<dyn Approver>) {
    let _ = APPROVER.set(a);
}

pub fn has_approver() -> bool {
    APPROVER.get().is_some()
}

/// `None` when nobody can be asked (plain CLI): the action must be refused.
pub fn ask_approval(what: &str) -> Option<bool> {
    APPROVER.get().map(|a| a.approve(what))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_checks() {
        set_scope(Scope::default());
        assert!(check_scope("a.exe", "A", Some("1")).is_ok());
        set_scope(Scope {
            app: Some("notepad".into()),
            display: None,
        });
        assert!(check_scope("Notepad.exe", "x", None).is_ok());
        assert!(check_scope("calc.exe", "Calculator", None).is_err());
        set_scope(Scope {
            app: None,
            display: Some("2".into()),
        });
        assert!(check_scope("a.exe", "A", Some("2")).is_ok());
        assert!(check_scope("a.exe", "A", Some("1")).is_err());
        set_scope(Scope::default());
    }
}
