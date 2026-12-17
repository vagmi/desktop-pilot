//! Mouse and keyboard backends built on CGEvent.
//!
//! - [`Backend::Global`]: `CGEventPost` to the HID tap. Moves the real cursor and goes to
//!   whatever is under it. Works with canvas apps and games.
//! - [`Backend::Pid`]: `CGEventPostToPid`. Background input that leaves the cursor alone.
//!   Many native apps accept it; Chromium drops these clicks.
//!
//! - [`Backend::Private`]: background clicks using private SkyLight calls (the `private-input`
//!   cargo feature, off by default). See [`Recipe`].
//!
//! AX actions (the preferred backend) live in `pilot-ax`.
//!
//! Every event is tagged with [`pilot_core::SYNTHETIC_EVENT_TAG`] in its user-data field.
//!
//! Threading: CGEvent creation and posting are thread-safe and don't need the main thread.
//! Every CGEvent call needs the Accessibility permission, or events are silently dropped.

#[cfg(feature = "private-input")]
pub mod skylight;
pub mod windows;

use std::thread::sleep;
use std::time::Duration;

use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType,
    CGMouseButton, CGScrollEventUnit,
};
use pilot_core::{Button, SYNTHETIC_EVENT_TAG, ScreenPoint};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Foreground: moves the real cursor.
    Global,
    /// Background: post to one process without moving the cursor (public API).
    Pid(i32),
    /// Background, with private calls: needs the `private-input` feature.
    Private(i32, Recipe),
}

/// How a background pointer event is built and posted. Each step adds one private call,
/// so tests show which one AppKit (or Chromium) needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipe {
    /// `CGEventPostToPid` plus `CGEventSetWindowLocation` (window-local point).
    WindowLocation,
    /// `SLEventPostToPid` plus the window-local point.
    SkyLight,
}

impl Backend {
    fn pid(self) -> Option<i32> {
        match self {
            Backend::Global => None,
            Backend::Pid(p) | Backend::Private(p, _) => Some(p),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("could not create a CGEvent source")]
    NoSource,
    #[error("could not create a CGEvent")]
    NoEvent,
    #[error("click count must be 1 to 3")]
    BadCount,
    #[error("process {0} has no on-screen window at that point")]
    NoWindow(i32),
    #[error("private input needs the `private-input` cargo feature")]
    PrivateDisabled,
    #[error("{0}")]
    Private(String),
}

/// Delay between the down and up of a click, and between clicks. Some apps ignore events
/// that arrive with no gap.
const STEP: Duration = Duration::from_millis(12);
/// Mouse-down to mouse-up hold.
const HOLD: Duration = Duration::from_millis(28);

// CGEventField numbers used for background routing. 40 and 51 have no public constant.
const FIELD_CLICK_STATE: u32 = 1;
const FIELD_TARGET_PID: u32 = 40;
const FIELD_WINDOW_NUMBER: u32 = 51;
const FIELD_WINDOW_UNDER_POINTER: u32 = 91;
const FIELD_WINDOW_UNDER_POINTER_CAN_HANDLE: u32 = 92;

fn source() -> Result<CFRetained<CGEventSource>, InputError> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok_or(InputError::NoSource)
}

fn tag(ev: &CGEvent) {
    CGEvent::set_integer_value_field(
        Some(ev),
        CGEventField::EventSourceUserData,
        SYNTHETIC_EVENT_TAG,
    );
}

fn post(ev: &CGEvent, backend: Backend) {
    tag(ev);
    match backend {
        Backend::Global => CGEvent::post(CGEventTapLocation::HIDEventTap, Some(ev)),
        Backend::Pid(pid) | Backend::Private(pid, Recipe::WindowLocation) => {
            CGEvent::post_to_pid(pid, Some(ev))
        }
        Backend::Private(_pid, Recipe::SkyLight) => {
            #[cfg(feature = "private-input")]
            if skylight::post_to_pid(_pid, ev).is_err() {
                // Checked up front in `click`; fall back rather than drop the event.
                CGEvent::post_to_pid(_pid, Some(ev));
            }
        }
    }
}

/// Fail early, before any event is posted, if a private recipe can't run here.
fn check_private(backend: Backend) -> Result<(), InputError> {
    let Backend::Private(_, _recipe) = backend else {
        return Ok(());
    };
    #[cfg(not(feature = "private-input"))]
    return Err(InputError::PrivateDisabled);
    #[cfg(feature = "private-input")]
    {
        let a = skylight::availability();
        if !a.set_window_location {
            return Err(InputError::Private(
                "CGEventSetWindowLocation is not available".into(),
            ));
        }
        if _recipe == Recipe::SkyLight && !a.post_to_pid {
            return Err(InputError::Private(
                "SLEventPostToPid is not available".into(),
            ));
        }
        Ok(())
    }
}

