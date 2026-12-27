//! Windows notification area icons and Fluent-style popup menus.
//!
//! Enable `tray` for icon management and `menu` for standalone menus.
//! Both features are enabled by default. The public API uses physical pixels
//! and plain Rust types, so callers need no direct Windows bindings.
#![cfg(any(feature = "tray", feature = "menu"))]

use std::fmt;

#[cfg(feature = "menu")]
mod acrylic;
#[cfg(feature = "menu")]
mod composition;
#[cfg(feature = "menu")]
mod hooks;
#[cfg(feature = "menu")]
mod layout;
#[cfg(feature = "menu")]
mod popup;
#[cfg(feature = "menu")]
mod render;
#[cfg(feature = "menu")]
mod svg;
#[cfg(feature = "menu")]
mod theme;
#[cfg(feature = "menu")]
mod uia;

#[cfg(feature = "menu")]
pub mod menu;
#[cfg(feature = "menu")]
pub use menu::*;

#[cfg(feature = "tray")]
pub mod tray;
#[cfg(feature = "tray")]
pub use tray::*;

/// Result alias returned by `fluent-tray` operations.
pub type Result<T> = std::result::Result<T, Error>;

/// High-level failure category for [`Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// Failed to initialize COM Single-Threaded Apartment (e.g. thread already initialized as MTA).
    ComInit,
    /// Failed to create or configure the Win32 popup window.
    WindowCreation,
    /// Failed to create Direct3D 11, Direct2D, DirectWrite, or Windows Composition resources.
    Graphics,
    /// A tray icon, owner thread or shell operation failed.
    Tray,
    /// Another Win32 or thread initialization error.
    Other,
}

/// Failure during menu initialization or tray management.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    hresult: i32,
    message: String,
}

impl Error {
    pub(crate) fn from_win(kind: ErrorKind, err: windows_core::Error) -> Self {
        Self {
            kind,
            hresult: err.code().0,
            message: err.message(),
        }
    }

    pub(crate) fn custom(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            hresult: 0,
            message: message.into(),
        }
    }

    /// Categorized error kind.
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Underlying Win32 / COM `HRESULT` code (`0` for non-HRESULT errors).
    pub const fn hresult(&self) -> i32 {
        self.hresult
    }

    /// Human-readable error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty() {
            write!(f, "{:?} error (0x{:08X})", self.kind, self.hresult as u32)
        } else if self.hresult != 0 {
            write!(f, "{} (0x{:08X})", self.message, self.hresult as u32)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for Error {}

/// Screen-space anchor coordinate in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

impl From<(i32, i32)> for Point {
    fn from((x, y): (i32, i32)) -> Self {
        Self { x, y }
    }
}

impl From<[i32; 2]> for Point {
    fn from([x, y]: [i32; 2]) -> Self {
        Self { x, y }
    }
}

/// Full-color RGBA8 bitmap icon (`WinUI 3 BitmapIcon` with `ShowAsMonochrome="False"` / `ImageIcon`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaIcon {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: std::sync::Arc<[u8]>,
    pub(crate) hash: u64,
}

impl RgbaIcon {
    /// Creates an RGBA8 icon from unpremultiplied `(R, G, B, A)` bytes.
    ///
    /// Returns `None` if `width == 0`, `height == 0`, or `pixels.len() != width * height * 4`.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if pixels.len() != expected {
            return None;
        }
        let hash = fnv1a_64(width, height, &pixels);
        Some(Self {
            width,
            height,
            pixels: pixels.into(),
            hash,
        })
    }
}

fn fnv1a_64(width: u32, height: u32, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in width
        .to_le_bytes()
        .into_iter()
        .chain(height.to_le_bytes())
        .chain(bytes.iter().copied())
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
