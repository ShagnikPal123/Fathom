//! ScreenCaptureKit screenshot of one display. Needs Screen Recording permission and
//! macOS 14+ (SCScreenshotManager). This is the verification / vision-fallback path,
//! not the main way to act (PLAN.md section 4).

use crate::types::*;
use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};

pub fn screenshot(display_id: Option<u32>) -> Result<Image> {
    let content =
        SCShareableContent::get().map_err(|e| Error::Os(format!("ScreenCaptureKit: {e}")))?;
    let displays = content.displays();
    let display = display_id
        .and_then(|id| displays.iter().find(|d| d.display_id() == id))
        .or_else(|| displays.first())
        .ok_or_else(|| Error::Os("no displays".into()))?;
    let filter = SCContentFilter::create()
        .with_display(display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| Error::Os(format!("filter: {e}")))?;
    let config = SCStreamConfiguration::new()
        .with_width(display.width())
        .with_height(display.height())
        .with_pixel_format(PixelFormat::BGRA);
    let img = SCScreenshotManager::capture_image(&filter, &config)
        .map_err(|e| Error::Os(format!("capture: {e}")))?;
    let bgra = img
        .bgra_data()
        .map_err(|e| Error::Os(format!("pixels: {e}")))?;
    Ok(Image {
        width: img.width() as u32,
        height: img.height() as u32,
        bgra,
    })
}
