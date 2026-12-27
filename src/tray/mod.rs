//! Windows notification area icons with a dedicated message loop.
//!
//! ```no_run
//! use fluent_tray::{Tray, TrayEvent};
//! let (tray, mut events) = Tray::builder().tooltip("Demo").build()?;
//! while let Some(event) = events.recv_blocking() {
//!     if let TrayEvent::Click(anchor) = event {
//!         println!("Clicked at {:?}", anchor.position);
//!         break;
//!     }
//! }
//! drop(tray);
//! # Ok::<(), fluent_tray::Error>(())
//! ```

mod host;
mod icon;
mod shell;

/// Single consumer supporting async, blocking and nonblocking reads.
pub type TrayReceiver<Id = String> = crate::channel::Receiver<TrayEvent<Id>>;
pub use icon::TrayIcon;

use crate::{Error, ErrorKind, Point, Result};
#[cfg(feature = "menu")]
use crate::{Menu, MenuStyle, Theme};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle},
};

fn failure(reason: &str) -> Error {
    Error::custom(ErrorKind::Tray, reason)
}
fn win_error(error: windows_core::Error) -> Error {
    Error::from_win(ErrorKind::Tray, error)
}

pub use crate::Rect;

/// Position captured at activation time, usable to place a framework-owned flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayAnchor {
    pub position: Point,
    /// Explorer may not expose bounds for a hidden icon.
    pub icon_rect: Option<Rect>,
    pub work_area: Option<Rect>,
    pub monitor: Option<Rect>,
    /// Effective monitor DPI. 96 corresponds to a scale factor of 1.
    pub dpi: u32,
    /// Best-effort detection of the notification area overflow panel.
    pub from_overflow: bool,
}

/// Events are sent to the receiver in order, outside of application UI callbacks.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayEvent<Id = String> {
    /// Primary click or keyboard activation.
    Click(TrayAnchor),
    MiddleClick(TrayAnchor),
    /// Right click or keyboard context request, also sent when a menu is attached.
    ContextMenu(TrayAnchor),
    /// Explorer's popup-open notification.
    Hover(TrayAnchor),
    /// Events from an attached menu. Hover notifications are opt-in.
    Menu(crate::MenuEvent<Id>),
    /// A background operation, such as restoring the icon, failed.
    Error(Error),
}

#[cfg(feature = "menu")]
enum MenuSource<Id> {
    Static(Menu<Id>),
    Dynamic(Box<dyn FnMut() -> Menu<Id> + Send>),
}

/// Builder for one independently owned icon. Use `TrayBuilder::<MyId>::default()`
/// to select a typed menu action ID.
pub struct TrayBuilder<Id = String> {
    icon: TrayIcon,
    tooltip: String,
    visible: bool,
    #[cfg(feature = "menu")]
    menu: MenuSource<Id>,
    #[cfg(feature = "menu")]
    style: MenuStyle,
    #[cfg(feature = "menu")]
    hover_events: bool,
    #[cfg(feature = "menu")]
    primary_menu: bool,
    #[cfg(not(feature = "menu"))]
    id: std::marker::PhantomData<Id>,
}

impl<Id> Default for TrayBuilder<Id> {
    fn default() -> Self {
        Self {
            icon: TrayIcon::default(),
            tooltip: String::new(),
            visible: true,
            #[cfg(feature = "menu")]
            menu: MenuSource::Static(Menu::new()),
            #[cfg(feature = "menu")]
            style: MenuStyle::default(),
            #[cfg(feature = "menu")]
            hover_events: false,
            #[cfg(feature = "menu")]
            primary_menu: false,
            #[cfg(not(feature = "menu"))]
            id: std::marker::PhantomData,
        }
    }
}

