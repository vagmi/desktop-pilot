//! Safe wrapper around `AXUIElement`.
//!
//! Ownership: every `AXUIElementCopy*` call returns a +1 reference, which we take over with
//! `CFRetained::from_raw`, so it is released on drop.
//!
//! Threading: AX calls are synchronous IPC to the target app and can block until the
//! messaging timeout (see [`crate::set_global_timeout`]). They are not tied to the main
//! thread, so the app runs them on a dedicated worker thread.

use std::ffi::c_void;
use std::ptr::{self, NonNull};

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFIndex, CFNumber, CFRange, CFRetained, CFString, CFType, CGPoint, CGSize,
};
use pilot_core::{ScreenPoint, ScreenRect};

use crate::AxError;

/// An accessibility element. Cheap to clone (a CF retain).
#[derive(Clone)]
pub struct Element(pub(crate) CFRetained<AXUIElement>);

impl std::fmt::Debug for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Element({:p})", &*self.0)
    }
}

/// A value read from an attribute, reduced to what we use.
#[derive(Debug, Clone, PartialEq)]
pub enum AttrValue {
    String(String),
    Bool(bool),
    Number(f64),
    Point(ScreenPoint),
    Size(f64, f64),
    Other,
}

fn cfstr(s: &str) -> CFRetained<CFString> {
    CFString::from_str(s)
}

impl Element {
    /// The top-level element of an application.
    pub fn application(pid: i32) -> Self {
        // SAFETY: AXUIElementCreateApplication accepts any pid; an invalid one gives an
        // element whose calls fail with an error. Returns +1, wrapped by the binding.
        Self(unsafe { AXUIElement::new_application(pid) })
    }

    /// The system-wide element (focus, element at a point, global timeout).
    pub fn system_wide() -> Self {
        // SAFETY: no preconditions. Returns +1, wrapped by the binding.
        Self(unsafe { AXUIElement::new_system_wide() })
    }

    /// Read a raw attribute. `Ok(None)` when the element has no value for it.
    pub fn attr_raw(&self, name: &str) -> Result<Option<CFRetained<CFType>>, AxError> {
        let name = cfstr(name);
        let mut out: *const CFType = ptr::null();
        // SAFETY: `out` is a valid, writable pointer for the duration of the call. On
        // success the function stores a +1 reference (or leaves it null).
        let err = unsafe { self.0.copy_attribute_value(&name, NonNull::from(&mut out)) };
        match err {
            AXError::Success => Ok(NonNull::new(out.cast_mut())
                // SAFETY: non-null +1 reference from a Copy function; we take ownership.
                .map(|p| unsafe { CFRetained::from_raw(p) })),
            AXError::NoValue | AXError::AttributeUnsupported => Ok(None),
            e => Err(AxError::from_code(e)),
        }
    }

    pub fn attr(&self, name: &str) -> Result<Option<AttrValue>, AxError> {
        Ok(self.attr_raw(name)?.map(|v| convert(&v)))
    }

    pub fn string(&self, name: &str) -> Option<String> {
        match self.attr(name).ok().flatten()? {
            AttrValue::String(s) if !s.is_empty() => Some(s),
            _ => None,
        }
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.attr(name).ok().flatten()? {
            AttrValue::Bool(b) => Some(b),
            AttrValue::Number(n) => Some(n != 0.0),
            _ => None,
        }
    }

    pub fn element(&self, name: &str) -> Option<Element> {
        let v = self.attr_raw(name).ok().flatten()?;
        v.downcast::<AXUIElement>().ok().map(Element)
    }

    pub fn elements(&self, name: &str) -> Vec<Element> {
        let Some(v) = self.attr_raw(name).ok().flatten() else {
            return Vec::new();
        };
        let Ok(arr) = v.downcast::<CFArray>() else {
            return Vec::new();
        };
        // SAFETY: every CFArray holds CF objects; we only view them as `CFType` and then
        // check each one's type with `downcast`.
        let arr: &CFArray<CFType> = unsafe { arr.cast_unchecked() };
        arr.iter()
            .filter_map(|v| v.downcast::<AXUIElement>().ok().map(Element))
            .collect()
    }

