//! Shared types for every crate. No platform code lives here, so it builds and tests anywhere.

pub mod coords;
pub mod geometry;

pub use geometry::{DisplayInfo, ScreenPoint, ScreenRect};

use serde::{Deserialize, Serialize};

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Every synthetic event we post carries this value in its user-data field, so an event
/// tap can tell our input apart from the user's. ASCII "PILOT\0\0\x01".
pub const SYNTHETIC_EVENT_TAG: i64 = 0x5049_4c4f_5400_0001;
