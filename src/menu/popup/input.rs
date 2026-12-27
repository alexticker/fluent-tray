//! Window procedure, hit testing, keyboard navigation and accessibility requests.

use super::*;

fn hit_target_client(client_x: i32, client_y: i32, m: &MenuState) -> Option<HitTarget> {
    let cx = client_x - m.pad.x;
    let cy = client_y - m.pad.top;
    if cx < 0 || cy < 0 || cx >= m.card_pw || cy >= m.card_ph {
        return None;
    }
    let scale = m.scale.max(0.5);
    let x = cx as f32 / scale;
    let y = cy as f32 / scale + m.scroll_y;
    let left_edge = item_left_edge();
    let right_edge = m.dip_w - left_edge;
    if !(left_edge..=right_edge).contains(&x) {
        return None;
    }
    let item_h = m.layout.item_h;
    let row_idx = m
        .layout
        .rows
        .iter()
        .position(|r| r.enabled && y >= r.top && y <= r.top + item_h)?;
    let zone = if m.layout.rows[row_idx].kind.is_split() {
        let in_secondary = if m.rtl {
            x <= left_edge + SPLIT_CHEVRON_W
        } else {
            x >= right_edge - SPLIT_CHEVRON_W
        };
        if in_secondary {
            HitZone::Secondary
        } else {
            HitZone::Primary
        }
    } else {
        HitZone::Full
    };
    Some(HitTarget { row: row_idx, zone })
}

fn hit_target(lp: LPARAM, m: &MenuState) -> Option<HitTarget> {
    let client_x = (lp.0 & 0xFFFF) as i16 as i32;
    let client_y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    hit_target_client(client_x, client_y, m)
}

pub(super) fn row_slot_id(m: &MenuState, row_idx: usize) -> Option<usize> {
    match m.items.get(m.layout.rows.get(row_idx)?.entry_idx)? {
        InternalItem::Action {
            slot_id,
            enabled: true,
            ..
        }
        | InternalItem::Split {
            slot_id,
            enabled: true,
            ..
        } => Some(*slot_id),
        _ => None,
    }
}

fn row_label(m: &MenuState, row_idx: usize) -> Option<&str> {
    match m.items.get(m.layout.rows.get(row_idx)?.entry_idx)? {
        InternalItem::Action { label, .. }
        | InternalItem::Submenu { label, .. }
        | InternalItem::Split { label, .. } => Some(label.as_str()),
        InternalItem::Separator => None,
    }
}

fn target_triggers_submenu(m: &MenuState, t: HitTarget) -> bool {
    let Some(row) = m.layout.rows.get(t.row) else {
        return false;
    };
    if !row.enabled {
        return false;
    }
    match row.kind {
        RowKind::Submenu => true,
        RowKind::Split => t.zone == HitZone::Secondary,
        RowKind::Action => false,
    }
}

fn nav_step(hwnd: HWND, mode: NavMode) {
    let hover_slot = with_menu_mut(hwnd, |m| {
        if !m.visible {
            return None;
        }
        let enabled: Vec<usize> = m
            .layout
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
            .map(|(i, _)| i)
            .collect();
        if enabled.is_empty() {
            return None;
        }
        let prev = m.hover.or(m.open_sub);
        let cur_row = m.hover.map(|t| t.row);
        let next_row = match mode {
            NavMode::Down => match cur_row.and_then(|c| enabled.iter().position(|&i| i == c)) {
                Some(p) => enabled[(p + 1) % enabled.len()],
                None => enabled[0],
            },
            NavMode::Up => match cur_row.and_then(|c| enabled.iter().position(|&i| i == c)) {
                Some(p) => enabled[(p + enabled.len() - 1) % enabled.len()],
                None => *enabled.last().unwrap(),
            },
            NavMode::Home => enabled[0],
            NavMode::End => *enabled.last().unwrap(),
            NavMode::Mnemonic(ch) => {
                let target = ch.to_ascii_lowercase();
                let start = cur_row
                    .and_then(|c| enabled.iter().position(|&i| i == c))
                    .map_or(0, |p| p + 1);
                let found = (0..enabled.len()).find_map(|offset| {
                    let idx = enabled[(start + offset) % enabled.len()];
                    let first = row_label(m, idx)?.chars().next()?.to_ascii_lowercase();
                    (first == target).then_some(idx)
                });
                found?
            }
        };
        m.pressed = None;
        m.hover = Some(m.default_target_for_row(next_row));
        m.ensure_row_visible(next_row);
        let _ = m.comp.update_highlight(
            prev,
            m.hover,
            m.pressed,
            m.open_sub,
            m.dark,
            m.high_contrast,
        );
        Some(m.hovered_slot())
    })
    .flatten();

    sync_selection_flag(hwnd);
    publish_uia(hwnd);
    if let Some(slot) = hover_slot {
        emit_hover_if_changed(hwnd, slot);
    }
}

