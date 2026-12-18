use crate::{UiNode, fuzzy_score};
use std::time::{Duration, Instant};

/// Tracks depth, node-count and time limits while a UI tree is walked.
pub struct WalkState {
    max_depth: usize,
    max_nodes: usize,
    deadline: Instant,
    taken: usize,
    pub truncated: bool,
    pub reason: Option<&'static str>,
}

impl WalkState {
    pub fn new(max_depth: usize, max_nodes: usize, budget: Duration) -> Self {
        Self {
            max_depth,
            max_nodes,
            deadline: Instant::now() + budget,
            taken: 0,
            truncated: false,
            reason: None,
        }
    }

    /// Ask to include a node at `depth` (root = 0). Returns false and records
    /// why when a limit is hit.
    pub fn admit(&mut self, depth: usize) -> bool {
        if depth > self.max_depth {
            self.mark("depth limit");
            return false;
        }
        if self.taken >= self.max_nodes {
            self.mark("node limit");
            return false;
        }
        // Check the clock every 64 nodes: Instant::now is cheap but not free.
        if self.taken.is_multiple_of(64) && Instant::now() > self.deadline {
            self.mark("time budget");
            return false;
        }
        self.taken += 1;
        true
    }

    pub fn taken(&self) -> usize {
        self.taken
    }

    fn mark(&mut self, why: &'static str) {
        self.truncated = true;
        self.reason.get_or_insert(why);
    }
}

/// The node with this `ref_id`.
pub fn find_ref(root: &UiNode, ref_id: u32) -> Option<&UiNode> {
    if root.ref_id == ref_id {
        return Some(root);
    }
    root.children.iter().find_map(|c| find_ref(c, ref_id))
}

/// Enabled nodes whose name matches `query`, best first. Nodes that offer an
/// action pattern beat plain labels with the same name.
pub fn find_by_name<'a>(root: &'a UiNode, query: &str) -> Vec<&'a UiNode> {
    fn walk<'a>(n: &'a UiNode, q: &str, out: &mut Vec<(u32, &'a UiNode)>) {
        let s = fuzzy_score(q, &n.name);
        if s > 0 && n.enabled {
            let actionable = n.patterns.iter().any(|p| {
                matches!(
                    p,
                    crate::Pattern::Invoke
                        | crate::Pattern::Toggle
                        | crate::Pattern::SelectionItem
                        | crate::Pattern::Value
                        | crate::Pattern::ExpandCollapse
                )
            });
            out.push((s + if actionable { 50 } else { 0 }, n));
        }
        for c in &n.children {
            walk(c, q, out);
        }
    }
    let mut out = Vec::new();
    walk(root, query, &mut out);
    // Stable sort keeps tree order among equals.
    out.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    out.into_iter().map(|(_, n)| n).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn node(ref_id: u32, name: &str, patterns: Vec<crate::Pattern>, kids: Vec<UiNode>) -> UiNode {
        UiNode {
            ref_id,
            role: "X".into(),
            name: name.into(),
            value: None,
            bounds: Default::default(),
            enabled: true,
            patterns,
            children: kids,
        }
    }
    #[test]
    fn name_lookup_prefers_actionable() {
        let tree = node(
            1,
            "root",
            vec![],
            vec![
                node(2, "Save", vec![], vec![]),
                node(3, "Save", vec![crate::Pattern::Invoke], vec![]),
                node(4, "Save as...", vec![crate::Pattern::Invoke], vec![]),
            ],
        );
        let hits = find_by_name(&tree, "save");
        assert_eq!(
            hits.iter().map(|n| n.ref_id).collect::<Vec<_>>(),
            vec![3, 2, 4]
        );
        assert_eq!(find_ref(&tree, 4).unwrap().name, "Save as...");
        assert!(find_ref(&tree, 9).is_none());
        assert!(find_by_name(&tree, "zzz").is_empty());
    }
    #[test]
    fn node_limit() {
        let mut s = WalkState::new(10, 3, Duration::from_secs(5));
        assert!(s.admit(0) && s.admit(1) && s.admit(1));
        assert!(!s.admit(1));
        assert!(s.truncated);
        assert_eq!(s.reason, Some("node limit"));
        assert_eq!(s.taken(), 3);
    }
    #[test]
    fn depth_limit() {
        let mut s = WalkState::new(2, 100, Duration::from_secs(5));
        assert!(s.admit(2));
        assert!(!s.admit(3));
        assert_eq!(s.reason, Some("depth limit"));
    }
    #[test]
    fn time_budget() {
        let mut s = WalkState::new(10, 100, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(2));
        assert!(!s.admit(0));
        assert_eq!(s.reason, Some("time budget"));
    }
}
