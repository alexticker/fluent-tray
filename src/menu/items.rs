use super::MenuIcon;
use std::ops::Deref;

/// Selection indicator state for toggle and radio menu items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckState {
    /// Regular action row (`MenuFlyoutItem`).
    #[default]
    None,
    /// Unchecked `ToggleMenuFlyoutItem` (reserves check column).
    Unchecked,
    /// Checked `ToggleMenuFlyoutItem` (`\u{E73E}` checkmark).
    Checked,
    /// Unselected `RadioMenuFlyoutItem` (reserves check column).
    RadioUnselected,
    /// Selected `RadioMenuFlyoutItem` (`\u{E915}` radio bullet).
    RadioSelected,
}

impl CheckState {
    pub(crate) const fn is_checkable(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Opaque, SemVer-safe menu entry owned by a [`Menu`] or slice passed to [`ContextMenu::show`](super::ContextMenu::show).
///
/// Construct items with [`MenuItem::action`], [`MenuItem::toggle`], [`MenuItem::radio`],
/// [`MenuItem::submenu`], [`MenuItem::split`], and [`MenuItem::separator`].
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem<Id = String>(pub(crate) MenuItemKind<Id>);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum MenuItemKind<Id> {
    Action {
        id: Id,
        label: String,
        icon: Option<MenuIcon>,
        shortcut: Option<String>,
        check: CheckState,
        enabled: bool,
        accent: bool,
    },
    Submenu {
        label: String,
        icon: Option<MenuIcon>,
        items: Vec<MenuItem<Id>>,
        enabled: bool,
        accent: bool,
    },
    Split {
        id: Id,
        label: String,
        icon: Option<MenuIcon>,
        items: Vec<MenuItem<Id>>,
        enabled: bool,
        accent: bool,
    },
    Separator,
}

impl<Id> MenuItem<Id> {
    /// Starts building an enabled action row (`MenuFlyoutItem`).
    pub fn action(id: impl Into<Id>, label: impl Into<String>) -> ActionItem<Id> {
        ActionItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            check: CheckState::None,
            enabled: true,
            accent: false,
        }
    }

    /// Starts building a toggleable checkbox row (`ToggleMenuFlyoutItem`).
    pub fn toggle(id: impl Into<Id>, label: impl Into<String>, checked: bool) -> ActionItem<Id> {
        ActionItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            check: if checked {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            },
            enabled: true,
            accent: false,
        }
    }

    /// Starts building a radio selection row (`RadioMenuFlyoutItem`, `\u{E915}` bullet).
    pub fn radio(id: impl Into<Id>, label: impl Into<String>, selected: bool) -> ActionItem<Id> {
        ActionItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            check: if selected {
                CheckState::RadioSelected
            } else {
                CheckState::RadioUnselected
            },
            enabled: true,
            accent: false,
        }
    }

    /// Starts building a cascading submenu row (`MenuFlyoutSubItem`).
    pub fn submenu(
        label: impl Into<String>,
        items: impl Into<Vec<MenuItem<Id>>>,
    ) -> SubmenuItem<Id> {
        SubmenuItem {
            label: label.into(),
            icon: None,
            items: items.into(),
            enabled: true,
            accent: false,
        }
    }

    /// Starts building a native WinUI 3 `SplitMenuFlyoutItem`: clicking the primary portion
    /// activates `id`, while clicking or hovering the trailing `38 DIP` chevron opens `items`.
    pub fn split(
        id: impl Into<Id>,
        label: impl Into<String>,
        items: impl Into<Vec<MenuItem<Id>>>,
    ) -> SplitItem<Id> {
        SplitItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            items: items.into(),
            enabled: true,
            accent: false,
        }
    }

    /// Creates a horizontal `MenuFlyoutSeparator`.
    pub const fn separator() -> Self {
        Self(MenuItemKind::Separator)
    }
}

/// Type-safe builder for action, toggle, and radio rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionItem<Id = String> {
    id: Id,
    label: String,
    icon: Option<MenuIcon>,
    shortcut: Option<String>,
    check: CheckState,
    enabled: bool,
    accent: bool,
}