    /// Frame in global points, top-left origin (AX already uses this space).
    pub fn frame(&self) -> Option<ScreenRect> {
        let pos = match self.attr("AXPosition").ok().flatten()? {
            AttrValue::Point(p) => p,
            _ => return None,
        };
        let (w, h) = match self.attr("AXSize").ok().flatten()? {
            AttrValue::Size(w, h) => (w, h),
            _ => return None,
        };
        Some(ScreenRect::new(pos.x, pos.y, w, h))
    }

    pub fn action_names(&self) -> Vec<String> {
        let mut out: *const CFArray = ptr::null();
        // SAFETY: valid out-pointer; on success it receives a +1 CFArray of CFStrings.
        let err = unsafe { self.0.copy_action_names(NonNull::from(&mut out)) };
        if err != AXError::Success {
            return Vec::new();
        }
        let Some(p) = NonNull::new(out.cast_mut()) else {
            return Vec::new();
        };
        // SAFETY: +1 reference from a Copy function.
        let arr: CFRetained<CFArray> = unsafe { CFRetained::from_raw(p) };
        // SAFETY: viewed as CFType, then each is checked with downcast_ref.
        let arr: &CFArray<CFType> = unsafe { arr.cast_unchecked() };
        arr.iter()
            .filter_map(|v| v.downcast_ref::<CFString>().map(|s| s.to_string()))
            .collect()
    }

    pub fn perform(&self, action: &str) -> Result<(), AxError> {
        let action = cfstr(action);
        // SAFETY: both arguments are valid CF objects for the duration of the call.
        let err = unsafe { self.0.perform_action(&action) };
        AxError::check(err)
    }

    pub fn is_settable(&self, name: &str) -> bool {
        let name = cfstr(name);
        let mut settable: u8 = 0;
        // SAFETY: `settable` is a valid out-pointer to a Boolean (u8).
        let err = unsafe {
            self.0
                .is_attribute_settable(&name, NonNull::from(&mut settable).cast())
        };
        err == AXError::Success && settable != 0
    }

    pub fn set_string(&self, name: &str, value: &str) -> Result<(), AxError> {
        let name = cfstr(name);
        let value = cfstr(value);
        // SAFETY: both are valid CF objects; the callee retains what it keeps.
        let err = unsafe { self.0.set_attribute_value(&name, &value) };
        AxError::check(err)
    }

    pub fn set_bool(&self, name: &str, value: bool) -> Result<(), AxError> {
        let name = cfstr(name);
        let value = CFBoolean::new(value);
        // SAFETY: as above; CFBoolean values are static singletons.
        let err = unsafe { self.0.set_attribute_value(&name, value) };
        AxError::check(err)
    }

    pub fn set_number(&self, name: &str, value: f64) -> Result<(), AxError> {
        let name = cfstr(name);
        let value = CFNumber::new_f64(value);
        // SAFETY: both are valid CF objects; the callee retains what it keeps.
        let err = unsafe { self.0.set_attribute_value(&name, &value) };
        AxError::check(err)
    }

