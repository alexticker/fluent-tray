//! Win32 popup lifecycle, automatic COM STA initialization, cascading submenus,
//! `SplitMenuFlyoutItem`, Right-to-Left mirroring, vertical `ScrollViewer`, UI Automation,
//! event-driven, blocking and async selection on a single-threaded [`ContextMenu`], and thread-safe
//! `Send + Sync` [`ThreadedMenu`].

mod cascade;
mod hooks;
mod input;
#[cfg(test)]
mod tests;
mod threaded;
mod window;

use super::{
    Background, CheckState, Density, FlowDirection, InternalItem, MenuAnchor, MenuEvent, MenuItem,
    MenuStyle, Placement, Theme,
    layout::{
        MIN_W, MenuLayout, RowKind, SPLIT_CHEVRON_W, SUBMENU_OVERLAP_DIP, ShadowPadding,
        content_top_inset, item_left_edge, layout_items, measure_menu_width, place_menu_px,
        place_rect_menu_px, place_submenu_px, place_taskbar_menu_px,
    },
    lower_items,
    render::composition::{self, CompPipeline, HitTarget, HitZone},
    render::{DrawParams, MenuRenderer},
    theme::{
        supports_host_backdrop, system_dark, system_high_contrast, system_menu_show_delay_ms,
        system_rtl, system_transparency_enabled,
    },
    uia::{self, ItemRole, UiaItem, UiaRequest, WM_MENU_UIA},
};
use crate::{Error, ErrorKind, Result, channel};
use cascade::{close_child_cascade, deepest_visible, hide_cascade, open_submenu_for_row, root_of};
use hooks::{
    ActiveHooks, MAX_CASCADE_DEPTH, WM_MENU_DISMISS, WM_MENU_KEY, modifier_key_down, set_chain,
    set_selection,
};
#[cfg(test)]
use input::handle_key;
use input::{menu_proc, row_slot_id};
use std::{cell::RefCell, collections::HashMap, mem::size_of, rc::Rc};
pub use threaded::ThreadedMenu;
use window::{
    cancel_timers, create_menu_window, destroy_cascade, monitor_metrics_at, show_internal,
};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, S_FALSE, S_OK, WPARAM},
    Graphics::{
        Direct2D::Common::D2D_RECT_F,
        Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute},
        Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            ScreenToClient,
        },
    },
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Accessibility::NotifyWinEvent,
        Controls::WM_MOUSELEAVE,
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetThreadDpiAwarenessContext,
        },
        Input::KeyboardAndMouse::{
            TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
            VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
        },
        WindowsAndMessaging::*,
    },
};
use windows_core::{BOOL, w};

const SUBMENU_OPEN_TIMER_ID: usize = 1;
const SUBMENU_CLOSE_TIMER_ID: usize = 2;

type EventDispatch = Rc<dyn Fn(InternalEvent)>;

enum InternalEvent {
    Selected(usize),
    Hovered(Option<usize>),
    Dismissed,
    Error(Error),
    Destroyed,
}

struct ComStaGuard {
    should_uninit: bool,
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // Release all thread-local COM/WinRT objects BEFORE `CoUninitialize()` tears down the
            // apartment (TLS destructors run in registration order, so `THREAD_COM` would otherwise
            // uninitialize COM before `MENUS` and `THREAD_DQ` drop).
            let leftover = MENUS
                .try_with(|map| std::mem::take(&mut *map.borrow_mut()))
                .ok();
            drop(leftover);
            composition::shutdown_thread_dispatcher_queue();
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
   /// Automatically initializes COM STA once per UI thread and balances `CoUninitialize` on
   /// thread exit for every successful `CoInitializeEx` (`S_OK` or `S_FALSE`).
   static THREAD_COM: RefCell<Option<ComStaGuard>> = const { RefCell::new(None) };

   /// Per-HWND state map on the owning Win32 thread so multiple [`ContextMenu`] instances and
   /// nested submenu popups coexist safely without overwriting each other.
   static MENUS: RefCell<HashMap<isize, MenuState>> = RefCell::new(HashMap::new());
}

