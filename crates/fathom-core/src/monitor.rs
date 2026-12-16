use crate::Bounds;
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

#[cfg(test)]
mod tests {
    use super::*;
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