    /// Set a CGPoint attribute, e.g. a window's `AXPosition` (global points, top-left).
    pub fn set_point(&self, name: &str, p: ScreenPoint) -> Result<(), AxError> {
        let mut v = CGPoint::new(p.x, p.y);
        // SAFETY: `v` is a valid CGPoint; AXValueCreate copies it. +1 result, owned below.
        let value =
            unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut v).cast::<c_void>()) }
                .ok_or(AxError::IllegalArgument)?;
        let name = cfstr(name);
        // SAFETY: both are valid CF objects; the callee retains what it keeps.
        AxError::check(unsafe { self.0.set_attribute_value(&name, &value) })
    }

    /// Set a CGSize attribute, e.g. a window's `AXSize` (points).
    pub fn set_size(&self, name: &str, width: f64, height: f64) -> Result<(), AxError> {
        let mut v = CGSize::new(width, height);
        // SAFETY: as in `set_point`, for a CGSize.
        let value =
            unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut v).cast::<c_void>()) }
                .ok_or(AxError::IllegalArgument)?;
        let name = cfstr(name);
        // SAFETY: both are valid CF objects.
        AxError::check(unsafe { self.0.set_attribute_value(&name, &value) })
    }

    /// Set the text selection of a text element (`AXSelectedTextRange`), in UTF-16 units.
    /// A zero length places the insertion point.
    pub fn set_text_range(&self, location: usize, length: usize) -> Result<(), AxError> {
        let mut range = CFRange::new(location as CFIndex, length as CFIndex);
        // SAFETY: `range` is a valid CFRange for the duration of the call; AXValueCreate
        // copies it. The result is +1 and owned by the CFRetained.
        let value = unsafe {
            AXValue::new(
                AXValueType::CFRange,
                NonNull::from(&mut range).cast::<c_void>(),
            )
        }
        .ok_or(AxError::IllegalArgument)?;
        let name = cfstr("AXSelectedTextRange");
        // SAFETY: both are valid CF objects; the callee retains what it keeps.
        let err = unsafe { self.0.set_attribute_value(&name, &value) };
        AxError::check(err)
    }

    /// The deepest element at a global point, searched within this element (an app or the
    /// system-wide element).
    pub fn element_at(&self, p: ScreenPoint) -> Result<Option<Element>, AxError> {
        let mut out: *const AXUIElement = ptr::null();
        // SAFETY: valid out-pointer; receives a +1 element on success.
        let err = unsafe {
            self.0
                .copy_element_at_position(p.x as f32, p.y as f32, NonNull::from(&mut out))
        };
        match err {
            AXError::Success => Ok(NonNull::new(out.cast_mut())
                // SAFETY: +1 reference from a Copy function.
                .map(|p| Element(unsafe { CFRetained::from_raw(p) }))),
            AXError::NoValue => Ok(None),
            e => Err(AxError::from_code(e)),
        }
    }

    pub fn pid(&self) -> Option<i32> {
        let mut pid: i32 = 0;
        // SAFETY: valid out-pointer to a pid_t.
        let err = unsafe { self.0.pid(NonNull::from(&mut pid)) };
        (err == AXError::Success).then_some(pid)
    }

    pub(crate) fn set_timeout(&self, seconds: f32) -> Result<(), AxError> {
        // SAFETY: no pointer arguments.
        AxError::check(unsafe { self.0.set_messaging_timeout(seconds) })
    }
}

/// Reduce a CF value to an [`AttrValue`].
fn convert(v: &CFType) -> AttrValue {
    if let Some(s) = v.downcast_ref::<CFString>() {
        return AttrValue::String(s.to_string());
    }
    if let Some(b) = v.downcast_ref::<CFBoolean>() {
        return AttrValue::Bool(b.as_bool());
    }
    if let Some(n) = v.downcast_ref::<CFNumber>() {
        return n.as_f64().map_or(AttrValue::Other, AttrValue::Number);
    }
    if let Some(ax) = v.downcast_ref::<AXValue>() {
        // SAFETY: AXValueGetType has no preconditions on a valid AXValue.
        let ty = unsafe { ax.r#type() };
        if ty == AXValueType::CGPoint {
            let mut p = CGPoint::new(0.0, 0.0);
            // SAFETY: the type check above guarantees the payload is a CGPoint, and `p`
            // is a properly aligned CGPoint to write into.
            let ok = unsafe { ax.value(ty, NonNull::from(&mut p).cast::<c_void>()) };
            if ok {
                return AttrValue::Point(ScreenPoint::new(p.x, p.y));
            }
        } else if ty == AXValueType::CGSize {
            let mut s = CGSize::new(0.0, 0.0);
            // SAFETY: as above, for CGSize.
            let ok = unsafe { ax.value(ty, NonNull::from(&mut s).cast::<c_void>()) };
            if ok {
                return AttrValue::Size(s.width, s.height);
            }
        }
    }
    AttrValue::Other
}
