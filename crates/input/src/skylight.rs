//! Private SkyLight / CoreGraphics calls for background pointer input.
//!
//! **Private API.** Compiled only with the `private-input` cargo feature, and each symbol is
//! looked up at runtime with `dlsym`. If a macOS update removes one, the call reports
//! [`SkyLightError::Missing`] and the caller falls back to another backend. Nothing here
//! is linked at build time.
//!
//! Which calls are needed, and the event field numbers, follow cua-driver (MIT,
//! github.com/trycua/cua, `libs/cua-driver/rust/crates/platform-macos/src/input/`).
//!
//! Threading: the functions are plain C calls with no thread affinity.

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use objc2_core_graphics::CGEvent;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SkyLightError {
    #[error("private symbol {0} is not available on this macOS")]
    Missing(&'static str),
}

/// `void CGEventSetWindowLocation(CGEventRef, CGPoint)`. On arm64 and x86_64 a CGPoint
/// passed by value travels in the same registers as two doubles.
type SetWindowLocationFn = unsafe extern "C" fn(*mut c_void, f64, f64);
/// `void SLEventPostToPid(pid_t, CGEventRef)`
type PostToPidFn = unsafe extern "C" fn(libc::pid_t, *mut c_void);
/// `void SLEventSetIntegerValueField(CGEventRef, uint32_t field, int64_t value)`
type SetIntFieldFn = unsafe extern "C" fn(*mut c_void, u32, i64);

struct Symbols {
    set_window_location: Option<SetWindowLocationFn>,
    post_to_pid: Option<PostToPidFn>,
    set_int_field: Option<SetIntFieldFn>,
}

fn symbols() -> &'static Symbols {
    static SYMS: OnceLock<Symbols> = OnceLock::new();
    SYMS.get_or_init(|| {
        const SKYLIGHT: &CStr = c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
        // SAFETY: dlopen with a valid C string. The handle is never closed: the
        // framework stays loaded for the life of the process, which keeps the function
        // pointers below valid.
        unsafe { libc::dlopen(SKYLIGHT.as_ptr(), libc::RTLD_LAZY | libc::RTLD_GLOBAL) };
        // SAFETY (all three): each name is matched to the C signature documented on its
        // type alias; a null result means the symbol is absent and maps to None.
        unsafe {
            Symbols {
                set_window_location: find(c"CGEventSetWindowLocation"),
                post_to_pid: find(c"SLEventPostToPid"),
                set_int_field: find(c"SLEventSetIntegerValueField"),
            }
        }
    })
}

/// # Safety
/// `T` must be the correct function-pointer type for the symbol `name`.
unsafe fn find<T: Copy>(name: &CStr) -> Option<T> {
    // SAFETY: valid C string; RTLD_DEFAULT searches every loaded image.
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if p.is_null() {
        return None;
    }
    debug_assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
    // SAFETY: the caller guarantees `T` is a function pointer of the right signature.
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

/// Which private calls resolved on this system.
#[derive(Debug, Clone, Copy)]
pub struct Availability {
    pub set_window_location: bool,
    pub post_to_pid: bool,
    pub set_int_field: bool,
}

pub fn availability() -> Availability {
    let s = symbols();
    Availability {
        set_window_location: s.set_window_location.is_some(),
        post_to_pid: s.post_to_pid.is_some(),
        set_int_field: s.set_int_field.is_some(),
    }
}

fn ptr(ev: &CGEvent) -> *mut c_void {
    (ev as *const CGEvent).cast_mut().cast()
}

/// Stamp the point the event lands at inside its window: points from the window's
/// top-left corner. AppKit hit-tests background events with this.
pub fn set_window_location(ev: &CGEvent, x: f64, y: f64) -> Result<(), SkyLightError> {
    let f = symbols()
        .set_window_location
        .ok_or(SkyLightError::Missing("CGEventSetWindowLocation"))?;
    // SAFETY: `ev` is a live CGEvent for the duration of the call.
    unsafe { f(ptr(ev), x, y) };
    Ok(())
}

/// Set a raw event field; falls back to the public setter when the private one is absent.
pub fn set_int_field(ev: &CGEvent, field: u32, value: i64) {
    match symbols().set_int_field {
        // SAFETY: `ev` is a live CGEvent.
        Some(f) => unsafe { f(ptr(ev), field, value) },
        None => CGEvent::set_integer_value_field(
            Some(ev),
            objc2_core_graphics::CGEventField(field),
            value,
        ),
    }
}

/// Post an event to one process through SkyLight's event path.
pub fn post_to_pid(pid: i32, ev: &CGEvent) -> Result<(), SkyLightError> {
    let f = symbols()
        .post_to_pid
        .ok_or(SkyLightError::Missing("SLEventPostToPid"))?;
    // SAFETY: `ev` is a live CGEvent; the callee copies what it needs before returning.
    unsafe { f(pid, ptr(ev)) };
    Ok(())
}