impl<Id> ActionItem<Id> {
    /// Sets the leading icon (`'\u{E713}'`, `"\u{E713}"`, [`SvgIcon`](super::SvgIcon), or [`RgbaIcon`](super::RgbaIcon)).
    pub fn icon(mut self, icon: impl Into<MenuIcon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Sets the right-aligned keyboard accelerator hint (e.g. `"Ctrl+Q"`).
    pub fn shortcut(mut self, text: impl Into<String>) -> Self {
        self.shortcut = Some(text.into());
        self
    }

    /// Controls whether the row accepts pointer/keyboard activation.
    pub fn enabled(mut self, is_enabled: bool) -> Self {
        self.enabled = is_enabled;
        self
    }

    /// Tints the leading icon (or check/radio glyph) with the Windows system accent color.
    pub fn accent(mut self, is_accent: bool) -> Self {
        self.accent = is_accent;
        self
    }

    /// Finalizes into a [`MenuItem`].
    pub fn build(self) -> MenuItem<Id> {
        self.into()
    }
}

impl<Id> From<ActionItem<Id>> for MenuItem<Id> {
    fn from(a: ActionItem<Id>) -> Self {
        Self(MenuItemKind::Action {
            id: a.id,
            label: a.label,
            icon: a.icon,
            shortcut: a.shortcut,
            check: a.check,
            enabled: a.enabled,
            accent: a.accent,
        })
    }
}

/// Type-safe builder for cascading submenu rows (`MenuFlyoutSubItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct SubmenuItem<Id = String> {
    label: String,
    icon: Option<MenuIcon>,
    items: Vec<MenuItem<Id>>,
    enabled: bool,
    accent: bool,
}

impl<Id> SubmenuItem<Id> {
    /// Sets the leading icon (`'\u{E790}'`, `"\u{E790}"`, [`SvgIcon`](super::SvgIcon), or [`RgbaIcon`](super::RgbaIcon)).
    pub fn icon(mut self, icon: impl Into<MenuIcon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Controls whether the submenu row can be opened.
    pub fn enabled(mut self, is_enabled: bool) -> Self {
        self.enabled = is_enabled;
        self
    }

    /// Tints the leading icon with the Windows system accent color.
    pub fn accent(mut self, is_accent: bool) -> Self {
        self.accent = is_accent;
        self
    }

    /// Finalizes into a [`MenuItem`].
    pub fn build(self) -> MenuItem<Id> {
        self.into()
    }
}

impl<Id> From<SubmenuItem<Id>> for MenuItem<Id> {
    fn from(s: SubmenuItem<Id>) -> Self {
        Self(MenuItemKind::Submenu {
            label: s.label,
            icon: s.icon,
            items: s.items,
            enabled: s.enabled,
            accent: s.accent,
        })
    }
}

/// Type-safe builder for native WinUI 3 `SplitMenuFlyoutItem` rows (primary action + secondary
/// submenu chevron separated by an `18 DIP` hairline divider).
#[derive(Clone, Debug, PartialEq)]
pub struct SplitItem<Id = String> {
    id: Id,
    label: String,
    icon: Option<MenuIcon>,
    items: Vec<MenuItem<Id>>,
    enabled: bool,
    accent: bool,
}

impl<Id> SplitItem<Id> {
    /// Sets the leading icon (`'\u{E72D}'`, `"\u{E72D}"`, [`SvgIcon`](super::SvgIcon), or [`RgbaIcon`](super::RgbaIcon)).
    pub fn icon(mut self, icon: impl Into<MenuIcon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Controls whether the split item accepts interaction.
    pub fn enabled(mut self, is_enabled: bool) -> Self {
        self.enabled = is_enabled;
        self
    }

    /// Tints the leading icon with the Windows system accent color.
    pub fn accent(mut self, is_accent: bool) -> Self {
        self.accent = is_accent;
        self
    }

    /// Finalizes into a [`MenuItem`].
    pub fn build(self) -> MenuItem<Id> {
        self.into()
    }
}

impl<Id> From<SplitItem<Id>> for MenuItem<Id> {
    fn from(s: SplitItem<Id>) -> Self {
        Self(MenuItemKind::Split {
            id: s.id,
            label: s.label,
            icon: s.icon,
            items: s.items,
            enabled: s.enabled,
            accent: s.accent,
        })
    }
}

/// Ergonomic menu list builder that accepts [`ActionItem`], [`SubmenuItem`], [`SplitItem`], and
/// [`MenuItem`] seamlessly without manual `.into()` calls.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu<Id = String>(Vec<MenuItem<Id>>);

impl<Id> Default for Menu<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id> Menu<Id> {
    /// Creates an empty menu list.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Appends an action. Use `with(MenuItem::action(...).icon(...))` for custom rows.
    pub fn action(self, id: impl Into<Id>, label: impl Into<String>) -> Self {
        self.with(MenuItem::action(id, label))
    }

    /// Appends a toggle with the supplied checked state.
    pub fn toggle(self, id: impl Into<Id>, label: impl Into<String>, checked: bool) -> Self {
        self.with(MenuItem::toggle(id, label, checked))
    }

    /// Appends a single radio item.
    pub fn radio(self, id: impl Into<Id>, label: impl Into<String>, selected: bool) -> Self {
        self.with(MenuItem::radio(id, label, selected))
    }

    /// Appends a cascading submenu.
    pub fn submenu(self, label: impl Into<String>, items: Menu<Id>) -> Self {
        self.with(MenuItem::submenu(label, items))
    }

    /// Appends a primary action with a separate submenu arrow.
    pub fn split(self, id: impl Into<Id>, label: impl Into<String>, items: Menu<Id>) -> Self {
        self.with(MenuItem::split(id, label, items))
    }

