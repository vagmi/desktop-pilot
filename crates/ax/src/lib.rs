//! Accessibility: snapshots of an app's window, search, and AX actions.

pub mod apps;
pub mod element;
pub mod snapshot;

pub use apps::{RunningApp, frontmost_app, resolve_app, running_apps};
pub use element::{AttrValue, Element};
pub use snapshot::{Node, Query, Snapshot, SnapshotOptions, snapshot_app, snapshot_element};

use objc2_application_services::{AXError as RawAxError, AXIsProcessTrusted};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AxError {
    #[error("accessibility permission not granted")]
    ApiDisabled,
    #[error("element no longer exists")]
    InvalidElement,
    #[error("the app did not respond in time")]
    CannotComplete,
    #[error("action not supported by this element")]
    ActionUnsupported,
    #[error("attribute not supported by this element")]
    AttributeUnsupported,
    #[error("illegal argument")]
    IllegalArgument,
    #[error("AX error {0}")]
    Other(i32),
}

impl AxError {
    pub(crate) fn from_code(e: RawAxError) -> Self {
        match e {
            RawAxError::APIDisabled => Self::ApiDisabled,
            RawAxError::InvalidUIElement => Self::InvalidElement,
            RawAxError::CannotComplete => Self::CannotComplete,
            RawAxError::ActionUnsupported => Self::ActionUnsupported,
            RawAxError::AttributeUnsupported => Self::AttributeUnsupported,
            RawAxError::IllegalArgument => Self::IllegalArgument,
            other => Self::Other(other.0),
        }
    }

    pub(crate) fn check(e: RawAxError) -> Result<(), Self> {
        if e == RawAxError::Success {
            Ok(())
        } else {
            Err(Self::from_code(e))
        }
    }
}

/// Whether this process has the Accessibility permission. Does not prompt.
///
/// When run from a terminal, macOS checks the terminal app (the "responsible process"),
/// so grant Accessibility to the terminal for CLI use.
pub fn is_trusted() -> bool {
    // SAFETY: no arguments, no preconditions.
    unsafe { AXIsProcessTrusted() }
}

/// Set the messaging timeout for every AX call this process makes. A hung target app
/// otherwise blocks a call for the system default (about 6 s).
pub fn set_global_timeout(seconds: f32) -> Result<(), AxError> {
    Element::system_wide().set_timeout(seconds)
}

/// Press an element: `AXPress` if supported. Does not move the cursor or change focus.
pub fn press(el: &Element) -> Result<(), AxError> {
    el.perform("AXPress")
}
