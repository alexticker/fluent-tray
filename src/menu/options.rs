use super::layout;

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
pub enum Placement {
    /// Pins Y flush against the taskbar edge (`rcWork`) and tracks cursor X (standard tray menu).
    #[default]
    Taskbar,
    /// Anchors both X and Y to the anchor point (e.g. inside `^` overflow tray or app windows).
    Cursor,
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

/// Display options for [`ContextMenu::show`](super::ContextMenu::show) / [`ThreadedMenu::show`](super::ThreadedMenu::show).
///
/// Prefer the preset constructors [`ShowOptions::taskbar`], [`ShowOptions::cursor`], and
/// [`ShowOptions::overflow_tray`], chained with `.theme(...)` / `.density(...)` /
/// `.flow_direction(...)` / `.transparency(...)`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShowOptions {
    theme: Theme,
    placement: Placement,
    density: Density,
    flow_direction: FlowDirection,
    passive: bool,
    transparency: Option<bool>,
    max_width: f32,
}

impl Default for ShowOptions {
    fn default() -> Self {
        Self::taskbar()
    }
}

impl ShowOptions {
    /// Standard taskbar tray menu: pins Y flush above/beside the taskbar and activates normally.
    pub const fn taskbar() -> Self {
        Self {
            theme: Theme::System,
            placement: Placement::Taskbar,
            density: Density::Compact,
            flow_direction: FlowDirection::LeftToRight,
            passive: false,
            transparency: None,
            max_width: layout::MAX_W,
        }
    }

    /// Anchors at the given cursor coordinate and activates normally (e.g. in-app right-click).
    pub const fn cursor() -> Self {
        Self {
            theme: Theme::System,
            placement: Placement::Cursor,
            density: Density::Compact,
            flow_direction: FlowDirection::LeftToRight,
            passive: false,
            transparency: None,
            max_width: layout::MAX_W,
        }
    }

    /// Windows 11 `^` overflow tray mode: anchors at the cursor with `WS_EX_NOACTIVATE` + RAII
    /// cascade dismissal hooks so the overflow tray panel never collapses on right-click.
    pub const fn overflow_tray() -> Self {
        Self {
            theme: Theme::System,
            placement: Placement::Cursor,
            density: Density::Compact,
            flow_direction: FlowDirection::LeftToRight,
            passive: true,
            transparency: None,
            max_width: layout::MAX_W,
        }
    }

    /// Sets the menu theme (`System`, `Light`, or `Dark`).
    pub const fn theme(mut self, theme: Theme) -> Self {
        self.theme = theme;
        self
    }

    /// Sets the anchor placement strategy (`Taskbar` or `Cursor`).
    pub const fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the official WinUI 3 row density (`Compact` 28 DIP or `Comfortable` 36 DIP).
    pub const fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }

    /// Sets layout reading direction (`LeftToRight`, `RightToLeft`, or `System`).
    pub const fn flow_direction(mut self, flow_direction: FlowDirection) -> Self {
        self.flow_direction = flow_direction;
        self
    }

    /// Controls non-activating passive mode (`WS_EX_NOACTIVATE` + transient dismissal hooks).
    pub const fn passive(mut self, passive: bool) -> Self {
        self.passive = passive;
        self
    }

    /// Overrides Windows' **Transparency effects** preference (`None` follows system settings).
    pub const fn transparency(mut self, enabled: Option<bool>) -> Self {
        self.transparency = enabled;
        self
    }

    /// Forces opaque solid WinUI 3 `FallbackColor` instead of `DesktopAcrylic`.
    pub const fn solid_fallback(self) -> Self {
        self.transparency(Some(false))
    }

    /// Overrides maximum menu width in DIPs (default `360.0`, clamped to `96.0..=600.0`).
    pub fn max_width(mut self, dip: f32) -> Self {
        self.max_width = dip.clamp(layout::MIN_W, 600.0);
        self
    }

    pub(crate) const fn theme_value(self) -> Theme {
        self.theme
    }

    pub(crate) const fn placement_value(self) -> Placement {
        self.placement
    }

    pub(crate) const fn density_value(self) -> Density {
        self.density
    }

    pub(crate) const fn flow_direction_value(self) -> FlowDirection {
        self.flow_direction
    }

    pub(crate) const fn is_passive(self) -> bool {
        self.passive
    }

    pub(crate) const fn transparency_override(self) -> Option<bool> {
        self.transparency
    }

    pub(crate) const fn max_width_dip(self) -> f32 {
        self.max_width
    }
}
