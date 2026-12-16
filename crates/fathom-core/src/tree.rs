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

#[cfg(test)]
mod tests {
    use super::*;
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