fn ensure_com_sta() -> Result<()> {
    // Pin COM/WinRT runtime lifetime for the process via `CoIncrementMTAUsage` so that when a
    // transient STA thread (e.g. `ThreadedMenu` or a unit test worker) exits and calls
    // `CoUninitialize()`, Windows never unloads `wintypes.dll` / WinRT factories still held in
    // `windows-rs`'s process-global `FactoryCache`.
    static MTA_ANCHOR: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    MTA_ANCHOR.get_or_init(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });

    THREAD_COM.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.is_some() {
            return Ok(());
        }
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            *guard = Some(ComStaGuard {
                should_uninit: true,
            });
            Ok(())
        } else {
            Err(Error::from_win(
                ErrorKind::ComInit,
                windows_core::Error::from_hresult(hr),
            ))
        }
    })
}

struct MenuState {
    hwnd: HWND,
    parent_hwnd: Option<HWND>,
    child_hwnd: Option<HWND>,
    depth: usize,
    uia_gen: i32,
    renderer: MenuRenderer,
    comp: CompPipeline,
    dark: bool,
    high_contrast: bool,
    transparency: bool,
    rtl: bool,
    density: Density,
    max_width: f32,
    passive: bool,
    scale: f32,
    pad: ShadowPadding,
    card_x: i32,
    card_y: i32,
    card_pw: i32,
    card_ph: i32,
    dip_w: f32,
    scroll_y: f32,
    max_scroll_y: f32,
    items: Vec<InternalItem>,
    layout: MenuLayout,
    hover: Option<HitTarget>,
    /// Tracked on the root window of a cascade so out-of-order `WM_MOUSELEAVE` never clobbers
    /// hover transitions between parent and child popups.
    last_hovered_slot: Option<usize>,
    pressed: Option<HitTarget>,
    open_sub: Option<HitTarget>,
    pending_sub: Option<HitTarget>,
    aim_anchor: Option<POINT>,
    last_mouse_screen: Option<POINT>,
    tracking: bool,
    visible: bool,
    hooks: Option<ActiveHooks>,
    on_event: EventDispatch,
    open_duration: std::time::Duration,
}

fn with_menu<R>(hwnd: HWND, f: impl FnOnce(&MenuState) -> R) -> Option<R> {
    MENUS.with(|map| map.borrow().get(&(hwnd.0 as isize)).map(f))
}

fn with_menu_mut<R>(hwnd: HWND, f: impl FnOnce(&mut MenuState) -> R) -> Option<R> {
    MENUS.with(|map| map.borrow_mut().get_mut(&(hwnd.0 as isize)).map(f))
}

type SelectCallback<Id> = Rc<dyn Fn(Id)>;
type EventCallback<Id> = Rc<dyn Fn(MenuEvent<Id>)>;
type DismissCallback = Rc<dyn Fn()>;

/// Builder for single-threaded [`ContextMenu`].
pub struct ContextMenuBuilder<Id = String> {
    owner_hwnd: Option<isize>,
    style: MenuStyle,
    on_select: Option<SelectCallback<Id>>,
    on_dismiss: Option<DismissCallback>,
    on_event: Option<EventCallback<Id>>,
}

impl<Id> Default for ContextMenuBuilder<Id> {
    fn default() -> Self {
        Self {
            owner_hwnd: None,
            style: MenuStyle::default(),
            on_select: None,
            on_dismiss: None,
            on_event: None,
        }
    }
}

