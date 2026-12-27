//! Standalone context menus for an existing Win32 loop or a dedicated thread.
//!
//! # Example (Typed Action Enum + Blocking Selection)
//! ```no_run
//! use fluent_tray::menu::{ContextMenu, Menu, MenuItem, MenuAnchor, SvgIcon};
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! enum Action {
//!     Open,
//!     AutoStart,
//!     ThemeSystem,
//!     ThemeLight,
//!     ThemeDark,
//!     ShareDefault,
//!     ShareCopyLink,
//!     Exit,
//! }
//!
//! let menu = ContextMenu::<Action>::builder().build()?;
//! let items = Menu::new()
//!     .with(MenuItem::action(Action::Open, "Open").icon('\u{E706}').shortcut("Ctrl+O"))
//!     .with_separator()
//!     .with(MenuItem::toggle(Action::AutoStart, "Launch at startup", true).icon('\u{E713}'))
//!     .with(
//!         MenuItem::split(
//!             Action::ShareDefault,
//!             "Share",
//!             Menu::new().with(MenuItem::action(Action::ShareCopyLink, "Copy link")),
//!         )
//!         .icon('\u{E72D}'),
//!     )
//!     .with(
//!         MenuItem::submenu(
//!             "Theme",
//!             Menu::new().with_radio_group(
//!                 [
//!                     (Action::ThemeSystem, "System"),
//!                     (Action::ThemeLight, "Light"),
//!                     (Action::ThemeDark, "Dark"),
//!                 ],
//!                 &Action::ThemeSystem,
//!             ),
//!         )
//!         .icon('\u{E790}'),
//!     )
//!     .with_separator()
//!     .with(
//!         MenuItem::action(Action::Exit, "Exit").icon(
//!             SvgIcon::stroke("M12 2v10M6.4 6.6a8 8 0 1 0 11.2 0", 1.75).viewbox(24.0),
//!         ),
//!     );
//!
//! if let Some(action) = menu.show_blocking(&items, MenuAnchor::cursor())? {
//!     println!("selected: {action:?}");
//! }
//! # Ok::<(), fluent_tray::Error>(())
//! ```
//!
//! # Example (Thread-Safe `ThreadedMenu` from Any Thread)
//! ```no_run
//! use fluent_tray::menu::{Menu, MenuAnchor, ThreadedMenu};
//!
//! let menu = ThreadedMenu::<String>::spawn(|_| {})?;
//! let items = Menu::new().action("settings", "Settings").action("exit", "Exit");
//! let selected = menu.show_blocking(&items, MenuAnchor::cursor())?;
//! println!("Selection: {selected:?}");
//! # Ok::<(), fluent_tray::Error>(())
//! ```

mod icon;
mod items;
mod layout;
mod options;
mod popup;
mod render;
mod theme;
mod uia;

pub use crate::{MenuEvent, Point, Rect, RgbaIcon};
pub use icon::{MenuIcon, SvgFillRule, SvgIcon};
pub use items::{ActionItem, CheckState, Menu, MenuItem, SplitItem, SubmenuItem};
use items::{InternalItem, lower_items};
pub use layout::{place_menu_px, place_submenu_px, place_taskbar_menu_px};
use options::Placement;
pub use options::{Background, Density, FlowDirection, MenuAnchor, MenuStyle, Theme};
pub use popup::{ContextMenu, ContextMenuBuilder, ThreadedMenu};

/// Returns the current cursor position in physical screen pixels.
pub fn cursor_position() -> Option<Point> {
    theme::cursor_position()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, ErrorKind};

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn public_data_types_are_send_and_sync() {
        assert_send_sync::<Error>();
        assert_send_sync::<ErrorKind>();
        assert_send_sync::<Point>();
        assert_send_sync::<Theme>();
        assert_send_sync::<Placement>();
        assert_send_sync::<Density>();
        assert_send_sync::<FlowDirection>();
        assert_send_sync::<MenuStyle>();
        assert_send_sync::<MenuAnchor>();
        assert_send_sync::<SvgFillRule>();
        assert_send_sync::<SvgIcon>();
        assert_send_sync::<RgbaIcon>();
        assert_send_sync::<MenuIcon>();
        assert_send_sync::<SplitItem<String>>();
        assert_send_sync::<MenuItem<String>>();
        assert_send_sync::<Menu<String>>();
        assert_send_sync::<MenuEvent<String>>();
        assert_send_sync::<ThreadedMenu<String>>();
    }

    #[test]
    fn rgba_icon_and_collection_traits_work() {
        assert!(RgbaIcon::new(0, 16, vec![]).is_none());
        assert!(RgbaIcon::new(2, 2, vec![0; 15]).is_none());
        let icon = RgbaIcon::new(2, 2, vec![255; 16]).expect("valid 2x2 RGBA8");
        assert_eq!(MenuIcon::from(icon.clone()), MenuIcon::Rgba(icon));

        let mut collected: Menu<i32> = [1, 2, 3]
            .into_iter()
            .map(|n| MenuItem::action(n, format!("Item {n}")))
            .collect();
        collected.extend([MenuItem::action(4, "Item 4")]);
        assert_eq!(collected.len(), 4);

        let radios = Menu::new().with_radio_group([(1, "One"), (2, "Two")], &2);
        assert_eq!(radios.len(), 2);
    }
}
