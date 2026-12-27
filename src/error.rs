use std::fmt;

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
    /// Invalid menu contents, coordinates or UI-thread usage.
    InvalidInput,
    /// Popup window, thread or command queue unavailable.
    MenuUnavailable,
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
