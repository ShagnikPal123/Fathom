//! Renders the annotation shapes and agent cursor to PNG (no Windows needed).
//! `cargo run -p fathom-app --example annot_preview -- out_dir`
#[path = "../src/gfx.rs"]
#[allow(dead_code)]
mod gfx;
#[path = "../src/shapes.rs"]
#[allow(dead_code)]
mod shapes;

use fathom_core::{Annotation, Shape};

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    std::fs::create_dir_all(&dir).unwrap();
    let mk = |shape, label: &str| Annotation {
        shape,
        x: 200,
        y: 160,
        x2: 420,
        y2: 260,
        radius: 36,
        label: label.into(),
        ms: 1,
    };
    for (n, a) in [
        ("circle", mk(Shape::Circle, "Click Save")),
        ("arrow", mk(Shape::Arrow, "Drag the file here")),
        ("label", mk(Shape::Label, "Fathom is typing")),
    ] {
        let (g, _, _) = shapes::draw(&a, 2.0).unwrap();
        g.pm.save_png(format!("{dir}/{n}.png")).unwrap();
    }
    shapes::cursor_sprite(2.0)
        .pm
        .save_png(format!("{dir}/cursor.png"))
        .unwrap();
}