fn cg(p: ScreenPoint) -> CGPoint {
    CGPoint::new(p.x, p.y)
}

fn button_events(b: Button) -> (CGEventType, CGEventType, CGMouseButton) {
    match b {
        Button::Left => (
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGMouseButton::Left,
        ),
        Button::Right => (
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGMouseButton::Right,
        ),
        Button::Middle => (
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGMouseButton::Center,
        ),
    }
}

fn mouse(
    src: &CGEventSource,
    ty: CGEventType,
    at: ScreenPoint,
    button: CGMouseButton,
) -> Result<CFRetained<CGEvent>, InputError> {
    CGEvent::new_mouse_event(Some(src), ty, cg(at), button).ok_or(InputError::NoEvent)
}

/// Move the real cursor. Only meaningful for [`Backend::Global`].
pub fn move_to(at: ScreenPoint) -> Result<(), InputError> {
    let src = source()?;
    let ev = mouse(&src, CGEventType::MouseMoved, at, CGMouseButton::Left)?;
    post(&ev, Backend::Global);
    Ok(())
}

/// Click at a global point (points, top-left origin). `count` 2 is a double click.
pub fn click(
    at: ScreenPoint,
    button: Button,
    count: u8,
    backend: Backend,
) -> Result<(), InputError> {
    if !(1..=3).contains(&count) {
        return Err(InputError::BadCount);
    }
    check_private(backend)?;
    let src = source()?;
    let (down_ty, up_ty, cg_button) = button_events(button);

    // A background event carries no window, so AppKit can't route it. Stamp the fields
    // the window server would set for a real click. Field numbers and the primer move
    // follow cua-driver (MIT, github.com/trycua/cua, libs/cua-driver/.../input/mouse.rs).
    let window = match backend.pid() {
        Some(pid) => Some(windows::window_of_pid_at(pid, at).ok_or(InputError::NoWindow(pid))?),
        None => None,
    };
    let stamp = |ev: &CGEvent, click_state: i64| {
        let (Some(pid), Some(w)) = (backend.pid(), &window) else {
            return;
        };
        let id = i64::from(w.id);
        let set = |f: u32, v: i64| set_field(ev, backend, f, v);
        set(FIELD_CLICK_STATE, click_state);
        set(FIELD_TARGET_PID, i64::from(pid));
        set(FIELD_WINDOW_NUMBER, id);
        set(FIELD_WINDOW_UNDER_POINTER, id);
        set(FIELD_WINDOW_UNDER_POINTER_CAN_HANDLE, id);
        if let Backend::Private(..) = backend {
            // The point inside the window, from its top-left corner, in points.
            #[cfg(feature = "private-input")]
            let _ = skylight::set_window_location(ev, at.x - w.bounds.x, at.y - w.bounds.y);
        }
    };

    // Move first. For Global it moves the real cursor; for Pid it primes the window's
    // cursor-tracking state, without which AppKit ignores the synthetic mouse-down.
    let mv = mouse(&src, CGEventType::MouseMoved, at, cg_button)?;
    stamp(&mv, 0);
    post(&mv, backend);
    sleep(STEP);

    for i in 1..=i64::from(count) {
        let down = mouse(&src, down_ty, at, cg_button)?;
        let up = mouse(&src, up_ty, at, cg_button)?;
        // The click state is what makes the second pair a double click.
        CGEvent::set_integer_value_field(Some(&down), CGEventField::MouseEventClickState, i);
        CGEvent::set_integer_value_field(Some(&up), CGEventField::MouseEventClickState, i);
        stamp(&down, i);
        stamp(&up, i);
        post(&down, backend);
        // NSButton's mouse-down runs a tracking loop that polls for the up; too short a
        // gap can race its first poll and drop the click.
        sleep(HOLD);
        post(&up, backend);
        sleep(STEP);
    }
    Ok(())
}

