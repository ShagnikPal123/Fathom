//! The trimmer: turns an observation into the smallest outline a model needs.
//!
//! Only the focused window's tree is sent, depth- and node-capped, with bounds left out and
//! unnamed layout containers skipped. Between steps it also builds a diff (changed or new
//! lines + a count of what was left out), which the Claude backend sends instead of the full
//! outline to save tokens. The digest of the lines is how the loop verifies that an action
//! changed the screen.

use crate::{Observation, Outline, UiNode};
use std::collections::HashSet;
use std::fmt::Write;

pub struct Trimmer {
    pub max_nodes: usize,
    pub max_depth: usize,
    prev: Option<Vec<String>>,
}

fn fnv(lines: &[String], seed: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed
        .bytes()
        .chain(lines.iter().flat_map(|l| l.bytes().chain(*b"\n")))
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn short(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= max {
        flat.to_string()
    } else {
        let cut: String = flat.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// The end of a value: what was just typed is at the end.
fn tail(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let n = flat.chars().count();
    if n <= max {
        flat
    } else {
        format!("…{}", flat.chars().skip(n - max).collect::<String>())
    }
}

/// Containers with nothing to say: skipped, their children are kept.
fn is_noise(n: &UiNode) -> bool {
    n.name.is_empty()
        && n.value.as_deref().is_none_or(str::is_empty)
        && n.patterns.is_empty()
        && matches!(
            n.role.as_str(),
            "Pane" | "Group" | "Custom" | "Window" | "Image" | "Text" | "Separator"
        )
}

fn collect(n: &UiNode, depth: usize, max_depth: usize, budget: &mut usize, out: &mut Vec<String>) {
    if *budget == 0 {
        return;
    }
    if !is_noise(n) || depth == 0 {
        let mut l = format!("[{}] {}", n.ref_id, n.role);
        if !n.name.is_empty() {
            let _ = write!(l, " '{}'", short(&n.name, 60));
        }
        if let Some(v) = n.value.as_deref().filter(|v| !v.is_empty()) {
            let _ = write!(l, " ={}", tail(v, 60));
        }
        if !n.enabled {
            l.push_str(" disabled");
        }
        out.push(l);
        *budget -= 1;
    }
    if depth < max_depth {
        for c in &n.children {
            collect(c, depth + 1, max_depth, budget, out);
        }
    }
}

impl Trimmer {
    pub fn new(max_nodes: usize, max_depth: usize) -> Self {
        Self {
            max_nodes,
            max_depth,
            prev: None,
        }
    }

    /// Forget the previous outline (a new conversation starts).
    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn render(&mut self, obs: &Observation) -> Outline {
        let mut header = String::new();
        let fg = obs.windows.iter().find(|w| w.focused);
        let title = obs
            .ui_tree
            .as_ref()
            .map(|t| t.window_title.clone())
            .or_else(|| fg.map(|w| w.title.clone()))
            .unwrap_or_default();
        let _ = write!(header, "Window: \"{}\"", short(&title, 80));
        if let Some(w) = fg {
            let _ = write!(header, " ({})", w.process_name);
            if let Some(m) = &w.monitor_id {
                let _ = write!(header, " on screen {} of {}", m, obs.monitors.len());
            }
        }
        if let Some(e) = &obs.ui_error {
            let _ = write!(header, "\n(cannot read this window: {})", short(e, 120));
        }
        let others: Vec<String> = obs
            .windows
            .iter()
            .filter(|w| !w.focused && !w.title.is_empty())
            .take(10)
            .map(|w| format!("'{}'", short(&w.title, 40)))
            .collect();
        if !others.is_empty() {
            let _ = write!(header, "\nOther windows: {}", others.join(", "));
        }

        let mut lines = Vec::new();
        if let Some(t) = &obs.ui_tree {
            let mut budget = self.max_nodes;
            collect(&t.root, 0, self.max_depth, &mut budget, &mut lines);
            if t.truncated || budget == 0 {
                lines.push("(outline truncated)".to_string());
            }
        }
        let digest = fnv(&lines, &title);
        let mut full = header.clone();
        full.push('\n');
        full.push_str(&lines.join("\n"));

        let diff = self.prev.as_ref().and_then(|prev| {
            let old: HashSet<&str> = prev.iter().map(String::as_str).collect();
            let new: HashSet<&str> = lines.iter().map(String::as_str).collect();
            let changed: Vec<&String> =
                lines.iter().filter(|l| !old.contains(l.as_str())).collect();
            let removed = prev.iter().filter(|l| !new.contains(l.as_str())).count();
            // A diff only pays off when most of the screen stayed the same.
            if lines.is_empty() || changed.len() * 10 > lines.len() * 6 {
                return None;
            }
            let mut d = header.clone();
            let _ = write!(
                d,
                "\n({} unchanged lines omitted, {} lines gone)\n",
                lines.len() - changed.len(),
                removed
            );
            for l in changed {
                d.push_str(l);
                d.push('\n');
            }
            Some(d)
        });
        let nodes = lines.len();
        self.prev = Some(lines);
        Outline {
            full,
            diff,
            nodes,
            digest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, Pattern, UiTree, WindowInfo};

    fn node(id: u32, role: &str, name: &str, kids: Vec<UiNode>) -> UiNode {
        UiNode {
            ref_id: id,
            role: role.into(),
            name: name.into(),
            value: None,
            bounds: Bounds::default(),
            enabled: true,
            patterns: if name.is_empty() {
                vec![]
            } else {
                vec![Pattern::Invoke]
            },
            children: kids,
        }
    }

    fn obs(buttons: &[&str]) -> Observation {
        let kids: Vec<UiNode> = buttons
            .iter()
            .enumerate()
            .map(|(i, b)| node(i as u32 + 3, "Button", b, vec![]))
            .collect();
        let root = node(1, "Window", "Calc", vec![node(2, "Pane", "", kids)]);
        Observation {
            id: 1,
            windows: vec![WindowInfo {
                id: 1,
                title: "Calc".into(),
                process_name: "calc.exe".into(),
                pid: 1,
                bounds: Bounds::default(),
                monitor_id: Some("1".into()),
                focused: true,
                elevated: false,
            }],
            ui_tree: Some(UiTree {
                window_id: 1,
                window_title: "Calc".into(),
                node_count: 3,
                root,
                truncated: false,
                note: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn skips_noise_and_omits_bounds() {
        let o = Trimmer::new(100, 10).render(&obs(&["Seven", "Eight"]));
        assert!(o.full.contains("[3] Button 'Seven'"));
        assert!(!o.full.contains("Pane"));
        assert!(!o.full.contains('@'));
        assert!(
            o.full
                .starts_with("Window: \"Calc\" (calc.exe) on screen 1 of 0")
        );
    }

    #[test]
    fn caps_nodes() {
        let names: Vec<String> = (0..50).map(|i| format!("b{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let o = Trimmer::new(10, 10).render(&obs(&refs));
        assert_eq!(o.nodes, 11);
        assert!(o.full.contains("(outline truncated)"));
    }

    #[test]
    fn diff_and_digest() {
        let names: Vec<String> = (0..30).map(|i| format!("b{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut t = Trimmer::new(100, 10);
        let a = t.render(&obs(&refs));
        assert!(a.diff.is_none());
        let same = t.render(&obs(&refs));
        assert_eq!(a.digest, same.digest);
        assert!(!same.diff.unwrap().contains("30 unchanged lines omitted"));
        let mut changed: Vec<&str> = refs.clone();
        changed[5] = "CHANGED";
        let b = t.render(&obs(&changed));
        assert_ne!(a.digest, b.digest);
        let d = b.diff.unwrap();
        assert!(d.contains("CHANGED") && !d.contains("'b7'"));
        assert!(d.len() < b.full.len() / 2);
    }
}
