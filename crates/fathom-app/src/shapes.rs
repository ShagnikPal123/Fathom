//! Pure drawing for annotations and the agent cursor (no OS calls, so it is unit-tested on
//! every platform; `overlay` puts the result on screen on Windows).
#![cfg_attr(not(windows), allow(dead_code))]

use crate::gfx::{Gfx, Rect, Weight, rgba};
use fathom_core::{Annotation, Shape};
use tiny_skia::PathBuilder;

pub const ACCENT: u32 = 0x2F7BFF; // blue
pub const INK: u32 = 0x14161B; // near-black label background

/// Arrow-pointer sprite, tip at (4, 4) logical.
pub fn cursor_sprite(scale: f32) -> Gfx {
    let mut g = Gfx::new(48.0, 48.0, scale);
    let mut b = PathBuilder::new();
    for (i, (x, y)) in [
        (4.0, 4.0),
        (4.0, 24.0),
        (9.0, 19.0),
        (12.5, 27.0),
        (16.0, 25.5),
        (12.5, 18.0),
        (19.0, 18.0),
    ]
    .iter()
    .enumerate()
    {
        if i == 0 {
            b.move_to(*x, *y);
        } else {
            b.line_to(*x, *y);
        }
    }
    b.close();
    if let Some(p) = b.finish() {
        g.stroke_path(&p, 5.0, rgba(0xFFFFFF, 1.0));
        g.fill_path(&p, rgba(ACCENT, 1.0));
    }
    g
}

/// Pill with `text`; returns its width (logical) so callers can size the canvas first.
fn pill_width(text: &str) -> f32 {
    (Gfx::measure(text, 13.0, Weight::Semibold) + 24.0).min(420.0)
}

fn draw_pill(g: &mut Gfx, cx: f32, top: f32, text: &str) {
    let w = pill_width(text);
    let t = Gfx::fit(text, 13.0, Weight::Semibold, w - 24.0);
    let r = Rect::new(cx - w / 2.0, top, w, 28.0);
    g.shadow(r, 14.0, 10.0, 3.0, 0.35);
    g.fill_rrect(r, 14.0, rgba(INK, 0.94));
    g.stroke_rrect(r, 14.0, 1.0, rgba(0xFFFFFF, 0.18));
    g.text_centered(
        cx,
        top + 19.0,
        &t,
        13.0,
        Weight::Semibold,
        rgba(0xFFFFFF, 1.0),
    );
}

/// Render `a` and say where its window goes (physical px). Pure drawing, no OS calls.
pub fn draw(a: &Annotation, scale: f32) -> Option<(Gfx, i32, i32)> {
    let s = scale;
    match a.shape {
        Shape::Circle => {
            let r = if a.radius > 0 {
                a.radius as f32 / s
            } else {
                36.0
            };
            let pad = 14.0;
            let has_label = !a.label.is_empty();
            let w = (2.0 * r + 2.0 * pad).max(if has_label {
                pill_width(&a.label) + 16.0
            } else {
                0.0
            });
            let h = 2.0 * r + 2.0 * pad + if has_label { 38.0 } else { 0.0 };
            let mut g = Gfx::new(w, h, s);
            let (cx, cy) = (w / 2.0, pad + r);
            g.stroke_circle(cx, cy, r, 7.0, rgba(0xFFFFFF, 0.55));
            g.stroke_circle(cx, cy, r, 3.5, rgba(ACCENT, 1.0));
            if has_label {
                draw_pill(&mut g, cx, 2.0 * r + 2.0 * pad + 4.0, &a.label);
            }
            Some((g, a.x - (w / 2.0 * s) as i32, a.y - ((pad + r) * s) as i32))
        }
        Shape::Label => {
            let w = pill_width(&a.label) + 24.0;
            let mut g = Gfx::new(w, 52.0, s);
            draw_pill(&mut g, w / 2.0, 10.0, &a.label);
            Some((g, a.x - (w / 2.0 * s) as i32, a.y - (24.0 * s) as i32))
        }
        Shape::Arrow => {
            let m = 28.0 + pill_width(&a.label) / 2.0;
            let (x1, y1, x2, y2) = (a.x as f32, a.y as f32, a.x2 as f32, a.y2 as f32);
            let (left, top) = (x1.min(x2) - m * s, y1.min(y2) - m * s);
            let w = ((x1 - x2).abs() / s + 2.0 * m).max(60.0);
            let h = ((y1 - y2).abs() / s + 2.0 * m).max(60.0);
            let mut g = Gfx::new(w, h, s);
            let p = |x: f32, y: f32| ((x - left) / s, (y - top) / s);
            let ((lx1, ly1), (lx2, ly2)) = (p(x1, y1), p(x2, y2));
            let (dx, dy) = (lx2 - lx1, ly2 - ly1);
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = (dx / len, dy / len);
            // Shaft stops at the head's base so the tip stays sharp.
            let (bx, by) = (lx2 - ux * 14.0, ly2 - uy * 14.0);
            g.line(lx1, ly1, bx, by, 7.0, rgba(0xFFFFFF, 0.55));
            g.line(lx1, ly1, bx, by, 3.5, rgba(ACCENT, 1.0));
            let (nx, ny) = (-uy, ux);
            let mut b = PathBuilder::new();
            b.move_to(lx2, ly2);
            b.line_to(bx + nx * 8.0, by + ny * 8.0);
            b.line_to(bx - nx * 8.0, by - ny * 8.0);
            b.close();
            if let Some(path) = b.finish() {
                g.stroke_path(&path, 3.0, rgba(0xFFFFFF, 0.55));
                g.fill_path(&path, rgba(ACCENT, 1.0));
            }
            if !a.label.is_empty() {
                draw_pill(&mut g, lx1, ly1 - 40.0, &a.label);
            }
            Some((g, left as i32, top as i32))
        }
        Shape::Cursor => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann(shape: Shape, label: &str) -> Annotation {
        Annotation {
            shape,
            x: 500,
            y: 400,
            x2: 800,
            y2: 600,
            radius: 40,
            label: label.into(),
            ms: 1000,
        }
    }

    #[test]
    fn shapes_draw_something_visible() {
        for sh in [Shape::Circle, Shape::Arrow, Shape::Label] {
            let (g, _, _) = draw(&ann(sh, "Click Save"), 1.25).expect("draws");
            assert!(g.pm.data().iter().any(|b| *b != 0), "{sh:?} is blank");
        }
    }

    #[test]
    fn circle_window_is_centred_on_the_target() {
        let (g, x, y) = draw(&ann(Shape::Circle, ""), 1.0).unwrap();
        let cx = x + g.pm.width() as i32 / 2;
        assert!((cx - 500).abs() <= 1);
        assert!(y < 400 && y + g.pm.height() as i32 > 400);
    }
}
