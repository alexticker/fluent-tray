//! Submenu positioning, focus tracking and dismissal of a popup chain.

use super::*;

pub(super) fn root_of(mut hwnd: HWND) -> HWND {
    for _ in 0..MAX_CASCADE_DEPTH {
        let Some(parent) = with_menu(hwnd, |m| m.parent_hwnd).flatten() else {
            break;
        };
        hwnd = parent;
    }
    hwnd
}

pub(super) fn deepest_visible(mut hwnd: HWND) -> HWND {
    for _ in 0..MAX_CASCADE_DEPTH {
        let next = with_menu(hwnd, |m| {
            m.child_hwnd
                .filter(|&ch| with_menu(ch, |c| c.visible).unwrap_or(false))
        })
        .flatten();
        match next {
            Some(ch) => hwnd = ch,
            None => break,
        }
    }
    hwnd
}

fn sync_hook_chain(any_hwnd: HWND) {
    let root = root_of(any_hwnd);
    let mut entries = Vec::with_capacity(MAX_CASCADE_DEPTH);
    let mut cur = Some(root);
    while let Some(h) = cur
        && entries.len() < MAX_CASCADE_DEPTH
    {
        let info = with_menu(h, |m| (m.visible, m.pad.as_tuple(), m.child_hwnd));
        let Some((visible, pad, child)) = info else {
            break;
        };
        if !visible {
            break;
        }
        entries.push((h, pad));
        cur = child;
    }
    set_chain(root, &entries);
}

pub(super) fn close_child_cascade(parent_hwnd: HWND) {
    let info = with_menu_mut(parent_hwnd, |m| {
        let prev_sub = m.open_sub.take();
        m.pending_sub = None;
        m.aim_anchor = None;
        if let Some(t) = prev_sub
            && m.hover != Some(t)
        {
            let _ = m.comp.clear_target_highlight(t);
        }
        m.child_hwnd
    });
    if let Some(Some(child)) = info {
        close_child_cascade(child);
        uia::clear_pending(child);
        with_menu_mut(child, |c| {
            if c.visible {
                c.comp.hide_popup();
            }
            c.visible = false;
            c.hover = None;
            c.pressed = None;
            c.aim_anchor = None;
            c.last_mouse_screen = None;
            c.tracking = false;
        });
        cancel_timers(child);
        unsafe {
            let _ = ShowWindow(child, SW_HIDE);
        }
        sync_hook_chain(parent_hwnd);
        sync_selection_flag(parent_hwnd);
        publish_uia(parent_hwnd);
    }
}

