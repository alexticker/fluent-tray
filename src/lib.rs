//! Windows notification area icons and Fluent-style popup menus.
//!
//! Enable `tray` for icon management and `menu` for standalone menus.
//! Both features are enabled by default. The public API uses physical pixels
//! and plain Rust types, so callers need no direct Windows bindings.
#![cfg(any(feature = "tray", feature = "menu"))]

mod error;
mod types;

pub use error::{Error, ErrorKind, Result};
pub use types::{Point, RgbaIcon};

#[cfg(feature = "menu")]
pub mod menu;
#[cfg(feature = "menu")]
pub use menu::*;

#[cfg(feature = "tray")]
pub mod tray;
#[cfg(feature = "tray")]
pub use tray::*;
