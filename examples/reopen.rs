//! Right-click the blue icon repeatedly, or run with --check to sample the
//! displayed menu height during a burst of close/open and refresh requests.
use fluent_tray::{
    ContextMenu, Menu, MenuAnchor, MenuEvent, MenuItem, MenuStyle, Theme, Tray, TrayEvent, TrayIcon,
};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::w,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn items() -> Menu {
    Menu::new()
        .with(MenuItem::action("panel", "Brightness").icon('\u{E706}'))
        .with_separator()
        .with(MenuItem::action("link", "Link displays").icon('\u{E71B}'))
        .with(MenuItem::action("refresh", "Refresh").icon('\u{E72C}'))
        .with(MenuItem::action("display", "Display off").icon('\u{E708}'))
        .with_separator()
        .with(MenuItem::action("settings", "Settings").icon('\u{E713}'))
        .with(MenuItem::action("quit", "Exit test").icon('\u{E7E8}'))
}

fn main() -> Result<()> {
    if std::env::args().any(|arg| arg == "--check") {
        return check();
    }
    let icon = TrayIcon::from_rgba([0, 122, 230, 255].repeat(32 * 32), 32, 32)?;
    let (_tray, mut events) = Tray::builder()
        .tooltip("Fluent Tray · Right-click test")
        .icon(icon)
        .menu(items())
        .build()?;
    println!("Right-click the blue square repeatedly. Left-click or select Exit test to finish.");
    while let Some(event) = events.recv_blocking() {
        match event {
            TrayEvent::Click(_) => break,
            TrayEvent::Menu(MenuEvent::Selected(id)) if id == "quit" => break,
            TrayEvent::Error(e) | TrayEvent::Menu(MenuEvent::Error(e)) => return Err(e.into()),
            _ => println!("{event:?}"),
        }
    }
    Ok(())
}

// Measure only the light left gutter on a dark test window. No desktop image
// is saved. Sampling the actual screen catches a stale DWM frame that checking
// the in-process visual's properties alone would miss.
fn height(rect: RECT) -> Result<i32> {
    let h = rect.bottom - rect.top;
    let x = rect.left + (rect.right - rect.left) / 8;
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, 1, h);
        let old = SelectObject(dc, bmp.into());
        let copied = BitBlt(dc, 0, 0, 1, h, Some(screen), x, rect.top, SRCCOPY);
        let rows = (0..h)
            .step_by(3)
            .filter(|y| {
                let rgb = GetPixel(dc, 0, *y).0;
                rgb != u32::MAX && (rgb & 255) > 175
            })
            .count() as i32;
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        copied?;
        Ok(rows * 3)
    }
}

fn frames(ms: u64, mut sample: impl FnMut() -> Result<()>) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DwmFlush()?;
        }
        sample()?;
    }
    Ok(())
}

fn popup_rect() -> Result<RECT> {
    let mut prev = None;
    loop {
        unsafe {
            let hwnd = FindWindowExW(None, prev, w!("FluentTray.MenuFlyout"), None)?;
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() {
                let mut r = RECT::default();
                GetWindowRect(hwnd, &mut r)?;
                return Ok(r);
            }
            prev = Some(hwnd);
        }
    }
}

fn check() -> Result<()> {
    // Use a passive upward popup to avoid taking focus or moving the pointer.
    let (x, y, background) = unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let x = GetSystemMetrics(SM_CXSCREEN) / 3;
        let y = GetSystemMetrics(SM_CYSCREEN) * 4 / 5;
        let scale = GetDpiForSystem() as i32;
        let bg = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP | WS_VISIBLE | WINDOW_STYLE(4), // SS_BLACKRECT
            x - scale / 2,
            y - 3 * scale,
            4 * scale,
            3 * scale + scale / 2,
            None,
            None,
            None,
            None,
        )?;
        (x, y, bg)
    };
    let popup = ContextMenu::<String>::builder()
        .style(MenuStyle::default().theme(Theme::Light))
        .build()?;
    let items = items();
    let show = || popup.show(&items, MenuAnchor::overflow(x, y));
    show()?;
    frames(400, || Ok(()))?;
    let rect = popup_rect()?;
    let full = height(rect)?;
    popup.hide();
    frames(150, || Ok(()))?;
    if full < (rect.bottom - rect.top) * 7 / 10 || height(rect)? > full / 10 {
        return Err("Cannot distinguish the menu from the test background. Use an unobstructed Windows desktop.".into());
    }

    let mut failures = 0;
    let mut animated = 0;
    for gap in [80, 45, 25, 60, 35, 50, 70, 30, 0, 0, 0, 0] {
        if gap != 0 {
            popup.hide();
            frames(gap, || Ok(()))?;
        }
        show()?;
        // Sample one refresh before pumping the composition queue. This is
        // where a reused HWND can already be visible with its previous frame.
        unsafe {
            DwmFlush()?;
        }
        let mut samples = vec![height(rect)? * 100 / full];
        frames(160, || {
            samples.push(height(rect)? * 100 / full);
            Ok(())
        })?;
        let mut peak = if gap == 0 { 100 } else { 0 };
        let mut jump = false;
        for &h in &samples {
            if peak - h > 12 {
                jump = true;
            }
            peak = peak.max(h);
        }
        if gap != 0 && samples.iter().any(|h| (35..90).contains(h)) {
            animated += 1;
        }
        let fail = jump || peak < 85 || !popup.is_visible();
        failures += u32::from(fail);
        println!(
            "gap={gap:2}ms  heights (%) {samples:?} {}",
            if fail { "FAIL" } else { "ok" }
        );
    }
    popup.hide();
    unsafe {
        DestroyWindow(background)?;
    }
    if failures != 0 {
        return Err(format!("{failures} unstable presentations").into());
    }
    if animated == 0 {
        return Err("No intermediate animation frames observed".into());
    }
    println!("Passed 8 reopens and 4 visible refreshes. Animation observed on {animated} reopens.");
    Ok(())
}
