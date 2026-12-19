//! Best-effort undo for actions that can be reversed safely. Used when a stronger model
//! disagrees with the action the fast model just took. Anything not listed here is treated
//! as irreversible, so nothing is "undone" by guessing (closing a window, pressing keys
//! and launching apps have no safe inverse).

use crate::{Action, WindowOp};

/// The action that reverses `a`, or `None` if it cannot be reversed safely.
pub fn undo_for(a: &Action) -> Option<Action> {
    match a {
        // One Ctrl+Z undoes a typed block in most editors; the caller re-reads the screen
        // after it, so a partial undo shows up as "screen did not change as expected".
        Action::Type { .. } | Action::SetValue { .. } | Action::Paste { .. } => Some(Action::Key {
            chord: "ctrl+z".into(),
            window: None,
        }),
        Action::Toggle { target } => Some(Action::Toggle {
            target: target.clone(),
        }),
        Action::Expand { target } => Some(Action::Collapse {
            target: target.clone(),
        }),
        Action::Collapse { target } => Some(Action::Expand {
            target: target.clone(),
        }),
        Action::WindowOp {
            title,
            op: WindowOp::Minimize | WindowOp::Maximize,
        } => Some(Action::WindowOp {
            title: title.clone(),
            op: WindowOp::Restore,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;

    #[test]
    fn typing_is_undone_with_ctrl_z() {
        let a = Action::Type {
            text: "x".into(),
            target: None,
        };
        assert!(matches!(undo_for(&a), Some(Action::Key { chord, .. }) if chord == "ctrl+z"));
    }

    #[test]
    fn toggle_flips_back_and_expand_collapses() {
        let t = Target::Ref(3);
        assert_eq!(
            undo_for(&Action::Toggle { target: t.clone() }),
            Some(Action::Toggle { target: t.clone() })
        );
        assert_eq!(
            undo_for(&Action::Expand { target: t.clone() }),
            Some(Action::Collapse { target: t })
        );
    }

    #[test]
    fn irreversible_things_have_no_undo() {
        assert!(
            undo_for(&Action::WindowOp {
                title: "x".into(),
                op: WindowOp::Close
            })
            .is_none()
        );
        assert!(
            undo_for(&Action::LaunchApp {
                name: "notepad".into(),
                wait_ms: None
            })
            .is_none()
        );
        assert!(
            undo_for(&Action::Key {
                chord: "enter".into(),
                window: None
            })
            .is_none()
        );
    }
}
