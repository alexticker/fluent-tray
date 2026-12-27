use super::input::point_in_aim_triangle;
use super::*;
use crate::menu::{Menu, RgbaIcon, SvgIcon};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestAction {
    Alpha,
    Disabled,
    SplitPrimary,
    SplitSub,
    SubOne,
    SubTwo,
    Zeta,
}

fn gui_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[test]
fn callback_cannot_block_its_own_ui_thread() {
    use std::sync::{OnceLock, Weak};
    let _guard = gui_test_lock();
    let slot = Arc::new(OnceLock::<Weak<ThreadedMenu<u32>>>::new());
    let target = Arc::clone(&slot);
    let (tx, rx) = mpsc::channel();
    let menu = Arc::new(
        ThreadedMenu::spawn_with_events(move |event| {
            if let MenuEvent::Dismissed = event {
                let m = target.get().unwrap().upgrade().unwrap();
                let items = Menu::new().with(MenuItem::action(1u32, "Nested"));
                let result = m.show_blocking(&items, MenuAnchor::cursor());
                let _ = tx.send(result);
            }
        })
        .unwrap(),
    );
    slot.set(Arc::downgrade(&menu)).unwrap();
    let items = Menu::new().with(MenuItem::action(1u32, "Outer"));
    menu.show(&items, MenuAnchor::overflow(1, 1)).unwrap();
    menu.hide().unwrap();
    let result = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidInput);
}

#[test]
fn rapid_reopen_hides_retained_visuals_between_presentations() {
    let _guard = gui_test_lock();
    let menu = ContextMenu::<String>::new(|_| {}).expect("ContextMenu");
    let items = Menu::new().with(MenuItem::action("open", "Open"));
    let visible = || with_menu(menu.hwnd, |m| m.comp.popup_visible()).unwrap();
    assert!(!visible());
    for _ in 0..4 {
        menu.show(&items, MenuAnchor::overflow(100, 100)).unwrap();
        assert!(visible());
        menu.show(&items, MenuAnchor::overflow(100, 100)).unwrap();
        assert!(visible());
        menu.hide();
        assert!(!visible());
    }
}

#[test]
fn two_context_menus_coexist_on_same_thread_with_auto_com_sta() {
    let _guard = gui_test_lock();
    let a = ContextMenu::<String>::new(|_| {}).expect("first ContextMenu");
    let b = ContextMenu::<TestAction>::new(|_| {}).expect("second ContextMenu on same thread");
    let hwnd_b = b.hwnd;
    assert_ne!(a.hwnd, b.hwnd);

    drop(a);
    assert!(with_menu(hwnd_b, |_| ()).is_some());

    drop(b);
    assert!(with_menu(hwnd_b, |_| ()).is_none());
}

