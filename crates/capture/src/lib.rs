//! Screen capture and display geometry.
//!
//! M0 has one-shot screenshots of a display or of a single window via
//! `SCScreenshotManager` (macOS 14+). The `SCStream`
//! latest-frame store comes when the agent loop needs it.
//!
//! Display sizes come from CoreGraphics, not `SCDisplay`: `SCDisplay.width/height` are in
//! points, while the crate's docs call them pixels. CoreGraphics is unambiguous.

use std::path::Path;
use std::time::SystemTime;

use objc2_core_graphics::{
    CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError, CGGetActiveDisplayList,
    CGMainDisplayID, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use pilot_core::{DisplayInfo, ScreenRect, coords};
use screencapturekit::prelude::*;
use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContentInfo;
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("screen recording permission not granted")]
    NoPermission,
    #[error("display {0} not found")]
    NoDisplay(u32),
    #[error("window {0} not found or not capturable")]
    NoWindow(u32),
    #[error("CoreGraphics error {0}")]
    Cg(i32),
    #[error("ScreenCaptureKit: {0}")]
    Sck(String),
    #[error("PNG encoding: {0}")]
    Png(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Whether we may capture the screen. Does not prompt.
pub fn has_permission() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Ask for the permission. macOS may not show a prompt (it shows one at most once, and a
/// developer reported it missing on macOS 27.3 beta 2), so the UI must also give manual steps.
pub fn request_permission() -> bool {
    CGRequestScreenCaptureAccess()
}

/// All active displays, in global points with a top-left origin.
pub fn displays() -> Result<Vec<DisplayInfo>, CaptureError> {
    const MAX: usize = 16;
    let mut ids = [0u32; MAX];
    let mut count = 0u32;
    // SAFETY: `ids` has room for MAX entries and `count` is a valid out-pointer.
    let err = unsafe { CGGetActiveDisplayList(MAX as u32, ids.as_mut_ptr(), &mut count) };
    if err != CGError::Success {
        return Err(CaptureError::Cg(err.0));
    }
    let main = CGMainDisplayID();
    Ok(ids[..count as usize]
        .iter()
        .map(|&id| {
            let b = CGDisplayBounds(id);
            let mode = CGDisplayCopyDisplayMode(id);
            let (pw, ph) = match mode.as_deref() {
                Some(m) => (
                    CGDisplayMode::pixel_width(Some(m)),
                    CGDisplayMode::pixel_height(Some(m)),
                ),
                None => (b.size.width as usize, b.size.height as usize),
            };
            DisplayInfo {
                id,
                bounds: ScreenRect::new(b.origin.x, b.origin.y, b.size.width, b.size.height),
                pixel_width: pw as u32,
                pixel_height: ph as u32,
                is_primary: id == main,
            }
        })
        .collect())
}

/// Metadata stored with every frame.
#[derive(Debug, Clone, Serialize)]
pub struct FrameInfo {
    pub display: DisplayInfo,
    /// Size of the image we produced (after any downscale).
    pub image_width: u32,
    pub image_height: u32,
    /// The area the image shows, in global points.
    pub region: ScreenRect,
    pub captured_at_ms: u128,
    pub elapsed_ms: f64,
}

pub struct Frame {
    pub info: FrameInfo,
    /// Tightly packed RGBA, `image_width * image_height * 4` bytes.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct ShotOptions {
    /// Display to capture; the primary display if `None`.
    pub display_id: Option<u32>,
    /// Capture this window alone (CGWindowID) instead of a display. Works when other
    /// windows cover it: ScreenCaptureKit composites the window by itself.
    pub window_id: Option<u32>,
    /// Downscale so the long edge is at most this many pixels.
    pub max_long_edge: Option<u32>,
    /// Windows to leave out, by CGWindowID (our own windows, blacked-out windows).
    pub exclude_window_ids: Vec<u32>,
    pub show_cursor: bool,
}

/// Capture one display, or one window if `window_id` is set. ScreenCaptureKit does the
/// downscale for us.
pub fn screenshot(opts: &ShotOptions) -> Result<Frame, CaptureError> {
    if !has_permission() {
        return Err(CaptureError::NoPermission);
    }
    if let Some(id) = opts.window_id {
        return window_shot(id, opts);
    }
    let start = std::time::Instant::now();
    let infos = displays()?;
    let info = match opts.display_id {
        Some(id) => infos.iter().find(|d| d.id == id),
        None => infos.iter().find(|d| d.is_primary),
    }
    .cloned()
    .ok_or(CaptureError::NoDisplay(opts.display_id.unwrap_or(0)))?;

    let sck = |e: SCError| CaptureError::Sck(e.to_string());
    let content = SCShareableContent::get().map_err(sck)?;
    let display = content
        .displays()
        .into_iter()
        .find(|d| d.display_id() == info.id)
        .ok_or(CaptureError::NoDisplay(info.id))?;
    let windows = content.windows();
    let excluded: Vec<&SCWindow> = windows
        .iter()
        .filter(|w| opts.exclude_window_ids.contains(&w.window_id()))
        .collect();
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&excluded)
        .build()
        .map_err(sck)?;

    let (w, h) = match opts.max_long_edge {
        Some(edge) => coords::fit_image(info.pixel_width, info.pixel_height, edge, u64::MAX),
        None => (info.pixel_width, info.pixel_height),
    };
    let config = SCStreamConfiguration::new()
        .with_width(w)
        .with_height(h)
        .with_shows_cursor(opts.show_cursor);
    let image = SCScreenshotManager::capture_image(&filter, &config).map_err(sck)?;
    let rgba = image.rgba_data().map_err(sck)?;

    let captured_at_ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    Ok(Frame {
        info: FrameInfo {
            region: info.bounds,
            display: info,
            image_width: image.width() as u32,
            image_height: image.height() as u32,
            captured_at_ms,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        rgba,
    })
}

fn window_shot(window_id: u32, opts: &ShotOptions) -> Result<Frame, CaptureError> {
    let start = std::time::Instant::now();
    let sck = |e: SCError| CaptureError::Sck(e.to_string());
    let content = SCShareableContent::get().map_err(sck)?;
    let window = content
        .windows()
        .into_iter()
        .find(|w| w.window_id() == window_id)
        .ok_or(CaptureError::NoWindow(window_id))?;
    // SCWindow.frame is in global points with a top-left origin, like CGWindowBounds.
    let f = window.frame();
    let region = ScreenRect::new(f.origin.x, f.origin.y, f.size.width, f.size.height);
    if region.is_empty() {
        return Err(CaptureError::NoWindow(window_id));
    }
    let filter = SCContentFilter::create()
        .with_window(&window)
        .build()
        .map_err(sck)?;

    // The window's display gives the scale; ScreenCaptureKit's own info wins if present.
    let infos = displays()?;
    let display = coords::display_at(region.center(), &infos)
        .or_else(|| infos.iter().find(|d| d.is_primary))
        .cloned()
        .ok_or(CaptureError::NoDisplay(0))?;
    let (pw, ph) = SCShareableContentInfo::for_filter(&filter)
        .map(|i| i.pixel_size())
        .filter(|&(w, h)| w > 0 && h > 0)
        .unwrap_or((
            (region.width * display.scale()).round() as u32,
            (region.height * display.scale()).round() as u32,
        ));
    let (w, h) = match opts.max_long_edge {
        Some(edge) => coords::fit_image(pw, ph, edge, u64::MAX),
        None => (pw, ph),
    };
    let config = SCStreamConfiguration::new()
        .with_width(w)
        .with_height(h)
        .with_shows_cursor(opts.show_cursor);
    let image = SCScreenshotManager::capture_image(&filter, &config).map_err(sck)?;
    let rgba = image.rgba_data().map_err(sck)?;
    let captured_at_ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    Ok(Frame {
        info: FrameInfo {
            region,
            display,
            image_width: image.width() as u32,
            image_height: image.height() as u32,
            captured_at_ms,
            elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        rgba,
    })
}

impl Frame {
    /// Pixel `(x, y)` as RGBA, if inside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.info.image_width || y >= self.info.image_height {
            return None;
        }
        let i = ((y * self.info.image_width + x) * 4) as usize;
        self.rgba.get(i..i + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }

    /// Centroid, in global points, of the pixels within `tolerance` of `rgb` (max channel
    /// difference), and how many matched. For tests of the capture-to-points chain.
    pub fn locate_color(
        &self,
        rgb: [u8; 3],
        tolerance: u8,
    ) -> Option<(pilot_core::ScreenPoint, usize)> {
        let (mut sx, mut sy, mut n) = (0f64, 0f64, 0usize);
        for y in 0..self.info.image_height {
            for x in 0..self.info.image_width {
                let p = self.pixel(x, y)?;
                if (0..3).all(|c| p[c].abs_diff(rgb[c]) <= tolerance) {
                    sx += f64::from(x) + 0.5;
                    sy += f64::from(y) + 0.5;
                    n += 1;
                }
            }
        }
        if n == 0 {
            return None;
        }
        let size = (self.info.image_width, self.info.image_height);
        coords::from_image_pixels(sx / n as f64, sy / n as f64, size, self.info.region)
            .ok()
            .map(|p| (p, n))
    }

    pub fn write_png(&self, path: &Path) -> Result<(), CaptureError> {
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut enc = png::Encoder::new(file, self.info.image_width, self.info.image_height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc
            .write_header()
            .map_err(|e| CaptureError::Png(e.to_string()))?;
        w.write_image_data(&self.rgba)
            .map_err(|e| CaptureError::Png(e.to_string()))?;
        Ok(())
    }
}
