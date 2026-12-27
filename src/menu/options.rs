use super::{Point, Rect, layout};
use std::time::Duration;

/// Theme preference for a [`ContextMenu`](super::ContextMenu) or [`ThreadedMenu`](super::ThreadedMenu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follows the Windows `AppsUseLightTheme` setting (and High Contrast when enabled).
    #[default]
    System,
    /// Forces Light appearance (unless Windows High Contrast is active).
    Light,
    /// Forces Dark appearance (unless Windows High Contrast is active).
    Dark,
}

/// Positioning strategy for [`ContextMenu::show`](super::ContextMenu::show).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Placement {
    /// Pins Y flush against the taskbar edge (`rcWork`) and tracks cursor X (standard tray menu).
    #[default]
    Taskbar,
    /// Anchors both X and Y to the anchor point (e.g. inside `^` overflow tray or app windows).
    Cursor,
    Rect(Rect),
}

/// Official WinUI 3 `MenuFlyoutItem` vertical density (`MenuFlyout_themeresources.xaml:260-261`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// `MenuFlyoutItemThemePaddingNarrow` (`11, 4, 11, 5`, 28 DIP row height) — default for
    /// mouse and keyboard invocation.
    #[default]
    Compact,
    /// `MenuFlyoutItemThemePadding` (`11, 8, 11, 9`, 36 DIP row height) — touch / spacious layout.
    Comfortable,
}

/// Text and layout reading direction (`WinUI 3 FlowDirection`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowDirection {
    /// Standard Left-to-Right layout.
    #[default]
    LeftToRight,
    /// Mirrored Right-to-Left layout (icons/checks on right, chevrons/shortcuts on left,
    /// submenus open leftward by default, `Left`/`Right` arrow keys swap).
    RightToLeft,
    /// Follows the current Windows user locale reading direction (`LOCALE_IREADINGLAYOUT`).
    System,
}

/// Preferred background. High contrast and unsupported backdrops always use solid colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    /// Follow Windows transparency preferences.
    #[default]
    System,
    Acrylic,
    Solid,
}

/// Appearance shared by tray and standalone menus, including their submenus.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct MenuStyle {
    pub(super) theme: Theme,
    pub(super) density: Density,
    pub(super) flow_direction: FlowDirection,
    pub(super) background: Background,
    pub(super) max_width: f32,
    pub(super) open_duration: Duration,
}

impl Default for MenuStyle {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            density: Density::Compact,
            flow_direction: FlowDirection::LeftToRight,
            background: Background::System,
            max_width: layout::MAX_W,
            open_duration: Duration::from_millis(250),
        }
    }
}

impl MenuStyle {
    pub const fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }
    pub const fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }
    pub const fn flow_direction(mut self, direction: FlowDirection) -> Self {
        self.flow_direction = direction;
        self
    }
    pub const fn background(mut self, background: Background) -> Self {
        self.background = background;
        self
    }
    /// Maximum width in DIPs, clamped to the supported layout range.
    pub fn max_width(mut self, dip: f32) -> Self {
        if dip.is_finite() {
            self.max_width = dip.clamp(layout::MIN_W, 600.0);
        }
        self
    }
    /// Opening animation duration, up to ten seconds. Zero disables the entrance.
    pub fn open_duration(mut self, duration: Duration) -> Self {
        self.open_duration = duration.min(Duration::from_secs(10));
        self
    }
}

/// Where and how a popup opens. Coordinates are physical screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub struct MenuAnchor {
    pub(super) position: Option<Point>,
    pub(super) placement: Placement,
    pub(super) passive: bool,
}

impl MenuAnchor {
    pub(super) fn resolve(self) -> crate::Result<Point> {
        if let Placement::Rect(r) = self.placement
            && (r.right <= r.left || r.bottom <= r.top)
        {
            return Err(crate::Error::custom(
                crate::ErrorKind::InvalidInput,
                "Empty anchor rectangle",
            ));
        }
        self.position
            .or_else(super::cursor_position)
            .ok_or_else(|| {
                crate::Error::custom(
                    crate::ErrorKind::MenuUnavailable,
                    "Cannot determine cursor position",
                )
            })
    }

    /// Resolve the cursor position when the menu is displayed.
    pub const fn cursor() -> Self {
        Self {
            position: None,
            placement: Placement::Cursor,
            passive: false,
        }
    }
    pub const fn point(x: i32, y: i32) -> Self {
        Self {
            position: Some(Point::new(x, y)),
            ..Self::cursor()
        }
    }
    /// Place the menu against the taskbar edge.
    pub const fn taskbar(x: i32, y: i32) -> Self {
        Self {
            placement: Placement::Taskbar,
            ..Self::point(x, y)
        }
    }
    /// Keep the notification area overflow panel open.
    pub const fn overflow(x: i32, y: i32) -> Self {
        Self::point(x, y).passive(true)
    }
    /// Place above the rectangle, flipping below it when space is limited.
    pub const fn rect(rect: Rect) -> Self {
        Self {
            placement: Placement::Rect(rect),
            ..Self::point(rect.left, rect.top)
        }
    }
    /// Use non-activating display and transient dismissal hooks.
    pub const fn passive(mut self, passive: bool) -> Self {
        self.passive = passive;
        self
    }
}

impl From<Point> for MenuAnchor {
    fn from(p: Point) -> Self {
        Self::point(p.x, p.y)
    }
}

impl From<(i32, i32)> for MenuAnchor {
    fn from((x, y): (i32, i32)) -> Self {
        Self::point(x, y)
    }
}

impl From<Rect> for MenuAnchor {
    fn from(r: Rect) -> Self {
        Self::rect(r)
    }
}

#[cfg(feature = "tray")]
impl From<crate::tray::TrayAnchor> for MenuAnchor {
    fn from(anchor: crate::tray::TrayAnchor) -> Self {
        let Point { x, y } = anchor.position;
        if anchor.from_overflow {
            Self::overflow(x, y)
        } else {
            Self::taskbar(x, y)
        }
    }
}
