//! Coordinate conversion. This is the likeliest source of misclicks, so every conversion
//! into global points goes through here and is tested.
//!
//! | Source                | Space                                  |
//! |-----------------------|----------------------------------------|
//! | Gemini computer use   | normalized grid, divide by 1000        |
//! | Image pixels          | pixels of the image we produced        |
//! | AX, CGEvent           | global points, top-left origin         |
//! | AppKit (NSWindow etc) | global points, bottom-left origin      |

use crate::geometry::{DisplayInfo, ScreenPoint, ScreenRect};

/// Gemini's normalized grid. The docs say 0–999 in the action tables and 0–1000 in the
/// helpers; their sample code divides by 1000, so we do too and clamp the result.
pub const GEMINI_GRID: f64 = 1000.0;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CoordError {
    #[error("coordinate is not finite: ({0}, {1})")]
    NotFinite(f64, f64),
    #[error("target region is empty")]
    EmptyRegion,
    #[error("image size is zero")]
    EmptyImage,
}

fn check_finite(x: f64, y: f64) -> Result<(), CoordError> {
    if x.is_finite() && y.is_finite() {
        Ok(())
    } else {
        Err(CoordError::NotFinite(x, y))
    }
}

/// Convert a Gemini normalized coordinate to global points.
///
/// `region` is the area the screenshot showed, in global points: a display's bounds for a
/// full-display shot, or a window's frame for a window shot. The result is clamped to it.
pub fn from_gemini(x: f64, y: f64, region: ScreenRect) -> Result<ScreenPoint, CoordError> {
    check_finite(x, y)?;
    if region.is_empty() {
        return Err(CoordError::EmptyRegion);
    }
    let p = ScreenPoint::new(
        region.x + (x / GEMINI_GRID) * region.width,
        region.y + (y / GEMINI_GRID) * region.height,
    );
    Ok(region.clamp(p))
}

/// Inverse of [`from_gemini`]: global points to the normalized grid, for fixtures and tests.
pub fn to_gemini(p: ScreenPoint, region: ScreenRect) -> Result<(f64, f64), CoordError> {
    check_finite(p.x, p.y)?;
    if region.is_empty() {
        return Err(CoordError::EmptyRegion);
    }
    Ok((
        (p.x - region.x) / region.width * GEMINI_GRID,
        (p.y - region.y) / region.height * GEMINI_GRID,
    ))
}

/// Convert a pixel coordinate in an image we produced to global points.
///
/// `image_size` is the size of the image as sent (after any downscale); `region` is the area
/// it shows in global points. Works for any scale factor and any downscale.
pub fn from_image_pixels(
    x: f64,
    y: f64,
    image_size: (u32, u32),
    region: ScreenRect,
) -> Result<ScreenPoint, CoordError> {
    check_finite(x, y)?;
    if image_size.0 == 0 || image_size.1 == 0 {
        return Err(CoordError::EmptyImage);
    }
    if region.is_empty() {
        return Err(CoordError::EmptyRegion);
    }
    let p = ScreenPoint::new(
        region.x + x / f64::from(image_size.0) * region.width,
        region.y + y / f64::from(image_size.1) * region.height,
    );
    Ok(region.clamp(p))
}

/// AppKit uses a bottom-left origin anchored to the primary display. Flip Y using the
/// primary display's height (in points). The same function converts back.
pub fn flip_y(p: ScreenPoint, primary_height: f64) -> ScreenPoint {
    ScreenPoint::new(p.x, primary_height - p.y)
}

/// Convert an AppKit rect (bottom-left origin, `y` is the rect's bottom edge) to a
/// top-left-origin rect.
pub fn appkit_rect_to_global(r: ScreenRect, primary_height: f64) -> ScreenRect {
    ScreenRect::new(r.x, primary_height - r.y - r.height, r.width, r.height)
}

/// The display that contains `p`, if any.
pub fn display_at(p: ScreenPoint, displays: &[DisplayInfo]) -> Option<&DisplayInfo> {
    displays.iter().find(|d| d.bounds.contains(p))
}

/// Global point to a pixel in a specific display's native framebuffer.
pub fn point_to_display_pixel(p: ScreenPoint, display: &DisplayInfo) -> (f64, f64) {
    let s = display.scale();
    ((p.x - display.bounds.x) * s, (p.y - display.bounds.y) * s)
}

