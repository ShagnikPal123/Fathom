//! A tiny anti-aliased 2D renderer for Fathom's own UI (pill, input bar, setup card).
//!
//! Everything is drawn with `tiny-skia` (smooth edges, gradients, soft shadows) and `fontdue`
//! (grayscale anti-aliased Inter text) into a premultiplied RGBA buffer. The Windows shell
//! hands that buffer to a per-pixel-alpha layered window, so there are no GDI regions and
//! no jagged edges. It has no OS dependency, so the layouts can be previewed as PNGs on any
//! machine (see `examples/ui_preview.rs`).
#![cfg_attr(not(windows), allow(dead_code))]

use fontdue::{Font, FontSettings};
use std::{cell::RefCell, collections::HashMap};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Point, SpreadMode, Stroke, Transform,
};

static MEDIUM: &[u8] = include_bytes!("../assets/Inter-Medium.otf");
static SEMIBOLD: &[u8] = include_bytes!("../assets/Inter-SemiBold.otf");

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Weight {
    Medium,
    Semibold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// 0xRRGGBB plus alpha 0..=1.
pub fn rgba(hex: u32, a: f32) -> Color {
    Color::from_rgba8(
        (hex >> 16) as u8,
        (hex >> 8) as u8,
        hex as u8,
        (a * 255.0) as u8,
    )
}

thread_local! {
    static FONTS: (Font, Font) = (
        Font::from_bytes(MEDIUM, FontSettings::default()).expect("bundled font"),
        Font::from_bytes(SEMIBOLD, FontSettings::default()).expect("bundled font"),
    );
    #[allow(clippy::type_complexity)]
    static GLYPHS: RefCell<HashMap<(char, u32, Weight), (fontdue::Metrics, Vec<u8>)>> =
        RefCell::new(HashMap::new());
}

fn with_font<R>(w: Weight, f: impl FnOnce(&Font) -> R) -> R {
    FONTS.with(|(m, s)| f(if w == Weight::Medium { m } else { s }))
}

/// A canvas in logical units; `scale` converts to device pixels.
pub struct Gfx {
    pub pm: Pixmap,
    pub scale: f32,
}

impl Gfx {
    pub fn new(w_logical: f32, h_logical: f32, scale: f32) -> Self {
        let w = (w_logical * scale).ceil().max(1.0) as u32;
        let h = (h_logical * scale).ceil().max(1.0) as u32;
        Gfx {
            pm: Pixmap::new(w, h).expect("pixmap"),
            scale,
        }
    }

    fn tf(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    fn solid(c: Color) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(c);
        p.anti_alias = true;
        p
    }

    pub fn rrect_path(r: Rect, rad: f32) -> Path {
        let rad = rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let k = 0.552_284_8 * rad;
        let (x, y, w, h) = (r.x, r.y, r.w, r.h);
        let mut b = PathBuilder::new();
        b.move_to(x + rad, y);
        b.line_to(x + w - rad, y);
        b.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
        b.line_to(x + w, y + h - rad);
        b.cubic_to(
            x + w,
            y + h - rad + k,
            x + w - rad + k,
            y + h,
            x + w - rad,
            y + h,
        );
        b.line_to(x + rad, y + h);
        b.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
        b.line_to(x, y + rad);
        b.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
        b.close();
        b.finish().expect("rrect")
    }

    pub fn fill_rrect(&mut self, r: Rect, rad: f32, c: Color) {
        let p = Self::rrect_path(r, rad);
        self.pm
            .fill_path(&p, &Self::solid(c), FillRule::Winding, self.tf(), None);
    }

    /// Vertical gradient fill (top colour to bottom colour).
    pub fn fill_rrect_vgrad(&mut self, r: Rect, rad: f32, top: Color, bottom: Color) {
        let p = Self::rrect_path(r, rad);
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(sh) = LinearGradient::new(
            Point::from_xy(0.0, r.y),
            Point::from_xy(0.0, r.y + r.h),
            vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = sh;
        }
        self.pm
            .fill_path(&p, &paint, FillRule::Winding, self.tf(), None);
    }

    /// Inside-aligned hairline border.
    pub fn stroke_rrect(&mut self, r: Rect, rad: f32, width: f32, c: Color) {
        let inset = width / 2.0;
        let r2 = Rect::new(r.x + inset, r.y + inset, r.w - width, r.h - width);
        let p = Self::rrect_path(r2, (rad - inset).max(0.0));
        let st = Stroke {
            width,
            ..Stroke::default()
        };
        self.pm
            .stroke_path(&p, &Self::solid(c), &st, self.tf(), None);
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, rad: f32, c: Color) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, rad) {
            self.pm
                .fill_path(&p, &Self::solid(c), FillRule::Winding, self.tf(), None);
        }
    }

    pub fn fill_path(&mut self, p: &Path, c: Color) {
        self.pm
            .fill_path(p, &Self::solid(c), FillRule::Winding, self.tf(), None);
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, rad: f32, width: f32, c: Color) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, rad) {
            self.stroke_path(&p, width, c);
        }
    }

    pub fn stroke_path(&mut self, p: &Path, width: f32, c: Color) {
        let st = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        self.pm
            .stroke_path(p, &Self::solid(c), &st, self.tf(), None);
    }

    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
        let mut b = PathBuilder::new();
        b.move_to(x1, y1);
        b.line_to(x2, y2);
        if let Some(p) = b.finish() {
            self.stroke_path(&p, width, c);
        }
    }

    /// Soft drop shadow under a rounded rectangle.
    pub fn shadow(&mut self, r: Rect, rad: f32, blur: f32, dy: f32, alpha: f32) {
        let s = self.scale;
        let (w, h) = (self.pm.width(), self.pm.height());
        let Some(mut tmp) = Pixmap::new(w, h) else {
            return;
        };
        let p = Self::rrect_path(Rect::new(r.x, r.y + dy, r.w, r.h), rad);
        tmp.fill_path(
            &p,
            &Self::solid(Color::from_rgba8(0, 0, 0, 255)),
            FillRule::Winding,
            self.tf(),
            None,
        );
        let radius = ((blur * s) / 2.0).round().max(1.0) as usize;
        box_blur_alpha(&mut tmp, radius);
        box_blur_alpha(&mut tmp, radius);
        box_blur_alpha(&mut tmp, radius);
        let paint = PixmapPaint {
            opacity: alpha,
            ..PixmapPaint::default()
        };
        self.pm
            .draw_pixmap(0, 0, tmp.as_ref(), &paint, Transform::identity(), None);
    }

    // ------------------------------------------------------------ text

    pub fn measure(text: &str, size: f32, weight: Weight) -> f32 {
        with_font(weight, |f| {
            let mut x = 0.0;
            let mut prev: Option<char> = None;
            for ch in text.chars() {
                if let Some(p) = prev
                    && let Some(k) = f.horizontal_kern(p, ch, size)
                {
                    x += k;
                }
                x += f.metrics(ch, size).advance_width;
                prev = Some(ch);
            }
            x
        })
    }

    /// Shorten with an ellipsis so the text fits `max_w`.
    pub fn fit(text: &str, size: f32, weight: Weight, max_w: f32) -> String {
        if Self::measure(text, size, weight) <= max_w {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut n = chars.len();
        while n > 1 {
            n -= 1;
            let s: String = chars[..n].iter().collect::<String>().trim_end().to_string() + "…";
            if Self::measure(&s, size, weight) <= max_w {
                return s;
            }
        }
        "…".into()
    }

    /// Draw text with its baseline at `y` (logical units). Returns the advance in logical units.
    pub fn text(&mut self, x: f32, y: f32, text: &str, size: f32, weight: Weight, c: Color) -> f32 {
        let s = self.scale;
        let px_size = size * s;
        let (cr, cg, cb, ca) = (c.red(), c.green(), c.blue(), c.alpha());
        let (pw, ph) = (self.pm.width() as i32, self.pm.height() as i32);
        let base_y = (y * s).round() as i32;
        let mut pen = x * s;
        let mut prev: Option<char> = None;
        with_font(weight, |font| {
            for ch in text.chars() {
                if let Some(p) = prev
                    && let Some(k) = font.horizontal_kern(p, ch, px_size)
                {
                    pen += k;
                }
                prev = Some(ch);
                let key = (
                    ch,
                    px_size.round() as u32 * 4 + (px_size.fract() * 4.0) as u32,
                    weight,
                );
                let (m, bmp) = GLYPHS.with(|g| {
                    g.borrow_mut()
                        .entry(key)
                        .or_insert_with(|| font.rasterize(ch, px_size))
                        .clone()
                });
                let gx = pen.round() as i32 + m.xmin;
                let gy = base_y - m.ymin - m.height as i32;
                let data = self.pm.data_mut();
                for row in 0..m.height as i32 {
                    let yy = gy + row;
                    if yy < 0 || yy >= ph {
                        continue;
                    }
                    for col in 0..m.width as i32 {
                        let xx = gx + col;
                        if xx < 0 || xx >= pw {
                            continue;
                        }
                        let cov = bmp[(row * m.width as i32 + col) as usize] as f32 / 255.0;
                        if cov <= 0.0 {
                            continue;
                        }
                        // A little extra weight so light-on-dark text does not look thin.
                        let a = cov.powf(0.85) * ca;
                        let i = ((yy * pw + xx) * 4) as usize;
                        let inv = 1.0 - a;
                        data[i] = (cr * a * 255.0 + data[i] as f32 * inv) as u8;
                        data[i + 1] = (cg * a * 255.0 + data[i + 1] as f32 * inv) as u8;
                        data[i + 2] = (cb * a * 255.0 + data[i + 2] as f32 * inv) as u8;
                        data[i + 3] = (a * 255.0 + data[i + 3] as f32 * inv) as u8;
                    }
                }
                pen += m.advance_width;
            }
        });
        (pen - x * s) / s
    }

    /// Text horizontally centred on `cx`.
    pub fn text_centered(&mut self, cx: f32, y: f32, t: &str, size: f32, w: Weight, c: Color) {
        let tw = Self::measure(t, size, w);
        self.text(cx - tw / 2.0, y, t, size, w, c);
    }

    /// BGRA premultiplied bytes for a layered window / DIB section.
    pub fn to_bgra(&self) -> Vec<u8> {
        let mut v = self.pm.data().to_vec();
        for px in v.as_chunks_mut::<4>().0.iter_mut() {
            px.swap(0, 2);
        }
        v
    }
}

/// Blur only the alpha channel (the shadow is pure black so colour needs no blur).
fn box_blur_alpha(pm: &mut Pixmap, r: usize) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut a: Vec<f32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3] as f32)
        .collect();
    let mut tmp = vec![0f32; a.len()];
    let norm = (2 * r + 1) as f32;
    for y in 0..h {
        let mut acc = 0.0;
        for x in 0..=r.min(w - 1) {
            acc += a[y * w + x];
        }
        for x in 0..w {
            tmp[y * w + x] = acc / norm;
            let add = x + r + 1;
            if add < w {
                acc += a[y * w + add];
            }
            if x >= r {
                acc -= a[y * w + x - r];
            }
        }
    }
    for x in 0..w {
        let mut acc = 0.0;
        for y in 0..=r.min(h - 1) {
            acc += tmp[y * w + x];
        }
        for y in 0..h {
            a[y * w + x] = acc / norm;
            let add = y + r + 1;
            if add < h {
                acc += tmp[add * w + x];
            }
            if y >= r {
                acc -= tmp[(y - r) * w + x];
            }
        }
    }
    for (i, p) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        p[3] = a[i].round() as u8;
    }
}