impl<Id: Clone + 'static> ContextMenuBuilder<Id> {
    /// Set the appearance for all presentations, including submenus.
    pub fn style(mut self, style: MenuStyle) -> Self {
        self.style = style;
        self
    }

    /// Associates the popup with an owning Win32 window handle (`HWND` cast to `isize`).
    pub fn owner_hwnd(mut self, hwnd: isize) -> Self {
        self.owner_hwnd = (hwnd != 0).then_some(hwnd);
        self
    }

    /// Registers the handler called with the owned `Id` when the user activates an item
    /// (including inside nested submenus).
    pub fn on_select(mut self, f: impl Fn(Id) + 'static) -> Self {
        self.on_select = Some(Rc::new(f));
        self
    }

    /// Registers the handler called whenever the menu closes without selecting an item (click
    /// outside, `Esc`, focus loss, or [`ContextMenu::hide`]).
    pub fn on_dismiss(mut self, f: impl Fn() + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(f));
        self
    }

    /// Registers a unified [`MenuEvent`] handler for selections, hover changes, dismissals and errors.
    pub fn on_event(mut self, f: impl Fn(MenuEvent<Id>) + 'static) -> Self {
        self.on_event = Some(Rc::new(f));
        self
    }

    /// Initializes COM STA (if not already initialized), the Win32 popup, and Direct2D / Windows
    /// Composition resources on the calling thread.
    pub fn build(self) -> Result<ContextMenu<Id>> {
        ensure_com_sta()?;

        let active_ids: Rc<RefCell<Vec<Id>>> = Rc::new(RefCell::new(Vec::new()));
        let pending = Rc::new(RefCell::new(None));
        let waiting = pending.clone();
        let ids_ref = Rc::clone(&active_ids);
        let select_cb = self.on_select;
        let dismiss_cb = self.on_dismiss;
        let event_cb = self.on_event;

        let dispatch: EventDispatch = Rc::new(move |ev| match ev {
            InternalEvent::Selected(slot) => {
                let id = ids_ref.borrow().get(slot).cloned();
                complete(&waiting, Ok(id.clone()));
                if let Some(id) = id {
                    if let Some(cb) = event_cb.as_ref() {
                        cb(MenuEvent::Selected(id.clone()));
                    }
                    if let Some(cb) = select_cb.as_ref() {
                        cb(id);
                    }
                }
            }
            InternalEvent::Hovered(slot) => {
                if let Some(cb) = event_cb.as_ref() {
                    let id = slot.and_then(|s| ids_ref.borrow().get(s).cloned());
                    cb(MenuEvent::Hovered(id));
                }
            }
            InternalEvent::Destroyed => complete(&waiting, Err(unavailable())),
            InternalEvent::Error(error) => {
                if let Some(cb) = &event_cb {
                    cb(MenuEvent::Error(error));
                }
            }
            InternalEvent::Dismissed => {
                complete(&waiting, Ok(None));
                if let Some(cb) = event_cb.as_ref() {
                    cb(MenuEvent::Dismissed);
                }
                if let Some(cb) = dismiss_cb.as_ref() {
                    cb();
                }
            }
        });

        let owner = self.owner_hwnd.map(|raw| HWND(raw as *mut _));
        let hwnd = create_menu_window(owner, None, 0, dispatch)?;
        Ok(ContextMenu {
            hwnd,
            active_ids,
            pending,
            style: self.style,
        })
    }
}

/// Standalone Fluent-style `DesktopAcrylic` context menu bound to the calling Win32 thread.
///
/// Generic over item ID type `Id` (defaults to `String`, or use any custom `Clone + 'static`
/// enum for zero-string-matching dispatch). For a `Send + Sync` handle callable from any thread
/// without running your own Win32 message loop, see [`ThreadedMenu`].
pub struct ContextMenu<Id = String> {
    hwnd: HWND,
    active_ids: Rc<RefCell<Vec<Id>>>,
    pending: Pending<Id>,
    style: MenuStyle,
}

type Reply<Id> = channel::Sender<Result<Option<Id>>>;
type Pending<Id> = Rc<RefCell<Option<Reply<Id>>>>;

fn unavailable() -> Error {
    Error::custom(
        ErrorKind::MenuUnavailable,
        "Menu window or UI thread is no longer available",
    )
}

fn complete<Id>(pending: &Pending<Id>, result: Result<Option<Id>>) {
    let reply = pending.borrow_mut().take();
    if let Some(reply) = reply {
        reply.send(result);
    }
}

fn validate_items<Id>(items: &[MenuItem<Id>]) -> Result<()> {
    if items.is_empty() {
        return Err(Error::custom(
            ErrorKind::InvalidInput,
            "Cannot show an empty menu",
        ));
    }
    Ok(())
}

