//! Win32 owner windows, monitor geometry, frame presentation and teardown.

use super::*;

pub(super) fn show_internal(
    hwnd: HWND,
    cursor: POINT,
    items: Vec<InternalItem>,
    anchor: MenuAnchor,
    style: MenuStyle,
) -> Result<()> {
    close_child_cascade(hwnd);

    let plan = with_menu_mut(hwnd, |m| {
        let high_contrast = system_high_contrast();
        let dark = match style.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => system_dark(),
        };
        let transparency = supports_host_backdrop()
            && match style.background {
                Background::System => system_transparency_enabled(),
                Background::Solid => false,
                Background::Acrylic => true,
            }
            && !high_contrast;
        let rtl = match style.flow_direction {
            FlowDirection::LeftToRight => false,
            FlowDirection::RightToLeft => true,
            FlowDirection::System => system_rtl(),
        };
        let density = style.density;
        let max_width = style.max_width;
        let passive = anchor.passive;

        m.open_duration = style.open_duration;
        m.dark = dark;
        m.high_contrast = high_contrast;
        m.transparency = transparency;
        m.rtl = rtl;
        m.density = density;
        m.max_width = max_width;
        m.passive = passive;

        let layout = layout_items(&items, density);
        let dip_w = measure_menu_width(
            &m.renderer.dwrite,
            &m.renderer.body,
            &m.renderer.accel,
            &items,
            &layout,
            max_width,
        );

        let (mon, work, scale) = monitor_metrics_at(cursor);
        let pad = ShadowPadding::for_scale(scale);
        let margin = (12.0 * scale).round() as i32;
        let avail_h_px = match anchor.placement {
            Placement::Taskbar => (work.3 - work.1 - margin * 2).max(120),
            Placement::Cursor | Placement::Rect(_) => (mon.3 - mon.1 - margin * 2).max(120),
        };
        let content_ph = (layout.dip_h * scale).round() as i32;
        let card_pw = (dip_w * scale).round() as i32;
        let card_ph = content_ph.min(avail_h_px).max(1);
        let viewport_dip_h = card_ph as f32 / scale.max(0.5);
        let max_scroll_y = (layout.dip_h - viewport_dip_h).max(0.0);

        m.dip_w = dip_w;
        m.items = items;
        m.layout = layout;
        m.uia_gen = uia::next_generation();
        m.scroll_y = 0.0;
        m.max_scroll_y = max_scroll_y;
        m.hover = None;
        m.last_hovered_slot = None;
        m.pressed = None;
        m.open_sub = None;
        m.pending_sub = None;
        m.aim_anchor = None;
        m.last_mouse_screen = None;
        m.tracking = false;
        set_selection(false);

        let (card_x, card_y, open_up) = match anchor.placement {
            Placement::Cursor => {
                place_menu_px((cursor.x, cursor.y), (card_pw, card_ph), mon, margin)
            }
            Placement::Rect(rect) => place_rect_menu_px(rect, (card_pw, card_ph), mon, margin),
            Placement::Taskbar => {
                place_taskbar_menu_px((cursor.x, cursor.y), (card_pw, card_ph), mon, work, margin)
            }
        };

        m.scale = scale;
        m.pad = pad;
        m.card_x = card_x;
        m.card_y = card_y;
        m.card_pw = card_pw;
        m.card_ph = card_ph;
        m.visible = true;

        m.prepare_with_recovery(open_up)?;
        Ok((
            m.hwnd,
            passive,
            pad.as_tuple(),
            card_x - pad.x,
            card_y - pad.top,
            card_pw + pad.x * 2,
            card_ph + pad.top + pad.bottom,
            m.hooks.take(),
        ))
    })
    .ok_or_else(unavailable)??;

    let (hwnd, passive, pad, win_x, win_y, win_w, win_h, old_hooks) = plan;
    drop(old_hooks);
    cancel_timers(hwnd);
    set_noactivate(hwnd, passive);
    let mut need_hooks = passive;
    unsafe {
        if !passive {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        let swp_flags = if passive {
            SWP_SHOWWINDOW | SWP_NOACTIVATE
        } else {
            SWP_SHOWWINDOW
        };
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            win_x,
            win_y,
            win_w,
            win_h,
            swp_flags,
        )
        .map_err(|e| Error::from_win(ErrorKind::MenuUnavailable, e))?;
        let _ = ShowWindow(hwnd, if passive { SW_SHOWNOACTIVATE } else { SW_SHOW });
        if !passive {
            let _ = SetForegroundWindow(hwnd);
            if GetForegroundWindow() != hwnd {
                need_hooks = true;
            }
        }
        NotifyWinEvent(
            EVENT_SYSTEM_MENUPOPUPSTART,
            hwnd,
            OBJID_WINDOW.0,
            CHILDID_SELF as i32,
        );
    }
    publish_uia(hwnd);
    if need_hooks {
        let hooks = ActiveHooks::install(hwnd, pad);
        with_menu_mut(hwnd, |m| {
            if m.visible {
                m.hooks = Some(hooks);
            } else {
                drop(hooks);
            }
        });
    }
    Ok(())
}

