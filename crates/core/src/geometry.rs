//! Geometry in **global display points with a top-left origin**: the space used by
//! Quartz (CGEvent, CGDisplayBounds) and Accessibility. The primary display's top-left is
//! (0, 0); displays left of or above it have negative coordinates.

use serde::{Deserialize, Serialize};

/// A point in global display points, top-left origin. Never pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

impl ScreenPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// A rectangle in global display points, top-left origin.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ScreenRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }

    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }

    pub fn center(&self) -> ScreenPoint {
        ScreenPoint::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    /// Half-open on the far edges, so adjacent displays never both contain a point.
    pub fn contains(&self, p: ScreenPoint) -> bool {
        p.x >= self.x && p.x < self.max_x() && p.y >= self.y && p.y < self.max_y()
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// Clamp a point to lie inside the rectangle (within the last representable point).
    pub fn clamp(&self, p: ScreenPoint) -> ScreenPoint {
        // Stay strictly inside the far edges so the result still satisfies `contains`.
        let max_x = (self.max_x() - 1e-6).max(self.x);
        let max_y = (self.max_y() - 1e-6).max(self.y);
        ScreenPoint::new(p.x.clamp(self.x, max_x), p.y.clamp(self.y, max_y))
    }

    pub fn intersection(&self, other: &ScreenRect) -> Option<ScreenRect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());
        (x1 > x0 && y1 > y0).then(|| ScreenRect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// One display, as captured with each frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// CGDirectDisplayID.
    pub id: u32,
    /// Bounds in global points, top-left origin (CGDisplayBounds).
    pub bounds: ScreenRect,
    /// Native pixel size of the current display mode.
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub is_primary: bool,
}

impl DisplayInfo {
    /// Backing scale factor (pixels per point), e.g. 1.0 or 2.0.
    pub fn scale(&self) -> f64 {
        if self.bounds.width > 0.0 {
            f64::from(self.pixel_width) / self.bounds.width
        } else {
            1.0
        }
    }
}