impl<Id: Clone + Send + 'static> TrayBuilder<Id> {
    pub fn icon(mut self, icon: TrayIcon) -> Self {
        self.icon = icon;
        self
    }
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = text.into();
        self
    }
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
    #[cfg(feature = "menu")]
    pub fn menu(mut self, menu: Menu<Id>) -> Self {
        self.menu = MenuSource::Static(menu);
        self
    }
    #[cfg(feature = "menu")]
    /// Rebuild the menu on each activation on the tray thread. Read a fast state snapshot here.
    /// Returning an empty menu skips display. The last menu or provider configured wins.
    pub fn menu_provider(mut self, provider: impl FnMut() -> Menu<Id> + Send + 'static) -> Self {
        self.menu = MenuSource::Dynamic(Box::new(provider));
        self
    }
    #[cfg(feature = "menu")]
    pub fn menu_style(mut self, style: MenuStyle) -> Self {
        self.style = style;
        self
    }
    #[cfg(feature = "menu")]
    /// Forward menu item hover changes. Disabled by default to limit event traffic.
    pub fn menu_hover_events(mut self, enabled: bool) -> Self {
        self.hover_events = enabled;
        self
    }
    #[cfg(feature = "menu")]
    pub fn theme(mut self, theme: Theme) -> Self {
        self.style = self.style.theme(theme);
        self
    }
    /// Also open the attached menu on primary activation. Defaults to false.
    #[cfg(feature = "menu")]
    pub fn menu_on_click(mut self, enabled: bool) -> Self {
        self.primary_menu = enabled;
        self
    }
    /// Wait until the owner window and (if visible) Explorer icon are ready.
    pub fn build(self) -> Result<(Tray<Id>, TrayReceiver<Id>)> {
        host::start(self)
    }
}

/// Thread-safe tray handle. Dropping it removes the icon and stops its thread.
pub struct Tray<Id = String> {
    hwnd: isize,
    commands: Option<mpsc::Sender<host::Job<Id>>>,
    worker: Option<JoinHandle<()>>,
}

impl Tray {
    pub fn builder() -> TrayBuilder {
        TrayBuilder::default()
    }
}

impl<Id: Clone + Send + 'static> Tray<Id> {
    /// Replace the icon. An invalid resource leaves the previous icon intact.
    pub fn set_icon(&self, icon: TrayIcon) -> Result<()> {
        self.update(move |host| host.shell.set_icon(icon))
    }
    /// Windows displays at most 127 UTF-16 code units.
    pub fn set_tooltip(&self, text: impl Into<String>) -> Result<()> {
        let text = text.into();
        self.update(move |host| host.shell.set_tooltip(text))
    }
    /// Register or remove the icon without stopping its thread.
    pub fn set_visible(&self, visible: bool) -> Result<()> {
        self.update(move |host| {
            host.shell.set_visible(visible)?;
            #[cfg(feature = "menu")]
            if !visible {
                host.hide_menu();
            }
            Ok(())
        })
    }
    pub fn icon_rect(&self) -> Result<Option<Rect>> {
        self.update(|host| Ok(host.shell.rect()))
    }
    /// Replace the menu for the next activation. An empty menu detaches it.
    #[cfg(feature = "menu")]
    pub fn set_menu(&self, menu: Menu<Id>) -> Result<()> {
        self.update(move |host| {
            host.hide_menu();
            host.items = MenuSource::Static(menu);
            Ok(())
        })
    }
    #[cfg(feature = "menu")]
    /// Replace the current menu source and close any visible menu.
    pub fn set_menu_provider(
        &self,
        provider: impl FnMut() -> Menu<Id> + Send + 'static,
    ) -> Result<()> {
        self.update(move |host| {
            host.hide_menu();
            host.items = MenuSource::Dynamic(Box::new(provider));
            Ok(())
        })
    }
    #[cfg(feature = "menu")]
    /// Apply the full style on the next activation.
    pub fn set_menu_style(&self, style: MenuStyle) -> Result<()> {
        self.update(move |host| {
            host.style = style;
            Ok(())
        })
    }
    #[cfg(feature = "menu")]
    pub fn set_theme(&self, theme: Theme) -> Result<()> {
        self.update(move |host| {
            host.style = host.style.theme(theme);
            Ok(())
        })
    }

    fn update<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut host::Host<Id>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        if self
            .worker
            .as_ref()
            .is_some_and(|t| t.thread().id() == thread::current().id())
        {
            return Err(failure("Cannot wait for a tray update on its owner thread"));
        }
        let closed = || failure("Tray owner thread stopped");
        let (tx, rx) = mpsc::channel();
        self.commands
            .as_ref()
            .ok_or_else(closed)?
            .send(Box::new(move |host| {
                let _ = tx.send(job(host));
            }))
            .map_err(|_| closed())?;
        host::wake(self.hwnd);
        rx.recv().map_err(|_| closed())?
    }
}

impl<Id> Drop for Tray<Id> {
    fn drop(&mut self) {
        drop(self.commands.take());
        host::wake(self.hwnd);
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != thread::current().id()
        {
            let _ = worker.join();
        }
    }
}