pub(super) fn create_menu_window(
    owner: Option<HWND>,
    parent_hwnd: Option<HWND>,
    depth: usize,
    on_event: EventDispatch,
) -> Result<HWND> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map_err(|e| Error::from_win(ErrorKind::WindowCreation, e))?
        .into();
    let class = w!("FluentTray.MenuFlyout");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(menu_proc),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: Default::default(),
        lpszClassName: class,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };

    let mut ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
    if parent_hwnd.is_some() {
        ex_style |= WS_EX_NOACTIVATE;
    }

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class,
            w!("FluentTrayMenu"),
            WS_POPUP,
            0,
            0,
            200,
            100,
            owner,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|e| Error::from_win(ErrorKind::WindowCreation, e))?;

    if supports_host_backdrop() {
        let enable_backdrop = BOOL::from(true);
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&raw const enable_backdrop).cast(),
                size_of::<BOOL>() as u32,
            )
        };
    }

    match create_state(hwnd, parent_hwnd, depth, on_event) {
        Ok(state) => {
            MENUS.with(|map| {
                map.borrow_mut().insert(hwnd.0 as isize, state);
            });
            Ok(hwnd)
        }
        Err(err) => {
            let _ = unsafe { DestroyWindow(hwnd) };
            Err(Error::from_win(ErrorKind::Graphics, err))
        }
    }
}

pub(super) fn destroy_cascade(hwnd: HWND) {
    let child = with_menu_mut(hwnd, |m| m.child_hwnd.take()).flatten();
    if let Some(ch) = child {
        destroy_cascade(ch);
    }
    let removed = MENUS.with(|map| map.borrow_mut().remove(&(hwnd.0 as isize)));
    if let Some(mut m) = removed {
        cancel_timers(m.hwnd);
        drop(m.hooks.take());
        unsafe {
            let _ = DestroyWindow(m.hwnd);
        }
    }
}

fn create_state(
    hwnd: HWND,
    parent_hwnd: Option<HWND>,
    depth: usize,
    on_event: EventDispatch,
) -> windows_core::Result<MenuState> {
    let comp = CompPipeline::create(hwnd)?;
    let renderer = MenuRenderer::create(comp.d2d_factory()?)?;
    Ok(MenuState {
        hwnd,
        parent_hwnd,
        child_hwnd: None,
        depth,
        uia_gen: uia::next_generation(),
        renderer,
        comp,
        dark: system_dark(),
        high_contrast: false,
        transparency: supports_host_backdrop(),
        rtl: false,
        density: Density::Compact,
        max_width: crate::menu::layout::MAX_W,
        passive: parent_hwnd.is_some(),
        scale: 1.0,
        pad: ShadowPadding::for_scale(1.0),
        card_x: 0,
        card_y: 0,
        card_pw: 200,
        card_ph: 100,
        dip_w: MIN_W,
        scroll_y: 0.0,
        max_scroll_y: 0.0,
        items: Vec::new(),
        layout: layout_items(&[], Density::Compact),
        hover: None,
        last_hovered_slot: None,
        pressed: None,
        open_sub: None,
        pending_sub: None,
        aim_anchor: None,
        last_mouse_screen: None,
        tracking: false,
        visible: false,
        hooks: None,
        on_event,
        open_duration: MenuStyle::default().open_duration,
    })
}

type RectTuple = (i32, i32, i32, i32);

pub(super) fn monitor_metrics_at(cursor: POINT) -> (RectTuple, RectTuple, f32) {
    let hmon = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mon, work) = if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
        (
            (
                mi.rcMonitor.left,
                mi.rcMonitor.top,
                mi.rcMonitor.right,
                mi.rcMonitor.bottom,
            ),
            (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            ),
        )
    } else {
        ((0, 0, 1920, 1080), (0, 0, 1920, 1040))
    };
    let (mut dx, mut dy) = (96u32, 96u32);
    let scale = if unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_ok()
        && dx >= 96
    {
        dx as f32 / 96.0
    } else {
        1.0
    };
    (mon, work, scale)
}

fn set_noactivate(hwnd: HWND, passive: bool) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_NOACTIVATE.0 as isize;
        let next = if passive { style | bit } else { style & !bit };
        if next != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

pub(super) fn cancel_timers(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID);
        let _ = KillTimer(Some(hwnd), SUBMENU_CLOSE_TIMER_ID);
    }
}