/// Downscale `(w, h)` so the long edge is at most `max_long_edge` and the area at most
/// `max_pixels`, keeping the aspect ratio. Never upscales.
pub fn fit_image(w: u32, h: u32, max_long_edge: u32, max_pixels: u64) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (w, h);
    }
    let (wf, hf) = (f64::from(w), f64::from(h));
    let by_edge = f64::from(max_long_edge) / wf.max(hf);
    let by_area = (max_pixels as f64 / (wf * hf)).sqrt();
    let s = by_edge.min(by_area).min(1.0);
    let nw = ((wf * s).floor() as u32).max(1);
    let nh = ((hf * s).floor() as u32).max(1);
    (nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-6;

    fn approx(a: ScreenPoint, x: f64, y: f64) {
        assert!(
            (a.x - x).abs() < EPS && (a.y - y).abs() < EPS,
            "got ({}, {}), want ({x}, {y})",
            a.x,
            a.y
        );
    }

    /// A 1x primary display, 1920x1080 points.
    fn primary_1x() -> DisplayInfo {
        DisplayInfo {
            id: 1,
            bounds: ScreenRect::new(0.0, 0.0, 1920.0, 1080.0),
            pixel_width: 1920,
            pixel_height: 1080,
            is_primary: true,
        }
    }

    /// A 2x primary display: 1512x982 points, 3024x1964 pixels (14" MacBook Pro).
    fn primary_2x() -> DisplayInfo {
        DisplayInfo {
            id: 2,
            bounds: ScreenRect::new(0.0, 0.0, 1512.0, 982.0),
            pixel_width: 3024,
            pixel_height: 1964,
            is_primary: true,
        }
    }

    /// A 1x secondary display left of and above the primary: negative coordinates.
    fn left_above() -> DisplayInfo {
        DisplayInfo {
            id: 3,
            bounds: ScreenRect::new(-2560.0, -1440.0, 2560.0, 1440.0),
            pixel_width: 2560,
            pixel_height: 1440,
            is_primary: false,
        }
    }

    #[test]
    fn gemini_corners_and_center_1x() {
        let r = primary_1x().bounds;
        approx(from_gemini(0.0, 0.0, r).unwrap(), 0.0, 0.0);
        approx(from_gemini(500.0, 500.0, r).unwrap(), 960.0, 540.0);
        // 999 is the documented maximum: lands inside the display.
        let p = from_gemini(999.0, 999.0, r).unwrap();
        approx(p, 1918.08, 1078.92);
        assert!(r.contains(p));
        // 1000 is clamped to stay on the display.
        assert!(r.contains(from_gemini(1000.0, 1000.0, r).unwrap()));
    }

    #[test]
    fn gemini_is_independent_of_scale() {
        // Same normalized point gives the same *point* on 2x; pixels never enter into it.
        let r = primary_2x().bounds;
        approx(from_gemini(500.0, 500.0, r).unwrap(), 756.0, 491.0);
    }

    #[test]
    fn gemini_on_negative_secondary() {
        let r = left_above().bounds;
        approx(from_gemini(0.0, 0.0, r).unwrap(), -2560.0, -1440.0);
        approx(from_gemini(500.0, 500.0, r).unwrap(), -1280.0, -720.0);
        let p = from_gemini(999.0, 999.0, r).unwrap();
        assert!(p.x < 0.0 && p.y < 0.0, "must stay on the secondary display");
        assert!(r.contains(p));
    }

    #[test]
    fn gemini_window_region() {
        // A window at (100, 50) of 800x600 points on a 2x display.
        let r = ScreenRect::new(100.0, 50.0, 800.0, 600.0);
        approx(from_gemini(250.0, 500.0, r).unwrap(), 300.0, 350.0);
    }

    #[test]
    fn gemini_clamps_out_of_range() {
        let r = primary_1x().bounds;
        approx(from_gemini(-50.0, -50.0, r).unwrap(), 0.0, 0.0);
        assert!(r.contains(from_gemini(5000.0, 5000.0, r).unwrap()));
    }

    #[test]
    fn gemini_rejects_bad_input() {
        let r = primary_1x().bounds;
        assert!(from_gemini(f64::NAN, 0.0, r).is_err());
        assert!(from_gemini(0.0, f64::INFINITY, r).is_err());
        assert_eq!(
            from_gemini(1.0, 1.0, ScreenRect::new(0.0, 0.0, 0.0, 10.0)),
            Err(CoordError::EmptyRegion)
        );
    }

    #[test]
    fn gemini_round_trip() {
        for d in [primary_1x(), primary_2x(), left_above()] {
            let p = ScreenPoint::new(d.bounds.x + 123.0, d.bounds.y + 45.0);
            let (gx, gy) = to_gemini(p, d.bounds).unwrap();
            approx(from_gemini(gx, gy, d.bounds).unwrap(), p.x, p.y);
        }
    }

    #[test]
    fn image_pixels_full_res_2x() {
        // A full-resolution 2x screenshot: pixel (3024/2, 1964/2) is the display center.
        let d = primary_2x();
        let p = from_image_pixels(1512.0, 982.0, (3024, 1964), d.bounds).unwrap();
        approx(p, 756.0, 491.0);
    }

    #[test]
    fn image_pixels_downscaled() {
        // 2x display downscaled to 1280 wide: one image pixel is 1512/1280 points.
        let d = primary_2x();
        let (w, h) = fit_image(3024, 1964, 1280, u64::MAX);
        assert_eq!((w, h), (1280, 831));
        let p = from_image_pixels(640.0, 415.5, (w, h), d.bounds).unwrap();
        approx(p, 756.0, 491.0);
    }

    #[test]
    fn image_pixels_negative_display() {
        let d = left_above();
        let p = from_image_pixels(0.0, 0.0, (2560, 1440), d.bounds).unwrap();
        approx(p, -2560.0, -1440.0);
        let p = from_image_pixels(2560.0, 1440.0, (2560, 1440), d.bounds).unwrap();
        assert!(d.bounds.contains(p));
    }

    #[test]
    fn image_pixels_rejects_empty_image() {
        assert_eq!(
            from_image_pixels(1.0, 1.0, (0, 10), primary_1x().bounds),
            Err(CoordError::EmptyImage)
        );
    }

    #[test]
    fn appkit_flip() {
        // Primary 1080 high. AppKit (10, 1070) is 10 points below the top edge.
        approx(flip_y(ScreenPoint::new(10.0, 1070.0), 1080.0), 10.0, 10.0);
        // A display above the primary has AppKit y > primary height, global y < 0.
        approx(
            flip_y(ScreenPoint::new(-100.0, 1080.0 + 1440.0), 1080.0),
            -100.0,
            -1440.0,
        );
        // Flip is its own inverse.
        let p = ScreenPoint::new(3.0, 4.0);
        approx(flip_y(flip_y(p, 900.0), 900.0), 3.0, 4.0);
    }

    #[test]
    fn appkit_rect() {
        // A 200x100 window whose bottom-left in AppKit is (50, 880) on a 1080-high primary:
        // its top edge is at 980 (AppKit), i.e. 100 points from the top in global space.
        let r = appkit_rect_to_global(ScreenRect::new(50.0, 880.0, 200.0, 100.0), 1080.0);
        assert_eq!(r, ScreenRect::new(50.0, 100.0, 200.0, 100.0));
    }

    #[test]
    fn display_lookup_multi_monitor() {
        let ds = [primary_1x(), left_above()];
        assert_eq!(display_at(ScreenPoint::new(10.0, 10.0), &ds).unwrap().id, 1);
        assert_eq!(
            display_at(ScreenPoint::new(-10.0, -10.0), &ds).unwrap().id,
            3
        );
        // Shared edge belongs to exactly one display.
        assert_eq!(display_at(ScreenPoint::new(0.0, 0.0), &ds).unwrap().id, 1);
        // Gap: left of the primary but below the secondary.
        assert!(display_at(ScreenPoint::new(-10.0, 10.0), &ds).is_none());
    }

    #[test]
    fn point_to_pixel() {
        let d = primary_2x();
        assert_eq!(
            point_to_display_pixel(ScreenPoint::new(756.0, 491.0), &d),
            (1512.0, 982.0)
        );
        let d = left_above();
        assert_eq!(
            point_to_display_pixel(ScreenPoint::new(-2560.0, -1440.0), &d),
            (0.0, 0.0)
        );
    }

    #[test]
    fn scale_factor() {
        assert_eq!(primary_1x().scale(), 1.0);
        assert_eq!(primary_2x().scale(), 2.0);
    }

    #[test]
    fn fit_image_limits() {
        // Never upscale.
        assert_eq!(fit_image(800, 600, 2576, 3_750_000), (800, 600));
        // Long-edge limit.
        assert_eq!(fit_image(5120, 2880, 2560, u64::MAX), (2560, 1440));
        // Area limit wins when tighter.
        let (w, h) = fit_image(3024, 1964, 4000, 1_000_000);
        assert!(u64::from(w) * u64::from(h) <= 1_000_000);
        assert!((f64::from(w) / f64::from(h) - 3024.0 / 1964.0).abs() < 0.01);
    }

    #[test]
    fn rect_intersection() {
        let a = ScreenRect::new(0.0, 0.0, 100.0, 100.0);
        let b = ScreenRect::new(50.0, -20.0, 100.0, 100.0);
        assert_eq!(
            a.intersection(&b),
            Some(ScreenRect::new(50.0, 0.0, 50.0, 80.0))
        );
        assert_eq!(
            a.intersection(&ScreenRect::new(200.0, 0.0, 10.0, 10.0)),
            None
        );
    }
}
