use crate::{MonitorInfo, Observation, UiNode, WindowInfo};
use std::fmt::Write;

/// Compact indented outline for feeding a small LLM:
/// `[ref] Role 'name' =value [Patterns] @x,y wxh` (disabled elements marked `disabled`).
pub fn format_outline(node: &UiNode) -> String {
    let mut out = String::new();
    write_node(&mut out, node, 0);
    out
}

fn write_node(out: &mut String, n: &UiNode, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    let _ = write!(out, "[{}] {}", n.ref_id, n.role);
    if !n.name.is_empty() {
        let _ = write!(out, " '{}'", one_line(&n.name, 80));
    }
    if let Some(v) = n.value.as_ref().filter(|v| !v.is_empty()) {
        let _ = write!(out, " ={}", one_line(v, 60));
    }
    if !n.patterns.is_empty() {
        let names: Vec<&str> = n.patterns.iter().map(|p| p.name()).collect();
        let _ = write!(out, " [{}]", names.join(","));
    }
    if !n.enabled {
        out.push_str(" disabled");
    }
    let _ = write!(
        out,
        " @{},{} {}x{}",
        n.bounds.x, n.bounds.y, n.bounds.width, n.bounds.height
    );
    out.push('\n');
    for c in &n.children {
        write_node(out, c, depth + 1);
    }
}

fn one_line(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut}…")
}

pub fn format_monitors(monitors: &[MonitorInfo]) -> String {
    let mut out = String::new();
    for m in monitors {
        let _ = writeln!(
            out,
            "monitor {} {} {}x{} @{},{} scale {:.2} {}{}",
            m.id,
            m.name,
            m.bounds.width,
            m.bounds.height,
            m.bounds.x,
            m.bounds.y,
            m.dpi_scale,
            m.position.as_str(),
            if m.primary { " (primary)" } else { "" }
        );
    }
    out
}

pub fn format_windows(windows: &[WindowInfo]) -> String {
    let mut out = String::new();
    for w in windows {
        let _ = writeln!(
            out,
            "{}0x{:x} pid {} {} '{}' {}x{} @{},{} monitor {}{}",
            if w.focused { "* " } else { "  " },
            w.id,
            w.pid,
            w.process_name,
            one_line(&w.title, 60),
            w.bounds.width,
            w.bounds.height,
            w.bounds.x,
            w.bounds.y,
            w.monitor_id.as_deref().unwrap_or("?"),
            if w.elevated { " ELEVATED" } else { "" }
        );
    }
    out
}

impl Observation {
    /// Human-readable timing block.
    pub fn format_timings(&self) -> String {
        let mut out = String::new();
        for t in &self.timings {
            let _ = writeln!(out, "  {:<12} {:>8.1} ms", t.stage, t.millis);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, Pattern};

    fn node(id: u32, role: &str, name: &str, kids: Vec<UiNode>) -> UiNode {
        UiNode {
            ref_id: id,
            role: role.into(),
            name: name.into(),
            value: None,
            bounds: Bounds {
                x: 1,
                y: 2,
                width: 30,
                height: 40,
            },
            enabled: true,
            patterns: vec![],
            children: kids,
        }
    }

    #[test]
    fn outline_indents_and_formats() {
        let mut btn = node(2, "Button", "Save", vec![]);
        btn.patterns = vec![Pattern::Invoke];
        let root = node(1, "Window", "Notepad", vec![btn]);
        let s = format_outline(&root);
        assert_eq!(
            s,
            "[1] Window 'Notepad' @1,2 30x40\n  [2] Button 'Save' [Invoke] @1,2 30x40\n"
        );
    }

    #[test]
    fn outline_value_disabled_and_newlines() {
        let mut n = node(1, "Edit", "a\nb", vec![]);
        n.value = Some("hello".into());
        n.enabled = false;
        let s = format_outline(&n);
        assert_eq!(s, "[1] Edit 'a b' =hello disabled @1,2 30x40\n");
    }

    #[test]
    fn long_names_truncated() {
        let n = node(1, "Text", &"x".repeat(200), vec![]);
        assert!(format_outline(&n).contains('…'));
    }
}