#[test]
fn renders_all_winui3_items_split_rtl_rgba_densities_scroll_and_gpu_recovery() {
    let _guard = gui_test_lock();
    let menu = ContextMenu::<String>::new(|_| {}).expect("ContextMenu");
    let rgba_dot = RgbaIcon::new(4, 4, [0x30, 0xA0, 0xFF, 0xFF].repeat(16)).unwrap();
    let items = Menu::new()
        .with(
            MenuItem::action("a", "Glyph row")
                .icon('\u{E706}')
                .shortcut("Ctrl+O"),
        )
        .with(MenuItem::action("b", "SVG auto-fit").icon(SvgIcon::fill("M12 2L22 12L12 22L2 12Z")))
        .with(
            MenuItem::action("c", "SVG even-odd").icon(
                SvgIcon::fill("M2 2H22V22H2ZM6 6H18V18H6Z")
                    .even_odd()
                    .viewbox(24.0),
            ),
        )
        .with(
            MenuItem::action("d", "SVG stroke")
                .icon(SvgIcon::stroke("M12 2v10M6.4 6.6a8 8 0 1 0 11.2 0", 1.75)),
        )
        .with(MenuItem::action("rgba", "Full-color RGBA bitmap").icon(rgba_dot))
        .with_separator()
        .with(MenuItem::toggle("t1", "Checked toggle", true).icon('\u{E713}'))
        .with(MenuItem::toggle("t2", "Unchecked toggle", false))
        .with(MenuItem::radio("r1", "Radio selected", true))
        .with(MenuItem::radio("r2", "Radio unselected", false))
        .with(
            MenuItem::split(
                "share",
                "Share",
                Menu::new().with(MenuItem::action("copy_link", "Copy link")),
            )
            .icon('\u{E72D}'),
        )
        .with(
            MenuItem::submenu(
                "More options",
                Menu::new()
                    .with(MenuItem::action("sub_a", "Sub item A").icon('\u{E72C}'))
                    .with(MenuItem::action("sub_b", "Sub item B").enabled(false)),
            )
            .icon('\u{E712}'),
        );

    let (lowered, ids) = lower_items(&items);
    *menu.active_ids.borrow_mut() = ids;
    with_menu_mut(menu.hwnd, |m| {
        for (density, rtl) in [(Density::Compact, false), (Density::Comfortable, true)] {
            let layout = layout_items(&lowered, density);
            assert!(layout.has_checks && layout.has_icons && layout.has_submenus);
            m.dip_w = 240.0;
            m.items = lowered.clone();
            m.layout = layout;
            m.rtl = rtl;
            m.scale = 1.5;
            m.pad = ShadowPadding::for_scale(1.5);
            m.card_pw = (m.dip_w * 1.5).round() as i32;
            m.card_ph = 180;
            m.max_scroll_y = (m.layout.dip_h - 120.0).max(0.0);
            m.scroll_y = 0.0;
            m.transparency = true;
            m.high_contrast = false;
            m.prepare_frame(true).expect("scrollable acrylic frame");

            m.ensure_row_visible(m.layout.rows.len() - 1);
            assert!(m.scroll_y > 0.0);
        }

        m.transparency = false;
        m.prepare_frame(false).expect("solid fallback frame");

        m.high_contrast = true;
        m.prepare_frame(false).expect("high contrast frame");

        m.transparency = true;
        m.high_contrast = false;
        m.comp.recover_device().expect("GPU device recovery");
        m.renderer.reset_device_resources();
        m.prepare_frame(true).expect("post-recovery frame");
    })
    .expect("menu state present");
}

#[test]
fn unified_events_split_item_rtl_keyboard_and_dismiss() {
    let _guard = gui_test_lock();
    let events = Rc::new(RefCell::new(Vec::<MenuEvent<TestAction>>::new()));
    let ev_clone = Rc::clone(&events);

    let menu = ContextMenu::<TestAction>::builder()
        .on_event(move |ev| ev_clone.borrow_mut().push(ev))
        .build()
        .expect("ContextMenu");

    let items = Menu::new()
        .with(MenuItem::action(TestAction::Alpha, "Alpha"))
        .with(MenuItem::action(TestAction::Disabled, "Disabled").enabled(false))
        .with(MenuItem::split(
            TestAction::SplitPrimary,
            "Share",
            Menu::new().with(MenuItem::action(TestAction::SplitSub, "Copy link")),
        ))
        .with(MenuItem::submenu(
            "More",
            Menu::new()
                .with(MenuItem::action(TestAction::SubOne, "One"))
                .with(MenuItem::action(TestAction::SubTwo, "Two")),
        ))
        .with(MenuItem::action(TestAction::Zeta, "Zeta"));

    let populate = |rtl: bool| {
        let (lowered, ids) = lower_items(&items);
        *menu.active_ids.borrow_mut() = ids;
        with_menu_mut(menu.hwnd, |m| {
            m.layout = layout_items(&lowered, Density::Compact);
            m.items = lowered;
            m.rtl = rtl;
            m.dip_w = 200.0;
            m.card_pw = 200;
            m.card_ph = m.layout.dip_h.round() as i32;
            m.scroll_y = 0.0;
            m.max_scroll_y = 0.0;
            m.visible = true;
            m.hover = None;
            m.last_hovered_slot = None;
            m.open_sub = None;
            m.prepare_frame(false).expect("frame");
        });
    };

    // 1. Enter on Split item activates primary action (`SplitPrimary`).
    populate(false);
    handle_key(menu.hwnd, b'S' as u16);
    handle_key(menu.hwnd, VK_RETURN.0);
    assert_eq!(
        events.borrow().last(),
        Some(&MenuEvent::Selected(TestAction::SplitPrimary))
    );

    // 2. Right on Split item opens its submenu and Enter selects `SplitSub`.
    events.borrow_mut().clear();
    populate(false);
    handle_key(menu.hwnd, b'S' as u16);
    handle_key(menu.hwnd, VK_RIGHT.0);
    handle_key(menu.hwnd, VK_RETURN.0);
    assert_eq!(
        events.borrow().last(),
        Some(&MenuEvent::Selected(TestAction::SplitSub))
    );

    // 3. In RTL mode, VK_LEFT opens submenu and VK_RIGHT closes it.
    events.borrow_mut().clear();
    populate(true);
    handle_key(menu.hwnd, b'M' as u16);
    handle_key(menu.hwnd, VK_LEFT.0);
    let child_hwnd = with_menu(menu.hwnd, |m| m.child_hwnd)
        .flatten()
        .expect("child submenu");
    assert_eq!(with_menu(child_hwnd, |c| c.visible), Some(true));
    handle_key(menu.hwnd, VK_RIGHT.0);
    assert_eq!(with_menu(child_hwnd, |c| c.visible), Some(false));
    assert!(menu.is_visible());

    // 4. Esc at root dismisses and fires Dismissed.
    handle_key(menu.hwnd, VK_ESCAPE.0);
    assert!(!menu.is_visible());
    assert_eq!(events.borrow().last(), Some(&MenuEvent::Dismissed));
}