/// Drag with the left button from `from` to `to` (global points), in `steps` moves.
///
/// Background backends stamp each event with the window found at `from`, so the whole
/// gesture goes to that window even if the pointer path leaves it.
pub fn drag(
    from: ScreenPoint,
    to: ScreenPoint,
    steps: u32,
    backend: Backend,
) -> Result<(), InputError> {
    check_private(backend)?;
    let src = source()?;
    let window = match backend.pid() {
        Some(pid) => Some(windows::window_of_pid_at(pid, from).ok_or(InputError::NoWindow(pid))?),
        None => None,
    };
    let stamp = |ev: &CGEvent, at: ScreenPoint, click_state: i64| {
        let (Some(pid), Some(w)) = (backend.pid(), &window) else {
            return;
        };
        let id = i64::from(w.id);
        let set = |f: u32, v: i64| set_field(ev, backend, f, v);
        set(FIELD_CLICK_STATE, click_state);
        set(FIELD_TARGET_PID, i64::from(pid));
        set(FIELD_WINDOW_NUMBER, id);
        set(FIELD_WINDOW_UNDER_POINTER, id);
        set(FIELD_WINDOW_UNDER_POINTER_CAN_HANDLE, id);
        if let Backend::Private(..) = backend {
            #[cfg(feature = "private-input")]
            let _ = skylight::set_window_location(ev, at.x - w.bounds.x, at.y - w.bounds.y);
        }
        let _ = at;
    };
    let send = |ty: CGEventType, at: ScreenPoint, click_state: i64| -> Result<(), InputError> {
        let ev = mouse(&src, ty, at, CGMouseButton::Left)?;
        if click_state > 0 {
            CGEvent::set_integer_value_field(
                Some(&ev),
                CGEventField::MouseEventClickState,
                click_state,
            );
        }
        stamp(&ev, at, click_state);
        post(&ev, backend);
        Ok(())
    };

    send(CGEventType::MouseMoved, from, 0)?;
    sleep(STEP);
    send(CGEventType::LeftMouseDown, from, 1)?;
    sleep(HOLD);
    let steps = steps.max(1);
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let p = ScreenPoint::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        send(CGEventType::LeftMouseDragged, p, 1)?;
        sleep(STEP);
    }
    send(CGEventType::LeftMouseUp, to, 1)?;
    sleep(STEP);
    Ok(())
}

fn set_field(ev: &CGEvent, _backend: Backend, field: u32, value: i64) {
    #[cfg(feature = "private-input")]
    if let Backend::Private(..) = _backend {
        return skylight::set_int_field(ev, field, value);
    }
    CGEvent::set_integer_value_field(Some(ev), CGEventField(field), value);
}

/// Type text as Unicode keyboard events, independent of the keyboard layout.
///
/// Goes to the focused element of the target (the frontmost app for `Global`).
pub fn type_text(text: &str, backend: Backend) -> Result<(), InputError> {
    // CGEventKeyboardSetUnicodeString accepts at most 20 UTF-16 units per event.
    const CHUNK: usize = 20;
    let src = source()?;
    let units: Vec<u16> = text.encode_utf16().collect();
    // Split on char boundaries so a surrogate pair is never cut in half.
    let mut start = 0;
    while start < units.len() {
        let mut end = (start + CHUNK).min(units.len());
        if end < units.len() && (0xDC00..=0xDFFF).contains(&units[end]) {
            end -= 1;
        }
        let chunk = &units[start..end];
        for key_down in [true, false] {
            let ev =
                CGEvent::new_keyboard_event(Some(&src), 0, key_down).ok_or(InputError::NoEvent)?;
            // SAFETY: `chunk` is a live slice of `chunk.len()` UTF-16 units; the callee
            // copies the string before returning.
            unsafe {
                CGEvent::keyboard_set_unicode_string(Some(&ev), chunk.len() as _, chunk.as_ptr());
            }
            post(&ev, backend);
        }
        sleep(STEP);
        start = end;
    }
    Ok(())
}

/// Scroll by `dx`, `dy` pixels at a point. Positive `dy` scrolls content up (wheel away).
pub fn scroll(at: ScreenPoint, dx: i32, dy: i32, backend: Backend) -> Result<(), InputError> {
    let src = source()?;
    if backend == Backend::Global {
        move_to(at)?;
        sleep(STEP);
    }
    let ev = CGEvent::new_scroll_wheel_event2(Some(&src), CGScrollEventUnit::Pixel, 2, dy, dx, 0)
        .ok_or(InputError::NoEvent)?;
    CGEvent::set_location(Some(&ev), cg(at));
    post(&ev, backend);
    Ok(())
}

/// Current cursor position in global points.
pub fn cursor_position() -> Option<ScreenPoint> {
    let ev = CGEvent::new(None)?;
    let p = CGEvent::location(Some(&ev));
    Some(ScreenPoint::new(p.x, p.y))
}
