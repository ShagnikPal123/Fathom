//! Display enumeration via CoreGraphics. Global coordinates are CG space (points,
//! origin top-left of the primary display, y down), the same space AX uses.

use crate::types::*;
use objc2_core_graphics::{
    CGDisplayBounds, CGDisplayIsMain, CGDisplayPixelsWide, CGGetActiveDisplayList,
};

pub fn monitors() -> Vec<Monitor> {
    let mut ids = [0u32; 16];
    let mut n = 0u32;
    // SAFETY: both pointers are valid for the sizes passed (16 ids, one count).
    let err = unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) };
    if err.0 != 0 {
        return vec![];
    }
    ids[..n as usize]
        .iter()
        .map(|&id| {
            let b = CGDisplayBounds(id);
            let px = CGDisplayPixelsWide(id) as f64;
            Monitor {
                id,
                bounds: Rect {
                    x: b.origin.x,
                    y: b.origin.y,
                    w: b.size.width,
                    h: b.size.height,
                },
                scale: if b.size.width > 0.0 {
                    px / b.size.width
                } else {
                    1.0
                },
                primary: CGDisplayIsMain(id),
            }
        })
        .collect()
}

/// Resolve "second screen", "other monitor", "left monitor" from geometry. Two displays:
/// "second"/"other" = the non-primary one. More than two: only left/right/top/bottom,
/// or `None` so the caller can ask (PLAN.md section 11).
pub fn resolve(mons: &[Monitor], phrase: &str) -> Option<u32> {
    let p = phrase.to_lowercase();
    let non_primary: Vec<_> = mons.iter().filter(|m| !m.primary).collect();
    if mons.len() == 2 && (p.contains("second") || p.contains("other") || p.contains("secondary")) {
        return non_primary.first().map(|m| m.id);
    }
    let pick = |f: fn(&Monitor) -> f64, max: bool| {
        mons.iter()
            .max_by(|a, b| {
                let o = f(a).partial_cmp(&f(b)).unwrap();
                if max { o } else { o.reverse() }
            })
            .map(|m| m.id)
    };
    if p.contains("left") {
        return pick(|m| m.bounds.x, false);
    }
    if p.contains("right") {
        return pick(|m| m.bounds.x, true);
    }
    if p.contains("top") || p.contains("above") {
        return pick(|m| m.bounds.y, false);
    }
    if p.contains("bottom") || p.contains("below") {
        return pick(|m| m.bounds.y, true);
    }
    if p.contains("main") || p.contains("primary") || p.contains("first") {
        return mons.iter().find(|m| m.primary).map(|m| m.id);
    }
    None
}