#[test]
fn external_window_destruction_cleans_up_menu_state_and_resolves_popup() {
    let _guard = gui_test_lock();
    let menu = ContextMenu::<String>::new(|_| {}).expect("ContextMenu");
    let hwnd = menu.hwnd;
    let (tx, mut rx) = channel::channel();
    let items = Menu::new().action("id", "Test");
    menu.present(&items, MenuAnchor::overflow(1, 1), Some(tx))
        .unwrap();
    unsafe { DestroyWindow(hwnd).unwrap() };
    assert!(with_menu(hwnd, |_| ()).is_none());
    assert_eq!(
        rx.try_recv().unwrap().unwrap_err().kind(),
        ErrorKind::MenuUnavailable
    );
    assert_eq!(
        menu.show(&items, (1, 1)).unwrap_err().kind(),
        ErrorKind::MenuUnavailable
    );
    // Dropping ContextMenu afterward must be a clean no-op.
    drop(menu);
}

#[test]
fn closing_mouse_opened_submenu_with_keyboard_restores_parent_focus() {
    let _guard = gui_test_lock();
    let menu = ContextMenu::<TestAction>::new(|_| {}).expect("ContextMenu");
    let items = Menu::new()
        .with(MenuItem::action(TestAction::Alpha, "Alpha"))
        .with(MenuItem::submenu(
            "More",
            Menu::new().with(MenuItem::action(TestAction::SubOne, "One")),
        ));
    let (lowered, ids) = lower_items(&items);
    *menu.active_ids.borrow_mut() = ids;
    with_menu_mut(menu.hwnd, |m| {
        m.layout = layout_items(&lowered, Density::Compact);
        m.items = lowered;
        m.dip_w = 200.0;
        m.card_pw = 200;
        m.card_ph = m.layout.dip_h.round() as i32;
        m.visible = true;
        m.prepare_frame(false).expect("frame");
    });

    // Open submenu without parent.hover (simulating mouse moved from parent into child).
    open_submenu_for_row(menu.hwnd, 1, false);
    with_menu_mut(menu.hwnd, |m| m.hover = None);
    assert_eq!(with_menu(menu.hwnd, |m| m.hover), Some(None));

    // Pressing Left closes the child and restores parent.hover to row 1.
    handle_key(menu.hwnd, VK_LEFT.0);
    assert_eq!(
        with_menu(menu.hwnd, |m| m.hover),
        Some(Some(HitTarget {
            row: 1,
            zone: HitZone::Full
        }))
    );
}

#[test]
fn aim_triangle_protects_diagonal_submenu_entry_for_ltr_and_rtl() {
    // LTR: child submenu opens to the right of parent.
    let child_right = (200, 80, 360, 300);
    let anchor = POINT { x: 100, y: 100 };

    // Diagonal slide toward submenu is protected.
    assert!(point_in_aim_triangle(
        anchor,
        POINT { x: 110, y: 115 },
        POINT { x: 125, y: 135 },
        child_right
    ));
    // Straight vertical movement to sibling row is NOT protected.
    assert!(!point_in_aim_triangle(
        anchor,
        POINT { x: 100, y: 100 },
        POINT { x: 100, y: 140 },
        child_right
    ));
    // Steep downward movement outside the cone is NOT protected.
    assert!(!point_in_aim_triangle(
        anchor,
        POINT { x: 100, y: 100 },
        POINT { x: 102, y: 145 },
        child_right
    ));
    // Retreating away from the submenu cancels protection immediately.
    assert!(!point_in_aim_triangle(
        anchor,
        POINT { x: 135, y: 130 },
        POINT { x: 120, y: 135 },
        child_right
    ));

    // RTL / right-edge flip: child submenu opens to the left of parent.
    let child_left = (40, 80, 200, 300);
    let anchor_rtl = POINT { x: 300, y: 100 };
    assert!(point_in_aim_triangle(
        anchor_rtl,
        POINT { x: 285, y: 115 },
        POINT { x: 270, y: 135 },
        child_left
    ));
    assert!(!point_in_aim_triangle(
        anchor_rtl,
        POINT { x: 270, y: 130 },
        POINT { x: 285, y: 135 },
        child_left
    ));
}

