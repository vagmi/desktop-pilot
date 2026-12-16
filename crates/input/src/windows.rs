//! On-screen windows from the window server, front to back.
//!
//! Background clicks need the target window's number: an event posted with
//! `CGEventPostToPid` carries no window, so AppKit can't route it to a view.

use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect,
};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGWindowBounds, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
};
use pilot_core::{ScreenPoint, ScreenRect};

#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub id: u32,
    pub pid: i32,
    pub layer: i32,
    /// Global points, top-left origin.
    pub bounds: ScreenRect,
}

/// On-screen windows, frontmost first. Needs no permission (titles would need Screen
/// Recording, and we don't read them).
pub fn on_screen_windows() -> Vec<WindowInfo> {
    let opts = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(opts, 0) else {
        return Vec::new();
    };
    // SAFETY: the window list is an array of CFDictionary; we view the elements as CFType
    // and check each with downcast_ref.
    let list: &CFArray<CFType> = unsafe { list.cast_unchecked() };
    list.iter().filter_map(|v| parse(&v)).collect()
}

fn parse(v: &CFRetained<CFType>) -> Option<WindowInfo> {
    let dict = v.downcast_ref::<CFDictionary>()?;
    // SAFETY: window info dictionaries have CFString keys and CF object values.
    let dict: &CFDictionary<CFString, CFType> = unsafe { dict.cast_unchecked() };
    // SAFETY: these are constant CFStrings exported by CoreGraphics.
    let (k_num, k_pid, k_layer, k_bounds) = unsafe {
        (
            kCGWindowNumber,
            kCGWindowOwnerPID,
            kCGWindowLayer,
            kCGWindowBounds,
        )
    };
    let num = |k: &CFString| dict.get(k)?.downcast_ref::<CFNumber>()?.as_i64();
    let bounds_dict = dict.get(k_bounds)?;
    let bounds_dict = bounds_dict.downcast_ref::<CFDictionary>()?;
    let mut r = CGRect::default();
    // SAFETY: `r` is a valid out-pointer; the dictionary is a CGRect representation.
    if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(bounds_dict), &mut r) } {
        return None;
    }
    Some(WindowInfo {
        id: num(k_num)? as u32,
        pid: num(k_pid)? as i32,
        layer: num(k_layer).unwrap_or(0) as i32,
        bounds: ScreenRect::new(r.origin.x, r.origin.y, r.size.width, r.size.height),
    })
}

/// The frontmost normal-layer window of `pid` that contains `p`.
pub fn window_of_pid_at(pid: i32, p: ScreenPoint) -> Option<WindowInfo> {
    on_screen_windows()
        .into_iter()
        .find(|w| w.pid == pid && w.layer == 0 && w.bounds.contains(p))
}

/// The frontmost window at `p`, any app. Tells us whether a global click would hit the
/// intended app or something on top of it.
pub fn window_at(p: ScreenPoint) -> Option<WindowInfo> {
    on_screen_windows()
        .into_iter()
        .find(|w| w.layer == 0 && w.bounds.contains(p))
}