    /// Appends a separator.
    pub fn separator(self) -> Self {
        self.with(MenuItem::separator())
    }

    /// Appends an item in chained builder style.
    pub fn with(mut self, item: impl Into<MenuItem<Id>>) -> Self {
        self.0.push(item.into());
        self
    }

    /// Appends a separator in chained builder style.
    pub fn with_separator(mut self) -> Self {
        self.0.push(MenuItem::separator());
        self
    }

    /// Appends a mutually exclusive group of `RadioMenuFlyoutItem` entries, marking the entry
    /// matching `selected` with `\u{E915}`.
    pub fn with_radio_group<S, I>(mut self, options: I, selected: &Id) -> Self
    where
        Id: PartialEq,
        S: Into<String>,
        I: IntoIterator<Item = (Id, S)>,
    {
        for (id, label) in options {
            let is_selected = &id == selected;
            self.0.push(MenuItem::radio(id, label, is_selected).into());
        }
        self
    }

    /// Appends an item mutably (handy for conditional items).
    pub fn push(&mut self, item: impl Into<MenuItem<Id>>) -> &mut Self {
        self.0.push(item.into());
        self
    }

    /// Appends a separator mutably.
    pub fn push_separator(&mut self) -> &mut Self {
        self.0.push(MenuItem::separator());
        self
    }

    /// Converts into the underlying `Vec<MenuItem<Id>>`.
    pub fn into_vec(self) -> Vec<MenuItem<Id>> {
        self.0
    }
}

impl<Id> Deref for Menu<Id> {
    type Target = [MenuItem<Id>];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<Id> AsRef<[MenuItem<Id>]> for Menu<Id> {
    fn as_ref(&self) -> &[MenuItem<Id>] {
        &self.0
    }
}

impl<Id> From<Menu<Id>> for Vec<MenuItem<Id>> {
    fn from(menu: Menu<Id>) -> Self {
        menu.0
    }
}

impl<Id, T: Into<MenuItem<Id>>> FromIterator<T> for Menu<Id> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().map(Into::into).collect())
    }
}

impl<Id, T: Into<MenuItem<Id>>> Extend<T> for Menu<Id> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.0.extend(iter.into_iter().map(Into::into));
    }
}

impl<Id> IntoIterator for Menu<Id> {
    type Item = MenuItem<Id>;
    type IntoIter = std::vec::IntoIter<MenuItem<Id>>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Non-generic internal representation used by the rendering and Win32 popup engine so
/// `ContextMenu<Id>` incurs zero monomorphization bloat across different ID types.
#[derive(Clone, Debug)]
pub(crate) enum InternalItem {
    Action {
        slot_id: usize,
        label: String,
        icon: Option<MenuIcon>,
        shortcut: Option<String>,
        check: CheckState,
        enabled: bool,
        accent: bool,
    },
    Submenu {
        label: String,
        icon: Option<MenuIcon>,
        items: Vec<InternalItem>,
        enabled: bool,
        accent: bool,
    },
    Split {
        slot_id: usize,
        label: String,
        icon: Option<MenuIcon>,
        items: Vec<InternalItem>,
        enabled: bool,
        accent: bool,
    },
    Separator,
}

pub(crate) fn lower_items<Id: Clone>(items: &[MenuItem<Id>]) -> (Vec<InternalItem>, Vec<Id>) {
    let mut ids = Vec::new();
    let lowered = lower_items_into(items, &mut ids);
    (lowered, ids)
}

fn lower_items_into<Id: Clone>(items: &[MenuItem<Id>], ids: &mut Vec<Id>) -> Vec<InternalItem> {
    items
        .iter()
        .map(|item| match &item.0 {
            MenuItemKind::Action {
                id,
                label,
                icon,
                shortcut,
                check,
                enabled,
                accent,
            } => {
                let slot_id = ids.len();
                ids.push(id.clone());
                InternalItem::Action {
                    slot_id,
                    label: label.clone(),
                    icon: icon.clone(),
                    shortcut: shortcut.clone(),
                    check: *check,
                    enabled: *enabled,
                    accent: *accent,
                }
            }
            MenuItemKind::Submenu {
                label,
                icon,
                items,
                enabled,
                accent,
            } => InternalItem::Submenu {
                label: label.clone(),
                icon: icon.clone(),
                items: lower_items_into(items, ids),
                enabled: *enabled,
                accent: *accent,
            },
            MenuItemKind::Split {
                id,
                label,
                icon,
                items,
                enabled,
                accent,
            } => {
                let slot_id = ids.len();
                ids.push(id.clone());
                InternalItem::Split {
                    slot_id,
                    label: label.clone(),
                    icon: icon.clone(),
                    items: lower_items_into(items, ids),
                    enabled: *enabled,
                    accent: *accent,
                }
            }
            MenuItemKind::Separator => InternalItem::Separator,
        })
        .collect()
}