#[test]
fn threaded_menu_spawns_and_shuts_down_cleanly() {
    let _guard = gui_test_lock();
    let menu = ThreadedMenu::<String>::spawn(|_| {}).expect("ThreadedMenu::spawn");
    assert_eq!(
        menu.show_blocking(&[], (0, 0)).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    menu.hide().unwrap();
    drop(menu);
}

#[test]
fn async_selection_replacement_and_dismissal() {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };
    let _guard = gui_test_lock();
    let menu = ContextMenu::<u32>::builder()
        .style(
            MenuStyle::default()
                .open_duration(std::time::Duration::ZERO)
                .background(Background::Solid),
        )
        .build()
        .unwrap();
    let items = Menu::new()
        .action(7u32, "Test")
        .separator()
        .toggle(8u32, "Toggle", true);
    let anchor = MenuAnchor::overflow(100, 100);
    let mut cx = Context::from_waker(Waker::noop());
    let mut first = pin!(menu.show_async(&items, anchor));
    assert!(first.as_mut().poll(&mut cx).is_pending());
    with_menu(menu.hwnd, |m| {
        assert!(!m.transparency);
        assert!(m.comp.popup_visible());
        assert!(m.open_duration.is_zero());
    })
    .unwrap();
    let mut second = pin!(menu.show_async(&items, anchor));
    assert!(second.as_mut().poll(&mut cx).is_pending());
    assert_eq!(first.poll(&mut cx), Poll::Ready(Ok(None)));
    handle_key(menu.hwnd, VK_HOME.0);
    handle_key(menu.hwnd, VK_RETURN.0);
    assert_eq!(second.poll(&mut cx), Poll::Ready(Ok(Some(7))));
    let mut third = pin!(menu.show_async(&items, anchor));
    assert!(third.as_mut().poll(&mut cx).is_pending());
    menu.hide();
    assert_eq!(third.poll(&mut cx), Poll::Ready(Ok(None)));
}

#[test]
fn threaded_async_and_queued_errors_reach_the_right_consumer() {
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
        time::Duration,
    };
    let _guard = gui_test_lock();
    let (tx, rx) = mpsc::channel();
    let menu = ThreadedMenu::<String>::spawn_with_events(move |event| {
        let _ = tx.send(event);
    })
    .unwrap();
    let items = Menu::new().action("a", "A");
    let invalid = crate::Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 100,
    };
    assert_eq!(
        menu.show_blocking(&items, invalid).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    menu.show(&items, invalid).unwrap();
    assert!(
        matches!(rx.recv_timeout(Duration::from_secs(5)),Ok(MenuEvent::Error(e)) if e.kind()==ErrorKind::InvalidInput)
    );
    let mut cx = Context::from_waker(Waker::noop());
    let mut future = pin!(menu.show_async(&items, MenuAnchor::overflow(10, 10)));
    assert!(future.as_mut().poll(&mut cx).is_pending());
    menu.hide().unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        MenuEvent::Dismissed
    );
    assert_eq!(future.poll(&mut cx), Poll::Ready(Ok(None)));
}

#[test]
fn local_blocking_dispatches_queued_keys() {
    let _guard = gui_test_lock();
    let menu = ContextMenu::<String>::builder().build().unwrap();
    let items = Menu::new().action("a", "A");
    unsafe {
        for key in [VK_HOME, VK_RETURN] {
            PostMessageW(Some(menu.hwnd), WM_MENU_KEY, WPARAM(key.0 as _), LPARAM(0)).unwrap();
        }
    }
    assert_eq!(
        menu.show_blocking(&items, MenuAnchor::overflow(10, 10))
            .unwrap(),
        Some("a".into())
    );
}