fn close_submenu_and_restore_parent_focus(parent: HWND) {
    let prev_sub = with_menu(parent, |p| p.open_sub).flatten();
    close_child_cascade(parent);
    let hover_slot = with_menu_mut(parent, |p| {
        if p.hover.is_none()
            && let Some(sub) = prev_sub
        {
            p.hover = Some(p.default_target_for_row(sub.row));
            let _ = p
                .comp
                .update_highlight(None, p.hover, None, None, p.dark, p.high_contrast);
        }
        p.hovered_slot()
    });
    sync_selection_flag(parent);
    publish_uia(parent);
    if let Some(slot) = hover_slot {
        emit_hover_if_changed(parent, slot);
    }
}

#[derive(Clone, Copy)]
enum NavMode {
    Down,
    Up,
    Home,
    End,
    Mnemonic(char),
}

pub(super) fn handle_key(root_hwnd: HWND, vk: u16) {
    let active = deepest_visible(root_hwnd);
    let rtl = with_menu(active, |m| m.rtl).unwrap_or(false);
    let open_key = if rtl { VK_LEFT.0 } else { VK_RIGHT.0 };
    let close_key = if rtl { VK_RIGHT.0 } else { VK_LEFT.0 };

    if vk == VK_ESCAPE.0 {
        if let Some(parent) = with_menu(active, |m| m.parent_hwnd).flatten() {
            close_submenu_and_restore_parent_focus(parent);
        } else {
            hide_cascade(root_hwnd, None);
        }
    } else if vk == VK_DOWN.0 {
        nav_step(active, NavMode::Down);
    } else if vk == VK_UP.0 {
        nav_step(active, NavMode::Up);
    } else if vk == VK_HOME.0 {
        nav_step(active, NavMode::Home);
    } else if vk == VK_END.0 {
        nav_step(active, NavMode::End);
    } else if vk == close_key {
        if let Some(parent) = with_menu(active, |m| m.parent_hwnd).flatten() {
            close_submenu_and_restore_parent_focus(parent);
        }
    } else if vk == open_key {
        if let Some(row_idx) = with_menu(active, |m| {
            m.hover.map(|t| t.row).filter(|&r| {
                m.layout
                    .rows
                    .get(r)
                    .is_some_and(|row| row.kind.has_submenu() && row.enabled)
            })
        })
        .flatten()
        {
            open_submenu_for_row(active, row_idx, true);
        }
    } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
        let action = with_menu(active, |m| {
            if !m.visible {
                return None;
            }
            let t = m.hover?;
            let row = m.layout.rows.get(t.row)?;
            if !row.enabled {
                return None;
            }
            match row.kind {
                RowKind::Submenu => Some(AcceptResult::OpenSubmenu(t.row)),
                RowKind::Split if t.zone == HitZone::Secondary => {
                    Some(AcceptResult::OpenSubmenu(t.row))
                }
                RowKind::Action | RowKind::Split => row_slot_id(m, t.row).map(AcceptResult::Select),
            }
        })
        .flatten();
        match action {
            Some(AcceptResult::OpenSubmenu(r)) => open_submenu_for_row(active, r, true),
            Some(AcceptResult::Select(slot)) => hide_cascade(active, Some(slot)),
            None => {}
        }
    } else if matches!(vk, 0x30..=0x39 | 0x41..=0x5A) {
        nav_step(active, NavMode::Mnemonic(vk as u8 as char));
    }
}