impl<Id: Clone + 'static> ContextMenu<Id> {
    /// Starts configuring a [`ContextMenu`] with owner window and event callbacks.
    pub fn builder() -> ContextMenuBuilder<Id> {
        ContextMenuBuilder::default()
    }

    /// Shorthand for `ContextMenu::builder().on_select(on_select).build()`.
    pub fn new(on_select: impl Fn(Id) + 'static) -> Result<Self> {
        Self::builder().on_select(on_select).build()
    }

    #[cfg(all(test, feature = "tray"))]
    pub(crate) fn activate_first_for_test(&self) {
        handle_key(self.hwnd, VK_HOME.0);
        handle_key(self.hwnd, VK_RETURN.0);
    }

    /// Returns `true` while this menu is currently visible on screen.
    pub fn is_visible(&self) -> bool {
        with_menu(self.hwnd, |m| m.visible).unwrap_or(false)
    }

    /// Update the style for the next presentation.
    pub fn set_style(&mut self, style: MenuStyle) {
        self.style = style;
    }

    /// Show without blocking. A new presentation completes any previous wait with `Ok(None)`.
    pub fn show(&self, items: &[MenuItem<Id>], anchor: impl Into<MenuAnchor>) -> Result<()> {
        self.present(items, anchor.into(), None)
    }

    fn present(
        &self,
        items: &[MenuItem<Id>],
        anchor: MenuAnchor,
        reply: Option<Reply<Id>>,
    ) -> Result<()> {
        let position = validate_items(items).and_then(|()| anchor.resolve());
        let p = match position {
            Ok(p) => p,
            Err(e) => {
                if let Some(reply) = reply {
                    reply.send(Err(e.clone()));
                }
                return Err(e);
            }
        };
        let (lowered, ids) = lower_items(items);
        complete(&self.pending, Ok(None));
        *self.pending.borrow_mut() = reply;
        *self.active_ids.borrow_mut() = ids;
        let result = show_internal(
            self.hwnd,
            POINT { x: p.x, y: p.y },
            lowered,
            anchor,
            self.style,
        );
        if let Err(e) = &result {
            complete(&self.pending, Err(e.clone()));
            cascade::close_root(self.hwnd, None);
        }
        result
    }

    /// Pump the calling Win32 thread until selection, dismissal or replacement.
    /// Registered callbacks still run. A quit message is reposted to the outer loop.
    pub fn show_blocking(
        &self,
        items: &[MenuItem<Id>],
        anchor: impl Into<MenuAnchor>,
    ) -> Result<Option<Id>> {
        let (tx, mut rx) = channel::channel();
        self.present(items, anchor.into(), Some(tx))?;
        let mut msg = MSG::default();
        loop {
            if let Some(outcome) = rx.try_recv() {
                return outcome;
            }
            if !self.is_visible() {
                return Err(unavailable());
            }
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0).0 };
            if ret == 0 {
                self.hide();
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
                return Ok(None);
            }
            if ret < 0 {
                let error = windows_core::Error::from_thread();
                cascade::close_root(self.hwnd, None);
                return Err(Error::from_win(ErrorKind::MenuUnavailable, error));
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Await selection while the caller's UI loop keeps dispatching Win32 messages.
    /// Dropping the future stops waiting and leaves the popup under caller control.
    pub async fn show_async(
        &self,
        items: &[MenuItem<Id>],
        anchor: impl Into<MenuAnchor>,
    ) -> Result<Option<Id>> {
        let (tx, mut rx) = channel::channel();
        self.present(items, anchor.into(), Some(tx))?;
        rx.recv().await.ok_or_else(unavailable)?
    }

    /// Hides the menu (and any open submenus). Fires `Dismissed` if the menu was visible.
    pub fn hide(&self) {
        hide_cascade(self.hwnd, None);
    }
}

impl<Id> Drop for ContextMenu<Id> {
    fn drop(&mut self) {
        destroy_cascade(self.hwnd);
    }
}

