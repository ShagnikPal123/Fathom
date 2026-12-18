//! Matching a spoken or typed app name against the installed-app index. No OS code.
//!
//! Order of evidence: a learned alias, exact name, prefix, word, substring, then typos
//! (edit distance) and keywords (executable name, description). When two different apps
//! score close together the caller is told to ask instead of guessing.

use crate::fuzzy_score;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppEntry {
    /// What the user calls it ("Crate", "Snipping Tool").
    pub name: String,
    /// "lnk" | "exe" | "uwp": how the platform starts it.
    pub kind: String,
    /// Shortcut path, executable path or Store app id.
    pub target: String,
    /// Where the index found it ("start menu", "uninstall", "app paths", ...).
    pub source: String,
    /// Extra words that also identify it: executable name, description, publisher.
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub index: usize,
    pub score: u32,
    /// Why it matched, for messages ("typo", "keyword", "alias", "name").
    pub why: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppMatch {
    Clear(Scored),
    /// Two or more different apps are close: ask the user.
    Ambiguous(Vec<Scored>),
    NoMatch,
}

const FILLER: &[&str] = &[
    "my",
    "the",
    "a",
    "an",
    "app",
    "application",
    "program",
    "software",
    "please",
    "for",
    "me",
    "up",
    "that",
    "this",
    "one",
    "called",
    "named",
    "it",
];

pub fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// "my music app" -> "music". Keeps the original when everything is filler.
pub fn clean_query(q: &str) -> String {
    let n = norm(q);
    let kept: Vec<&str> = n.split(' ').filter(|w| !FILLER.contains(w)).collect();
    if kept.is_empty() { n } else { kept.join(" ") }
}

/// Optimal string alignment distance (insert, delete, substitute, swap neighbours).
#[allow(clippy::needless_range_loop)] // classic DP table: indices are the clearest form
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[a.len()][b.len()]
}

/// Typo-tolerant score, 0 when too far apart. Always below a clean substring match.
fn typo_score(q: &str, cand: &str) -> u32 {
    let q = q.replace(' ', "");
    if q.chars().count() < 4 {
        return 0;
    }
    let allowed = if q.chars().count() >= 8 { 2 } else { 1 };
    let c = norm(cand);
    let whole = c.replace(' ', "");
    let best = std::iter::once(whole.as_str())
        .chain(c.split(' '))
        .map(|w| edit_distance(&q, w))
        .min()
        .unwrap_or(99);
    if best >= 1 && best <= allowed {
        (560 - 30 * best as i32) as u32
    } else {
        0
    }
}

fn score_one(q: &str, e: &AppEntry) -> (u32, &'static str) {
    let mut best = (fuzzy_score(q, &e.name), "name");
    if best.0 == 0 {
        let t = typo_score(q, &e.name);
        if t > 0 {
            best = (t, "typo");
        }
    }
    for k in &e.keywords {
        let s = fuzzy_score(q, k) * 85 / 100;
        if s > best.0 {
            best = (s, "keyword");
        }
    }
    best
}

/// All plausible apps, best first, one per distinct name. `aliases` maps a normalised
/// phrase to an app name the user confirmed before.
pub fn rank(query: &str, entries: &[AppEntry], aliases: &BTreeMap<String, String>) -> Vec<Scored> {
    let q = clean_query(query);
    if q.is_empty() {
        return vec![];
    }
    let mut by_name: HashMap<String, Scored> = HashMap::new();
    let alias = aliases.get(&q).map(|a| norm(a));
    for (i, e) in entries.iter().enumerate() {
        let key = norm(&e.name);
        let (mut score, mut why) = score_one(&q, e);
        if alias.as_deref() == Some(key.as_str()) {
            score = 1100;
            why = "alias";
        }
        if score == 0 {
            continue;
        }
        let cand = Scored {
            index: i,
            score,
            why,
        };
        match by_name.get(&key) {
            Some(old) if old.score >= score => {}
            _ => {
                by_name.insert(key, cand);
            }
        }
    }
    let mut v: Vec<Scored> = by_name.into_values().collect();
    v.sort_by(|a, b| b.score.cmp(&a.score).then(a.index.cmp(&b.index)));
    v
}

