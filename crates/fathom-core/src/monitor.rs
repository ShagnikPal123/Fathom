use crate::{Bounds, MonitorInfo, Side};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RelativePosition {
    /// This is the primary monitor.
    Primary,
    Left,
    Right,
    Above,
    Below,
    /// Overlapping the primary (mirrored or odd layouts).
    Overlapping,
}

impl RelativePosition {
    pub fn as_str(self) -> &'static str {
        match self {
            RelativePosition::Primary => "primary",
            RelativePosition::Left => "left",
            RelativePosition::Right => "right",
            RelativePosition::Above => "above",
            RelativePosition::Below => "below",
            RelativePosition::Overlapping => "overlapping",
        }
    }
}

/// Where `monitor` sits relative to `primary`. Uses the larger edge gap, so a
/// diagonal neighbour is classified by the axis it is furthest along.
pub fn relative_position(primary: &Bounds, monitor: &Bounds, is_primary: bool) -> RelativePosition {
    if is_primary {
        return RelativePosition::Primary;
    }
    let right_gap = monitor.x as i64 - primary.right() as i64; // >= 0: monitor is right
    let left_gap = primary.x as i64 - monitor.right() as i64; // >= 0: monitor is left
    let below_gap = monitor.y as i64 - primary.bottom() as i64;
    let above_gap = primary.y as i64 - monitor.bottom() as i64;
    let best = [
        (right_gap, RelativePosition::Right),
        (left_gap, RelativePosition::Left),
        (below_gap, RelativePosition::Below),
        (above_gap, RelativePosition::Above),
    ]
    .into_iter()
    .max_by_key(|(gap, _)| *gap)
    .unwrap();
    if best.0 < 0 {
        RelativePosition::Overlapping
    } else {
        best.1
    }
}

/// Target rectangle for a window snapped to `side` of `area` (a monitor's work area).
pub fn snap_bounds(area: &Bounds, side: Side) -> Bounds {
    let half = area.width / 2;
    match side {
        Side::Full => *area,
        Side::Left => Bounds {
            width: half,
            ..*area
        },
        Side::Right => Bounds {
            x: area.x + half as i32,
            width: area.width - half,
            ..*area
        },
    }
}

