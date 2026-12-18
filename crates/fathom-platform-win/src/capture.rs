// GDI capture adapted from lymvista/DeskDive acabc64, MIT, Copyright (c) 2026
// DeskDive contributors (src/desktop/win32/gdi.rs, `Dib`). Reduced to the
// capture path, ported to windows-sys 0.101.

use fathom_core::Bounds;
use std::{fs::File, io, io::BufWriter, path::Path, ptr::null_mut};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SRCCOPY, SelectObject,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMethod {
    Gdi,
}

/// Capture `b` (physical pixels, virtual-desktop coords) as RGBA. The caller
/// must hold a `PhysicalPixels` guard.
pub fn capture_bounds(b: Bounds, method: CaptureMethod) -> io::Result<(u32, u32, Vec<u8>)> {
    match method {
        CaptureMethod::Gdi => gdi(b),
    }
}

fn gdi(b: Bounds) -> io::Result<(u32, u32, Vec<u8>)> {
    let len = b
        .width
        .checked_mul(b.height)
        .and_then(|p| p.checked_mul(4))
        .filter(|&l| l > 0 && l <= i32::MAX as u32)
        .ok_or_else(|| io::Error::other("invalid capture size"))? as usize;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: b.width as i32,
            biHeight: -(b.height as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: every GDI object is local to this call and released by `Guard`.
    unsafe {
        let mut g = Guard {
            screen: GetDC(null_mut()),
            dc: null_mut(),
            bmp: null_mut(),
            prev: null_mut(),
        };
        if g.screen.is_null() {
            return Err(io::Error::last_os_error());
        }
        g.dc = CreateCompatibleDC(g.screen);
        if g.dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut bits = null_mut();
        g.bmp = CreateDIBSection(g.screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if g.bmp.is_null() || bits.is_null() {
            return Err(io::Error::last_os_error());
        }
        g.prev = SelectObject(g.dc, g.bmp);
        if BitBlt(
            g.dc,
            0,
            0,
            b.width as i32,
            b.height as i32,
            g.screen,
            b.x,
            b.y,
            SRCCOPY | CAPTUREBLT,
        ) == 0
            || GdiFlush() == 0
        {
            return Err(io::Error::last_os_error());
        }
        // GdiFlush guarantees the blit finished before CPU access; the DIB is
        // `len` bytes of tightly packed BGRA.
        let mut data = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        for px in data.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok((b.width, b.height, data))
    }
}

struct Guard {
    screen: HDC,
    dc: HDC,
    bmp: HBITMAP,
    prev: HGDIOBJ,
}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: releases exactly what `gdi` created, in reverse order.
        unsafe {
            if !self.prev.is_null() {
                SelectObject(self.dc, self.prev);
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.screen.is_null() {
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }
}

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> io::Result<()> {
    let mut enc = png::Encoder::new(BufWriter::new(File::create(path)?), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.set_filter(png::Filter::Sub);
    let mut wr = enc.write_header().map_err(io::Error::other)?;
    wr.write_image_data(rgba).map_err(io::Error::other)?;
    wr.finish().map_err(io::Error::other)
}