/// Decide whether the top hit can be launched without asking.
pub fn decide(ranked: &[Scored]) -> AppMatch {
    let Some(top) = ranked.first() else {
        return AppMatch::NoMatch;
    };
    if top.score < 350 {
        return AppMatch::NoMatch;
    }
    match ranked.get(1) {
        // A keyword hit (description, exe or id words) is only a hint: confirm it.
        None if top.why == "keyword" => AppMatch::Ambiguous(vec![top.clone()]),
        None => AppMatch::Clear(top.clone()),
        Some(second) => {
            if top.score >= 1000 && second.score < 1000 || top.score - second.score >= 150 {
                AppMatch::Clear(top.clone())
            } else {
                let close = ranked
                    .iter()
                    .filter(|s| top.score - s.score < 150)
                    .take(4)
                    .cloned()
                    .collect();
                AppMatch::Ambiguous(close)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, kw: &[&str]) -> AppEntry {
        AppEntry {
            name: name.into(),
            kind: "lnk".into(),
            target: format!("{name}.lnk"),
            source: "test".into(),
            keywords: kw.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn apps() -> Vec<AppEntry> {
        vec![
            e("Crate", &["crate player"]),
            e("Argus", &["argus"]),
            e("Notepad", &[]),
            e("Snipping Tool", &[]),
            e("Calculator", &[]),
            e("Notepad++", &[]),
            e("Visual Studio Code", &["code"]),
        ]
    }

    fn top(q: &str, al: &BTreeMap<String, String>) -> AppMatch {
        decide(&rank(q, &apps(), al))
    }

    #[test]
    fn exact_and_filler() {
        let none = BTreeMap::new();
        assert!(
            matches!(top("crate", &none), AppMatch::Clear(s) if apps()[s.index].name == "Crate")
        );
        assert!(
            matches!(top("the Argus app", &none), AppMatch::Clear(s) if apps()[s.index].name == "Argus")
        );
        assert!(
            matches!(top("snipping tool", &none), AppMatch::Clear(s) if apps()[s.index].name == "Snipping Tool")
        );
    }

    #[test]
    fn typo_is_clear_but_labelled() {
        match top("cratee", &BTreeMap::new()) {
            AppMatch::Clear(s) => {
                assert_eq!(apps()[s.index].name, "Crate");
                assert_eq!(s.why, "typo");
            }
            m => panic!("{m:?}"),
        }
        assert!(matches!(
            top("snipin tool", &BTreeMap::new()),
            AppMatch::Clear(_)
        ));
    }

    #[test]
    fn close_scores_ask() {
        // "note" is a prefix of both Notepad and Notepad++.
        match top("note", &BTreeMap::new()) {
            AppMatch::Ambiguous(v) => assert!(v.len() >= 2),
            AppMatch::Clear(s) => assert_eq!(apps()[s.index].name, "Notepad"),
            m => panic!("{m:?}"),
        }
    }

    #[test]
    fn vague_needs_alias() {
        assert_eq!(top("my music app", &BTreeMap::new()), AppMatch::NoMatch);
        let kw = vec![e("Media Player", &["music"])];
        assert!(
            matches!(
                decide(&rank("my music app", &kw, &BTreeMap::new())),
                AppMatch::Ambiguous(_)
            ),
            "keyword-only hit must be confirmed"
        );
        let mut al = BTreeMap::new();
        al.insert("music".to_string(), "Crate".to_string());
        assert!(
            matches!(top("my music app", &al), AppMatch::Clear(s) if apps()[s.index].name == "Crate")
        );
    }

    #[test]
    fn distance() {
        assert_eq!(edit_distance("crate", "cratee"), 1);
        assert_eq!(edit_distance("teh", "the"), 1);
        assert_eq!(edit_distance("abc", "xyz"), 3);
    }
}