/// Work out which monitor a spoken or typed phrase means, from geometry alone.
///
/// Monitors are ordered primary first, then the rest left-to-right (then top-to-bottom).
/// - a bare number is a monitor id ("1", "2");
/// - "primary", "main", "first" (screen/monitor/display) is the primary;
/// - "secondary", "second", "other", "external" is the first non-primary monitor
///   (with two monitors, simply the one that is not primary); "third" is the next one;
/// - "left" / "right" / "top" / "bottom" is the monitor furthest in that direction,
///   judged by monitor centres, so "left monitor" is the physically leftmost one.
pub fn resolve_monitor(phrase: &str, mons: &[MonitorInfo]) -> Result<usize, String> {
    if mons.is_empty() {
        return Err("no monitors".into());
    }
    let lower = phrase.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            !w.is_empty()
                && !matches!(
                    *w,
                    "the" | "screen" | "monitor" | "display" | "my" | "on" | "to" | "a"
                )
        })
        .collect();
    let [word] = words.as_slice() else {
        return Err(format!("could not understand monitor '{phrase}'"));
    };
    let by_ordinal = |n: usize| -> Result<usize, String> {
        let mut order: Vec<usize> = (0..mons.len()).collect();
        order.sort_by_key(|&i| (!mons[i].primary, mons[i].bounds.x, mons[i].bounds.y));
        order.get(n).copied().ok_or_else(|| {
            format!(
                "there is no monitor number {} (found {})",
                n + 1,
                mons.len()
            )
        })
    };
    let centre = |i: usize| {
        let b = &mons[i].bounds;
        (
            b.x as i64 * 2 + b.width as i64,
            b.y as i64 * 2 + b.height as i64,
        )
    };
    let extreme = |key: &dyn Fn(usize) -> i64| -> Result<usize, String> {
        if mons.len() < 2 {
            return Err(format!("'{phrase}' is ambiguous: only one monitor"));
        }
        let mut idx: Vec<usize> = (0..mons.len()).collect();
        idx.sort_by_key(|&i| key(i));
        Ok(idx[0])
    };
    match *word {
        "primary" | "main" | "first" | "1st" => by_ordinal(0),
        "secondary" | "second" | "2nd" | "other" | "external" => by_ordinal(1),
        "third" | "3rd" => by_ordinal(2),
        "left" => extreme(&|i| centre(i).0),
        "right" => extreme(&|i| -centre(i).0),
        "top" | "upper" => extreme(&|i| centre(i).1),
        "bottom" | "lower" => extreme(&|i| -centre(i).1),
        n if n.chars().all(|c| c.is_ascii_digit()) => mons
            .iter()
            .position(|m| m.id == n)
            .ok_or_else(|| format!("no monitor with id {n}")),
        _ => Err(format!("could not understand monitor '{phrase}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mon(id: &str, primary: bool, x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        let bounds = b(x, y, w, h);
        MonitorInfo {
            id: id.into(),
            name: format!("\\\\.\\DISPLAY{id}"),
            bounds,
            work: bounds,
            dpi_scale: 1.0,
            primary,
            position: RelativePosition::Primary,
        }
    }
    /// This PC: primary 2560x1440 at 0,0 and a 1920x1080 monitor to its right, offset down.
    fn two() -> Vec<MonitorInfo> {
        vec![
            mon("1", true, 0, 0, 2560, 1440),
            mon("2", false, 2560, 130, 1920, 1080),
        ]
    }
    #[test]
    fn resolver_two_monitors() {
        let m = two();
        for p in [
            "second screen",
            "secondary",
            "other monitor",
            "2",
            "the right monitor",
            "right",
        ] {
            assert_eq!(resolve_monitor(p, &m), Ok(1), "{p}");
        }
        for p in [
            "primary",
            "first screen",
            "main display",
            "1",
            "left monitor",
            "left",
        ] {
            assert_eq!(resolve_monitor(p, &m), Ok(0), "{p}");
        }
        assert!(resolve_monitor("third screen", &m).is_err());
        assert!(resolve_monitor("banana", &m).is_err());
        assert!(resolve_monitor("9", &m).is_err());
    }
    #[test]
    fn resolver_secondary_on_the_left() {
        let m = vec![
            mon("1", true, 0, 0, 1920, 1080),
            mon("2", false, -1920, 0, 1920, 1080),
        ];
        assert_eq!(resolve_monitor("left monitor", &m), Ok(1));
        assert_eq!(resolve_monitor("second screen", &m), Ok(1));
        assert_eq!(resolve_monitor("right screen", &m), Ok(0));
    }
    #[test]
    fn resolver_single_monitor_left_is_ambiguous() {
        let m = vec![mon("1", true, 0, 0, 1920, 1080)];
        assert!(resolve_monitor("left", &m).is_err());
        assert_eq!(resolve_monitor("primary", &m), Ok(0));
    }
    #[test]
    fn snap_halves() {
        let a = b(2560, 130, 1920, 1040);
        assert_eq!(snap_bounds(&a, Side::Full), a);
        assert_eq!(snap_bounds(&a, Side::Left), b(2560, 130, 960, 1040));
        assert_eq!(snap_bounds(&a, Side::Right), b(3520, 130, 960, 1040));
        let odd = b(0, 0, 1921, 100);
        let (l, r) = (
            snap_bounds(&odd, Side::Left),
            snap_bounds(&odd, Side::Right),
        );
        assert_eq!(l.width + r.width, 1921);
        assert_eq!(l.right(), r.x);
    }
    fn b(x: i32, y: i32, w: u32, h: u32) -> Bounds {
        Bounds {
            x,
            y,
            width: w,
            height: h,
        }
    }
    #[test]
    fn primary_is_primary() {
        let p = b(0, 0, 2560, 1440);
        assert_eq!(relative_position(&p, &p, true), RelativePosition::Primary);
    }
    #[test]
    fn right_and_left() {
        let p = b(0, 0, 2560, 1440);
        assert_eq!(
            relative_position(&p, &b(2560, 0, 1920, 1080), false),
            RelativePosition::Right
        );
        assert_eq!(
            relative_position(&p, &b(-1920, 0, 1920, 1080), false),
            RelativePosition::Left
        );
    }
    #[test]
    fn above_and_below() {
        let p = b(0, 0, 2560, 1440);
        assert_eq!(
            relative_position(&p, &b(0, -1080, 1920, 1080), false),
            RelativePosition::Above
        );
        assert_eq!(
            relative_position(&p, &b(0, 1440, 1920, 1080), false),
            RelativePosition::Below
        );
    }
    #[test]
    fn diagonal_uses_largest_gap() {
        let p = b(0, 0, 1000, 1000);
        // far to the right, slightly below
        assert_eq!(
            relative_position(&p, &b(1500, 1100, 800, 600), false),
            RelativePosition::Right
        );
    }
    #[test]
    fn overlap_detected() {
        let p = b(0, 0, 1000, 1000);
        assert_eq!(
            relative_position(&p, &b(100, 100, 1000, 1000), false),
            RelativePosition::Overlapping
        );
    }
    #[test]
    fn overlap_area_math() {
        assert_eq!(b(0, 0, 10, 10).overlap_area(&b(5, 5, 10, 10)), 25);
        assert_eq!(b(0, 0, 10, 10).overlap_area(&b(10, 0, 10, 10)), 0);
    }
}