pub(super) fn open_submenu_for_row(parent_hwnd: HWND, row_idx: usize, select_first: bool) {
    let ctx = with_menu(parent_hwnd, |m| {
        if !m.visible || m.depth + 1 >= MAX_CASCADE_DEPTH {
            return None;
        }
        let row = *m.layout.rows.get(row_idx)?;
        if !row.enabled || !row.kind.has_submenu() {
            return None;
        }
        let sub_items = match m.items.get(row.entry_idx)? {
            InternalItem::Submenu {
                items,
                enabled: true,
                ..
            }
            | InternalItem::Split {
                items,
                enabled: true,
                ..
            } if !items.is_empty() => items.clone(),
            _ => return None,
        };
        Some((
            sub_items,
            m.submenu_target_for_row(row_idx),
            m.child_hwnd,
            m.depth + 1,
            m.dark,
            m.high_contrast,
            m.transparency,
            m.rtl,
            m.density,
            m.max_width,
            m.open_duration,
            m.scale,
            (
                m.card_x,
                m.card_y,
                m.card_x + m.card_pw,
                m.card_y + m.card_ph,
            ),
            ((row.top - m.scroll_y) * m.scale).round() as i32,
            Rc::clone(&m.on_event),
        ))
    })
    .flatten();

    let Some((
        sub_items,
        sub_target,
        existing_child,
        child_depth,
        dark,
        high_contrast,
        transparency,
        rtl,
        density,
        max_width,
        open_duration,
        scale,
        parent_card,
        row_top_px,
        on_event,
    )) = ctx
    else {
        return;
    };

    let child_hwnd = match existing_child {
        Some(ch) => ch,
        None => {
            match create_menu_window(
                Some(parent_hwnd),
                Some(parent_hwnd),
                child_depth,
                on_event.clone(),
            ) {
                Ok(ch) => {
                    with_menu_mut(parent_hwnd, |m| {
                        m.child_hwnd = Some(ch);
                    });
                    ch
                }
                Err(e) => return on_event(InternalEvent::Error(e)),
            }
        }
    };

    close_child_cascade(child_hwnd);

    with_menu_mut(parent_hwnd, |m| {
        if let Some(old) = m.open_sub
            && old != sub_target
            && m.hover != Some(old)
        {
            let _ = m.comp.clear_target_highlight(old);
        }
        m.open_sub = Some(sub_target);
        m.pending_sub = None;
        m.aim_anchor = m.last_mouse_screen.or_else(|| {
            let mut pt = POINT::default();
            unsafe { GetCursorPos(&mut pt) }.ok().map(|()| pt)
        });
        let _ = m.comp.update_highlight(
            m.hover.or(Some(sub_target)),
            m.hover,
            m.pressed,
            m.open_sub,
            m.dark,
            m.high_contrast,
        );
    });

    let mut hover_slot = None;
    let child_plan = with_menu_mut(child_hwnd, |c| {
        c.dark = dark;
        c.high_contrast = high_contrast;
        c.transparency = transparency;
        c.rtl = rtl;
        c.density = density;
        c.max_width = max_width;
        c.open_duration = open_duration;
        c.passive = true;

        let layout = layout_items(&sub_items, density);
        let dip_w = measure_menu_width(
            &c.renderer.dwrite,
            &c.renderer.body,
            &c.renderer.accel,
            &sub_items,
            &layout,
            max_width,
        );
        let first_row_top_px = ((content_top_inset() + 2.0) * scale).round() as i32;
        let anchor = POINT {
            x: (parent_card.0 + parent_card.2) / 2,
            y: parent_card.1 + row_top_px,
        };
        let (mon, _, _) = monitor_metrics_at(anchor);
        let margin = (12.0 * scale).round() as i32;
        let avail_h_px = (mon.3 - mon.1 - margin * 2).max(120);
        let card_pw = (dip_w * scale).round() as i32;
        let card_ph = ((layout.dip_h * scale).round() as i32)
            .min(avail_h_px)
            .max(1);
        let viewport_dip_h = card_ph as f32 / scale.max(0.5);
        let max_scroll_y = (layout.dip_h - viewport_dip_h).max(0.0);
        let pad = ShadowPadding::for_scale(scale);
        let overlap_px = (SUBMENU_OVERLAP_DIP * scale).round() as i32;
        let (card_x, card_y, open_up) = place_submenu_px(
            parent_card,
            row_top_px,
            first_row_top_px,
            (card_pw, card_ph),
            mon,
            margin,
            overlap_px,
            rtl,
        );

        c.dip_w = dip_w;
        c.items = sub_items;
        c.layout = layout;
        c.uia_gen = uia::next_generation();
        c.scale = scale;
        c.pad = pad;
        c.card_x = card_x;
        c.card_y = card_y;
        c.card_pw = card_pw;
        c.card_ph = card_ph;
        c.scroll_y = 0.0;
        c.max_scroll_y = max_scroll_y;
        c.hover = if select_first {
            c.layout
                .rows
                .iter()
                .position(|r| r.enabled)
                .map(|idx| c.default_target_for_row(idx))
        } else {
            None
        };
        c.pressed = None;
        c.open_sub = None;
        c.pending_sub = None;
        c.aim_anchor = None;
        c.last_mouse_screen = None;
        c.tracking = false;
        c.visible = true;

        c.prepare_with_recovery(open_up)?;
        if let Some(first) = c.hover {
            let _ = c
                .comp
                .update_highlight(None, Some(first), None, None, c.dark, c.high_contrast);
            hover_slot = Some(c.hovered_slot());
        }

        Ok((
            card_x - pad.x,
            card_y - pad.top,
            card_pw + pad.x * 2,
            card_ph + pad.top + pad.bottom,
        ))
    });

    let display = child_plan
        .ok_or_else(unavailable)
        .and_then(|plan| plan)
        .and_then(|(win_x, win_y, win_w, win_h)| {
            cancel_timers(child_hwnd);
            unsafe {
                SetWindowPos(
                    child_hwnd,
                    Some(HWND_TOPMOST),
                    win_x,
                    win_y,
                    win_w,
                    win_h,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )
                .map_err(|e| Error::from_win(ErrorKind::MenuUnavailable, e))?;
                let _ = ShowWindow(child_hwnd, SW_SHOWNOACTIVATE);
            }
            Ok(())
        });
    if let Err(e) = display {
        close_child_cascade(parent_hwnd);
        on_event(InternalEvent::Error(e));
        return;
    }
    sync_hook_chain(parent_hwnd);
    sync_selection_flag(child_hwnd);
    publish_uia(parent_hwnd);
    publish_uia(child_hwnd);
    if let Some(slot) = hover_slot {
        emit_hover_if_changed(child_hwnd, slot);
    }
}

pub(super) fn hide_cascade(any_hwnd: HWND, selected_slot: Option<usize>) {
    close_root(
        any_hwnd,
        Some(selected_slot.map_or(InternalEvent::Dismissed, InternalEvent::Selected)),
    );
}

/// A failed presentation must clean up its visual tree without emitting a second dismissal.
pub(super) fn close_root(any_hwnd: HWND, event: Option<InternalEvent>) {
    let root = root_of(any_hwnd);
    close_child_cascade(root);
    cancel_timers(root);
    uia::clear_pending(root);

    let pending = with_menu_mut(root, |m| {
        if !m.visible {
            return None;
        }
        m.comp.hide_popup();
        m.visible = false;
        m.hover = None;
        m.last_hovered_slot = None;
        m.pressed = None;
        m.open_sub = None;
        m.pending_sub = None;
        m.aim_anchor = None;
        m.last_mouse_screen = None;
        m.tracking = false;
        set_selection(false);
        Some((m.hwnd, m.hooks.take(), Rc::clone(&m.on_event)))
    })
    .flatten();

    if let Some((hwnd, hooks, on_event)) = pending {
        drop(hooks);
        unsafe {
            if matches!(event, Some(InternalEvent::Selected(_))) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            NotifyWinEvent(
                EVENT_SYSTEM_MENUPOPUPEND,
                hwnd,
                OBJID_WINDOW.0,
                CHILDID_SELF as i32,
            );
        }
        if let Some(event) = event {
            on_event(event);
        }
    }
}
