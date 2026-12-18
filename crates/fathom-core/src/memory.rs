//! Habit memory: what the user says and which action it turned out to mean.
//!
//! Stored: normalised request phrase -> action with a use count, app launch counts, confirmed
//! app aliases ("music" -> "Crate"), screen nicknames and corrections. A phrase that led to
//! the same action `ACCEPT_AFTER` times becomes a habit and moves to the instant path.
//!
//! Never stored: anything read off the screen (window text, element values), typed or pasted
//! text, and actions aimed at a password field. Only actions that carry no free text are kept.

use crate::{Action, norm};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

pub const ACCEPT_AFTER: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Habit {
    pub action: Action,
    pub count: u32,
    pub accepted: bool,
    pub last_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Correction {
    pub phrase: String,
    pub now: Action,
    pub at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Memory {
    #[serde(default)]
    pub phrases: BTreeMap<String, Habit>,
    #[serde(default)]
    pub apps: BTreeMap<String, u32>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub screens: BTreeMap<String, String>,
    #[serde(default)]
    pub corrections: Vec<Correction>,
}

/// Actions that are safe to remember: they hold no typed text and no element refs.
pub fn storable(a: &Action) -> bool {
    match a {
        Action::LaunchApp { .. }
        | Action::FocusWindow { .. }
        | Action::Key { .. }
        | Action::WindowMove { .. }
        | Action::WindowOp { .. } => true,
        Action::Scroll { target, .. } => target.is_none(),
        _ => false,
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Memory {
    pub fn load(path: &Path) -> Memory {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, json)
    }

    /// Note that `phrase` led to `action` and it worked. Returns true when this call
    /// turned the phrase into an accepted habit.
    pub fn record(&mut self, phrase: &str, action: &Action) -> bool {
        if let Action::LaunchApp { name, .. } = action {
            *self.apps.entry(name.clone()).or_default() += 1;
        }
        let key = norm(phrase);
        if key.is_empty()
            || !storable(action)
            || key.starts_with("type ")
            || key.starts_with("paste ")
        {
            return false;
        }
        let h = self.phrases.entry(key).or_insert_with(|| Habit {
            action: action.clone(),
            count: 0,
            accepted: false,
            last_unix: 0,
        });
        if &h.action != action {
            // Same words, different meaning: start over with the new meaning.
            *h = Habit {
                action: action.clone(),
                count: 0,
                accepted: false,
                last_unix: 0,
            };
        }
        h.count += 1;
        h.last_unix = now();
        let newly = !h.accepted && h.count >= ACCEPT_AFTER;
        if newly {
            h.accepted = true;
        }
        newly
    }

    /// The remembered action for a phrase, once it is an accepted habit.
    pub fn lookup(&self, phrase: &str) -> Option<&Action> {
        self.phrases
            .get(&norm(phrase))
            .filter(|h| h.accepted)
            .map(|h| &h.action)
    }

    /// The user said "no, I meant this": accept it right away.
    pub fn correct(&mut self, phrase: &str, action: &Action) -> bool {
        if !storable(action) {
            return false;
        }
        let key = norm(phrase);
        if key.is_empty() {
            return false;
        }
        self.phrases.insert(
            key.clone(),
            Habit {
                action: action.clone(),
                count: ACCEPT_AFTER,
                accepted: true,
                last_unix: now(),
            },
        );
        self.corrections.push(Correction {
            phrase: key,
            now: action.clone(),
            at_unix: now(),
        });
        true
    }

    pub fn learn_alias(&mut self, phrase: &str, app: &str) {
        let key = crate::clean_query(phrase);
        if !key.is_empty() {
            self.aliases.insert(key, app.to_string());
        }
    }

    /// Forget one phrase (also its alias), or everything when `phrase` is None.
    /// Returns how many records went away.
    pub fn forget(&mut self, phrase: Option<&str>) -> usize {
        match phrase {
            None => {
                let n = self.phrases.len()
                    + self.apps.len()
                    + self.aliases.len()
                    + self.screens.len()
                    + self.corrections.len();
                *self = Memory::default();
                n
            }
            Some(p) => {
                let k = norm(p);
                let c = crate::clean_query(p);
                usize::from(self.phrases.remove(&k).is_some())
                    + usize::from(self.aliases.remove(&c).is_some())
                    + usize::from(self.apps.remove(p).is_some())
                    + usize::from(self.screens.remove(&k).is_some())
            }
        }
    }

    pub fn export(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(n: &str) -> Action {
        Action::LaunchApp {
            name: n.into(),
            wait_ms: None,
        }
    }

    #[test]
    fn habit_after_three() {
        let mut m = Memory::default();
        assert!(!m.record("fire up my tunes", &launch("Crate")));
        assert!(m.lookup("fire up my tunes").is_none());
        m.record("Fire up my tunes", &launch("Crate"));
        assert!(m.record("fire up my tunes!", &launch("Crate")));
        assert_eq!(m.lookup("fire up my tunes"), Some(&launch("Crate")));
        assert_eq!(m.apps["Crate"], 3);
    }

    #[test]
    fn changed_meaning_resets() {
        let mut m = Memory::default();
        for _ in 0..3 {
            m.record("go", &launch("A"));
        }
        m.record("go", &launch("B"));
        assert!(m.lookup("go").is_none());
    }

    #[test]
    fn typed_text_is_never_stored() {
        let mut m = Memory::default();
        let t = Action::Type {
            text: "my secret".into(),
            target: None,
        };
        for _ in 0..5 {
            m.record("type my secret", &t);
        }
        assert!(m.phrases.is_empty());
        assert!(!serde_json::to_string(&m).unwrap().contains("secret"));
        assert!(!m.correct("x", &t));
    }

    #[test]
    fn correct_forget_export() {
        let mut m = Memory::default();
        assert!(m.correct("my editor", &launch("Notepad")));
        assert_eq!(m.lookup("my editor"), Some(&launch("Notepad")));
        m.learn_alias("my music app", "Crate");
        assert_eq!(m.aliases["music"], "Crate");
        assert!(m.export()["phrases"]["my editor"].is_object());
        assert_eq!(m.forget(Some("my editor")), 1);
        assert!(m.lookup("my editor").is_none());
        assert!(m.forget(None) >= 1);
        assert_eq!(m, Memory::default());
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("fathom-mem-{}", std::process::id()));
        let p = dir.join("memory.json");
        let mut m = Memory::default();
        m.correct("x y", &launch("Z"));
        m.save(&p).unwrap();
        assert_eq!(Memory::load(&p), m);
        let _ = std::fs::remove_dir_all(dir);
    }
}