impl MenuState {
    fn prepare_with_recovery(&mut self, open_up: bool) -> Result<()> {
        if self.prepare_frame(open_up).is_err() {
            self.comp
                .recover_device()
                .map_err(|e| Error::from_win(ErrorKind::Graphics, e))?;
            self.renderer.reset_device_resources();
            self.prepare_frame(open_up)
                .map_err(|e| Error::from_win(ErrorKind::Graphics, e))?;
        }
        Ok(())
    }

    fn prepare_frame(&mut self, open_up: bool) -> windows_core::Result<()> {
        self.comp
            .ensure_surfaces(self.card_pw, self.card_ph, self.scale)?;
        self.comp.sync_row_highlights(
            &self.layout.rows,
            self.layout.item_h,
            self.dip_w,
            self.scroll_y,
            self.scale,
            self.dark,
            self.high_contrast,
            self.rtl,
        )?;
        self.redraw_content()?;
        self.comp.layout_and_animate(
            self.card_pw,
            self.card_ph,
            self.pad,
            self.scale,
            self.dark,
            self.high_contrast,
            self.transparency,
            open_up,
            self.open_duration,
        )
    }

    fn redraw_content(&mut self) -> windows_core::Result<()> {
        let Some(surf) = self.comp.content_surface().cloned() else {
            return Ok(());
        };
        self.renderer.draw(
            &surf,
            &DrawParams {
                items: &self.items,
                layout: &self.layout,
                dip_w: self.dip_w,
                card_pw: self.card_pw,
                card_ph: self.card_ph,
                scroll_y: self.scroll_y,
                max_scroll_y: self.max_scroll_y,
                scale: self.scale,
                dark: self.dark,
                high_contrast: self.high_contrast,
                rtl: self.rtl,
            },
        )
    }

    fn scroll_to(&mut self, next_y: f32) -> bool {
        if self.max_scroll_y <= 0.5 {
            return false;
        }
        let clamped = next_y.clamp(0.0, self.max_scroll_y);
        if (clamped - self.scroll_y).abs() > 0.05 {
            self.scroll_y = clamped;
            let _ = self.comp.set_scroll_offset(self.scroll_y, self.scale);
            let _ = self.redraw_content();
            true
        } else {
            false
        }
    }

    fn ensure_row_visible(&mut self, row_idx: usize) {
        if self.max_scroll_y <= 0.5 {
            return;
        }
        let Some(row) = self.layout.rows.get(row_idx) else {
            return;
        };
        let viewport_dip_h = self.card_ph as f32 / self.scale.max(0.5);
        let pad = content_top_inset();
        let row_top = row.top - pad;
        let row_bot = row.top + self.layout.item_h + pad;
        if row_top < self.scroll_y {
            let _ = self.scroll_to(row_top);
        } else if row_bot > self.scroll_y + viewport_dip_h {
            let _ = self.scroll_to(row_bot - viewport_dip_h);
        }
    }

    fn hovered_slot(&self) -> Option<usize> {
        self.hover.and_then(|t| row_slot_id(self, t.row))
    }

    fn default_target_for_row(&self, row_idx: usize) -> HitTarget {
        let zone = match self.layout.rows.get(row_idx).map(|r| r.kind) {
            Some(RowKind::Split) => HitZone::Primary,
            _ => HitZone::Full,
        };
        HitTarget { row: row_idx, zone }
    }

    fn submenu_target_for_row(&self, row_idx: usize) -> HitTarget {
        let zone = match self.layout.rows.get(row_idx).map(|r| r.kind) {
            Some(RowKind::Split) => HitZone::Secondary,
            _ => HitZone::Full,
        };
        HitTarget { row: row_idx, zone }
    }