fn handle_uia_requests(hwnd: HWND) {
    while let Some((row_idx, req)) = uia::take_request(hwnd) {
        match req {
            UiaRequest::Invoke => {
                let slot = with_menu(hwnd, |m| row_slot_id(m, row_idx)).flatten();
                if let Some(s) = slot {
                    hide_cascade(hwnd, Some(s));
                    return;
                }
            }
            UiaRequest::Focus => {
                let hover_slot = with_menu_mut(hwnd, |m| {
                    if !m.visible || !m.layout.rows.get(row_idx).is_some_and(|r| r.enabled) {
                        return None;
                    }
                    let prev = m.hover.or(m.open_sub);
                    m.hover = Some(m.default_target_for_row(row_idx));
                    m.ensure_row_visible(row_idx);
                    let _ = m.comp.update_highlight(
                        prev,
                        m.hover,
                        None,
                        m.open_sub,
                        m.dark,
                        m.high_contrast,
                    );
                    Some(m.hovered_slot())
                })
                .flatten();
                sync_selection_flag(hwnd);
                publish_uia(hwnd);
                if let Some(slot) = hover_slot {
                    emit_hover_if_changed(hwnd, slot);
                }
            }
            UiaRequest::Expand => open_submenu_for_row(hwnd, row_idx, true),
            UiaRequest::Collapse => {
                if with_menu(hwnd, |m| m.open_sub.is_some_and(|t| t.row == row_idx))
                    .unwrap_or(false)
                {
                    close_child_cascade(hwnd);
                }
            }
            UiaRequest::ScrollIntoView => {
                with_menu_mut(hwnd, |m| m.ensure_row_visible(row_idx));
                publish_uia(hwnd);
            }
        }
    }
}

enum AcceptResult {
    OpenSubmenu(usize),
    Select(usize),
}

/// Returns `true` when pointer motion from `prev` to `cur` stays inside the aiming triangle from
/// `anchor` to the near vertical edge of `child_card` and is not retreating away from the submenu.
pub(super) fn point_in_aim_triangle(
    anchor: POINT,
    prev: POINT,
    cur: POINT,
    child_card: (i32, i32, i32, i32),
) -> bool {
    let (cx0, cy0, cx1, cy1) = child_card;
    if cx1 <= cx0 || cy1 <= cy0 {
        return false;
    }
    let (edge_x, advancing, dx_from_anchor) = if anchor.x < cx0 {
        (cx0, cur.x >= prev.x - 1, cur.x - anchor.x)
    } else if anchor.x > cx1 {
        (cx1, cur.x <= prev.x + 1, anchor.x - cur.x)
    } else {
        return false;
    };
    if !advancing || dx_from_anchor < 2 {
        return false;
    }
    let total_dx = (edge_x - anchor.x).abs();
    if total_dx <= 0 || dx_from_anchor > total_dx {
        return false;
    }
    let t = dx_from_anchor as f64 / total_dx as f64;
    let margin = 4.0;
    let y_top = anchor.y as f64 + ((cy0 as f64 - margin) - anchor.y as f64) * t;
    let y_bot = anchor.y as f64 + ((cy1 as f64 + margin) - anchor.y as f64) * t;
    let cy = cur.y as f64;
    cy >= y_top.min(y_bot) && cy <= y_top.max(y_bot)
}

