//! Windows notification area icons and Fluent-style popup menus.
//!
//! Enable `tray` for icon management and `menu` for standalone menus.
//! Both features are enabled by default. The public API uses physical pixels
//! and plain Rust types, so callers need no direct Windows bindings.
#![cfg(any(feature = "tray", feature = "menu"))]

mod channel;
mod error;
mod types;

pub use error::{Error, ErrorKind, Result};
pub use types::{MenuEvent, Point, Rect, RgbaIcon};

#[cfg(feature = "menu")]
pub mod menu;
#[cfg(feature = "menu")]
pub use menu::{ContextMenu, Menu, MenuAnchor, MenuItem, MenuStyle, Theme};

#[cfg(feature = "tray")]
pub mod tray;
#[cfg(feature = "tray")]
pub use tray::{Tray, TrayEvent, TrayIcon};

// Keep public examples in sync with the API without executing interactive demos.
#[cfg(all(doctest, feature = "tray", feature = "menu"))]
#[doc = include_str!("../README.md")]
struct Readme;