    fn build_uia_snapshot(&self, visible_child: Option<HWND>) -> (D2D_RECT_F, Vec<UiaItem>) {
        let left_edge = item_left_edge();
        let item_x0 = self.pad.x as f32 + left_edge * self.scale;
        let item_x1 = self.pad.x as f32 + (self.dip_w - left_edge) * self.scale;
        let card_top = self.pad.top as f32;
        let card_bot = (self.pad.top + self.card_ph) as f32;
        let card_rect = D2D_RECT_F {
            left: self.pad.x as f32,
            top: card_top,
            right: (self.pad.x + self.card_pw) as f32,
            bottom: card_bot,
        };

        let items = self
            .layout
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row_idx, row)| {
                let item = self.items.get(row.entry_idx)?;
                let is_expanded = self.open_sub.is_some_and(|t| t.row == row_idx);
                let (name, accelerator, role, controlled) = match item {
                    InternalItem::Action {
                        label,
                        shortcut,
                        check,
                        ..
                    } => {
                        let role = match check {
                            CheckState::Checked => ItemRole::Toggle(true),
                            CheckState::Unchecked => ItemRole::Toggle(false),
                            CheckState::RadioSelected => ItemRole::Radio(true),
                            CheckState::RadioUnselected => ItemRole::Radio(false),
                            CheckState::None => ItemRole::Action,
                        };
                        (label.clone(), shortcut.clone(), role, None)
                    }
                    InternalItem::Submenu { label, .. } => (
                        label.clone(),
                        None,
                        ItemRole::Submenu {
                            expanded: is_expanded,
                        },
                        is_expanded.then_some(visible_child).flatten(),
                    ),
                    InternalItem::Split { label, .. } => (
                        label.clone(),
                        None,
                        ItemRole::Split {
                            expanded: is_expanded,
                        },
                        is_expanded.then_some(visible_child).flatten(),
                    ),
                    InternalItem::Separator => return None,
                };
                let y0 =
                    (card_top + (row.top - self.scroll_y) * self.scale).clamp(card_top, card_bot);
                let y1 = (card_top + (row.top + self.layout.item_h - self.scroll_y) * self.scale)
                    .clamp(card_top, card_bot);
                let rect_px = D2D_RECT_F {
                    left: item_x0,
                    top: y0,
                    right: item_x1,
                    bottom: y1,
                };
                Some(
                    UiaItem::new(
                        row_idx,
                        name,
                        accelerator,
                        role,
                        row.enabled,
                        self.hover.is_some_and(|t| t.row == row_idx),
                        rect_px,
                        self.uia_gen,
                    )
                    .with_controlled(controlled),
                )
            })
            .collect();
        (card_rect, items)
    }
}

fn visible_child_hwnd(hwnd: HWND) -> Option<HWND> {
    let ch = with_menu(hwnd, |m| m.child_hwnd).flatten()?;
    with_menu(ch, |c| c.visible).unwrap_or(false).then_some(ch)
}

fn build_uia_snapshot_for(hwnd: HWND) -> (D2D_RECT_F, Vec<UiaItem>) {
    let child = visible_child_hwnd(hwnd);
    with_menu(hwnd, |m| m.build_uia_snapshot(child)).unwrap_or_default()
}

fn publish_uia(hwnd: HWND) {
    uia::publish(hwnd, || build_uia_snapshot_for(hwnd));
}

fn emit_hover_if_changed(any_hwnd: HWND, next_slot: Option<usize>) {
    let root = root_of(any_hwnd);
    let cb = with_menu_mut(root, |r| {
        if next_slot != r.last_hovered_slot {
            r.last_hovered_slot = next_slot;
            Some(Rc::clone(&r.on_event))
        } else {
            None
        }
    })
    .flatten();
    if let Some(cb) = cb {
        cb(InternalEvent::Hovered(next_slot));
    }
}

fn any_cascade_hovered(any_hwnd: HWND) -> bool {
    let mut cur = Some(root_of(any_hwnd));
    for _ in 0..MAX_CASCADE_DEPTH {
        let Some(h) = cur else { break };
        let info = with_menu(h, |m| (m.visible, m.hover.is_some(), m.child_hwnd));
        let Some((visible, hovered, child)) = info else {
            break;
        };
        if !visible {
            break;
        }
        if hovered {
            return true;
        }
        cur = child;
    }
    false
}

fn sync_selection_flag(any_hwnd: HWND) {
    let active = deepest_visible(root_of(any_hwnd));
    let has_sel = with_menu(active, |m| m.visible && m.hover.is_some()).unwrap_or(false);
    set_selection(has_sel);
}