pub(super) unsafe extern "system" fn menu_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if let Some(res) = uia::handle_message(hwnd, msg, wp, lp, || build_uia_snapshot_for(hwnd)) {
        if msg == WM_GETOBJECT
            && let Some(ch) = visible_child_hwnd(hwnd)
        {
            publish_uia(ch);
        }
        return res;
    }

    match msg {
        WM_NCDESTROY => {
            if let Some(mut m) = MENUS.with(|map| map.borrow_mut().remove(&(hwnd.0 as isize))) {
                cancel_timers(m.hwnd);
                drop(m.hooks.take());
                if let Some(parent) = m.parent_hwnd {
                    with_menu_mut(parent, |p| {
                        if p.child_hwnd == Some(hwnd) {
                            p.child_hwnd = None;
                            p.open_sub = None;
                        }
                    });
                }
                if let Some(cell) = m.popup_result.take() {
                    let mut slot = cell.borrow_mut();
                    if slot.is_none() {
                        *slot = Some(None);
                    }
                }
                if let Some(child) = m.child_hwnd.take() {
                    destroy_cascade(child);
                }
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lp.0 & 0xFFFF) as i16 as i32,
                y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            let inside = with_menu(hwnd, |m| {
                pt.x >= m.pad.x
                    && pt.y >= m.pad.top
                    && pt.x < m.pad.x + m.card_pw
                    && pt.y < m.pad.top + m.card_ph
            })
            .unwrap_or(false);
            return LRESULT(if inside {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            });
        }
        WM_MOUSEACTIVATE => {
            if with_menu(hwnd, |m| m.passive).unwrap_or(false) {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let should_hide =
                    with_menu(hwnd, |m| m.visible && !m.passive && m.parent_hwnd.is_none())
                        .unwrap_or(false);
                if should_hide {
                    hide_cascade(hwnd, None);
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if !modifier_key_down() {
                handle_key(root_of(hwnd), wp.0 as u16);
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32;
            let scrolled = with_menu_mut(hwnd, |m| {
                if m.max_scroll_y > 0.5 {
                    let step = -(delta / 120.0) * (m.layout.item_h + 4.0) * 2.0;
                    m.scroll_to(m.scroll_y + step)
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if scrolled {
                close_child_cascade(hwnd);
                let mut pt = POINT::default();
                let hover_slot = if unsafe { GetCursorPos(&mut pt) }.is_ok()
                    && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                {
                    with_menu_mut(hwnd, |m| {
                        let next = hit_target_client(pt.x, pt.y, m);
                        if next != m.hover {
                            let prev = m.hover.or(m.open_sub);
                            m.hover = next;
                            let _ = m.comp.update_highlight(
                                prev,
                                m.hover,
                                m.pressed,
                                m.open_sub,
                                m.dark,
                                m.high_contrast,
                            );
                            Some(m.hovered_slot())
                        } else {
                            None
                        }
                    })
                    .flatten()
                } else {
                    None
                };
                sync_selection_flag(hwnd);
                publish_uia(hwnd);
                if let Some(slot) = hover_slot {
                    emit_hover_if_changed(hwnd, slot);
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            hide_cascade(hwnd, None);
            return LRESULT(0);
        }
        WM_MENU_DISMISS => {
            hide_cascade(hwnd, None);
            return LRESULT(0);
        }
        WM_MENU_KEY => {
            handle_key(root_of(hwnd), wp.0 as u16);
            return LRESULT(0);
        }
        WM_MENU_UIA => {
            handle_uia_requests(hwnd);
            return LRESULT(0);
        }
        WM_TIMER => {
            if wp.0 == SUBMENU_OPEN_TIMER_ID {
                let _ = unsafe { KillTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID) };
                let target = with_menu_mut(hwnd, |m| m.pending_sub.take()).flatten();
                if let Some(t) = target {
                    open_submenu_for_row(hwnd, t.row, false);
                }
                return LRESULT(0);
            } else if wp.0 == SUBMENU_CLOSE_TIMER_ID {
                let _ = unsafe { KillTimer(Some(hwnd), SUBMENU_CLOSE_TIMER_ID) };
                close_child_cascade(hwnd);
                // If the cursor was waiting inside the aiming triangle on a sibling row, apply
                // hover (and submenu open delay if applicable) to the row under the cursor now.
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok()
                    && unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool()
                {
                    let res = with_menu_mut(hwnd, |m| {
                        if !m.visible {
                            return None;
                        }
                        let next = hit_target_client(pt.x, pt.y, m);
                        if next == m.hover {
                            return None;
                        }
                        let prev = m.hover.or(m.open_sub);
                        m.hover = next;
                        let _ = m.comp.update_highlight(
                            prev,
                            m.hover,
                            m.pressed,
                            m.open_sub,
                            m.dark,
                            m.high_contrast,
                        );
                        let open_next = next.is_some_and(|t| target_triggers_submenu(m, t));
                        if open_next {
                            m.pending_sub = next;
                        }
                        Some((m.hovered_slot(), open_next))
                    })
                    .flatten();
                    if let Some((slot, open_next)) = res {
                        if open_next {
                            let delay = system_menu_show_delay_ms();
                            unsafe {
                                let _ = SetTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID, delay, None);
                            }
                        }
                        sync_selection_flag(hwnd);
                        publish_uia(hwnd);
                        emit_hover_if_changed(hwnd, slot);
                    }
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(parent) = with_menu(hwnd, |m| m.parent_hwnd).flatten() {
                let _ = unsafe { KillTimer(Some(parent), SUBMENU_CLOSE_TIMER_ID) };
            }
            let child_card = visible_child_hwnd(hwnd).and_then(|ch| {
                with_menu(ch, |c| {
                    (
                        c.card_x,
                        c.card_y,
                        c.card_x + c.card_pw,
                        c.card_y + c.card_ph,
                    )
                })
            });

            let move_act = with_menu_mut(hwnd, |m| {
                let track = !std::mem::replace(&mut m.tracking, true);
                let client_x = (lp.0 & 0xFFFF) as i16 as i32;
                let client_y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
                let cur_screen = POINT {
                    x: m.card_x - m.pad.x + client_x,
                    y: m.card_y - m.pad.top + client_y,
                };
                let prev_screen = m.last_mouse_screen.replace(cur_screen);
                let next = hit_target_client(client_x, client_y, m);
                let mut timer_action = TimerAction::None;
                let mut hover_changed = None;

                if m.open_sub.is_some() && next == m.open_sub {
                    m.aim_anchor = Some(cur_screen);
                }

                // Aiming triangle: while sliding diagonally toward the open child submenu, keep
                // the submenu open and suppress premature hover switching onto intermediate rows.
                let aiming_at_child = m.open_sub.is_some()
                    && next != m.open_sub
                    && child_card.zip(m.aim_anchor).zip(prev_screen).is_some_and(
                        |((card, anchor), prev)| {
                            point_in_aim_triangle(anchor, prev, cur_screen, card)
                        },
                    );

                if aiming_at_child {
                    timer_action = TimerAction::ScheduleClose;
                } else {
                    if next != m.open_sub {
                        m.aim_anchor = None;
                    }
                    if next != m.hover {
                        let prev = m.hover.or(m.open_sub);
                        m.hover = next;
                        let _ = m.comp.update_highlight(
                            prev,
                            m.hover,
                            m.pressed,
                            m.open_sub,
                            m.dark,
                            m.high_contrast,
                        );
                        hover_changed = Some(m.hovered_slot());
                        if let Some(t) = next
                            && target_triggers_submenu(m, t)
                        {
                            if m.open_sub != Some(t) {
                                m.pending_sub = Some(t);
                                timer_action = TimerAction::ScheduleOpen;
                            } else {
                                timer_action = TimerAction::CancelAll;
                            }
                        } else {
                            m.pending_sub = None;
                            if m.open_sub.is_some() {
                                timer_action = TimerAction::ScheduleClose;
                            } else {
                                timer_action = TimerAction::CancelAll;
                            }
                        }
                    }
                }
                (track, timer_action, hover_changed)
            });

            if let Some((track, timer_action, hover_changed)) = move_act {
                if track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                match timer_action {
                    TimerAction::ScheduleOpen => {
                        let delay = system_menu_show_delay_ms();
                        unsafe {
                            let _ = KillTimer(Some(hwnd), SUBMENU_CLOSE_TIMER_ID);
                            let _ = SetTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID, delay, None);
                        }
                    }
                    TimerAction::ScheduleClose => {
                        let delay = system_menu_show_delay_ms();
                        unsafe {
                            let _ = KillTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID);
                            let _ = SetTimer(Some(hwnd), SUBMENU_CLOSE_TIMER_ID, delay, None);
                        }
                    }
                    TimerAction::CancelAll => cancel_timers(hwnd),
                    TimerAction::None => {}
                }
                if let Some(slot) = hover_changed {
                    sync_selection_flag(hwnd);
                    publish_uia(hwnd);
                    emit_hover_if_changed(hwnd, slot);
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            let _ = unsafe { KillTimer(Some(hwnd), SUBMENU_OPEN_TIMER_ID) };
            let had_hover = with_menu_mut(hwnd, |m| {
                m.tracking = false;
                m.pending_sub = None;
                m.aim_anchor = None;
                m.last_mouse_screen = None;
                let prev = m.hover.take();
                m.pressed = None;
                if prev.is_some() {
                    let _ = m.comp.update_highlight(
                        prev,
                        None,
                        None,
                        m.open_sub,
                        m.dark,
                        m.high_contrast,
                    );
                }
                prev.is_some()
            })
            .unwrap_or(false);
            sync_selection_flag(hwnd);
            if had_hover {
                publish_uia(hwnd);
                if !any_cascade_hovered(hwnd) {
                    emit_hover_if_changed(hwnd, None);
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            with_menu_mut(hwnd, |m| {
                let prev = m.hover.or(m.open_sub);
                let hit = hit_target(lp, m);
                m.pressed = hit;
                m.hover = hit;
                let _ = m.comp.update_highlight(
                    prev,
                    m.hover,
                    m.pressed,
                    m.open_sub,
                    m.dark,
                    m.high_contrast,
                );
            });
            sync_selection_flag(hwnd);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let outcome = with_menu_mut(hwnd, |m| {
                let prev_press = m.pressed.take();
                let hit = hit_target(lp, m).filter(|&h| prev_press == Some(h))?;
                let row = m.layout.rows.get(hit.row)?;
                if !row.enabled {
                    return None;
                }
                match row.kind {
                    RowKind::Submenu => Some(AcceptResult::OpenSubmenu(hit.row)),
                    RowKind::Split if hit.zone == HitZone::Secondary => {
                        Some(AcceptResult::OpenSubmenu(hit.row))
                    }
                    RowKind::Action | RowKind::Split => {
                        row_slot_id(m, hit.row).map(AcceptResult::Select)
                    }
                }
            })
            .flatten();

            match outcome {
                Some(AcceptResult::OpenSubmenu(r)) => {
                    cancel_timers(hwnd);
                    open_submenu_for_row(hwnd, r, false);
                }
                Some(AcceptResult::Select(slot)) => hide_cascade(hwnd, Some(slot)),
                None => {
                    with_menu_mut(hwnd, |m| {
                        let _ = m.comp.update_highlight(
                            m.hover.or(m.open_sub),
                            m.hover,
                            None,
                            m.open_sub,
                            m.dark,
                            m.high_contrast,
                        );
                    });
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

enum TimerAction {
    None,
    ScheduleOpen,
    ScheduleClose,
    CancelAll,
}
