use fluent_tray::{Menu, MenuEvent, MenuItem, TrayEvent, TrayIcon, tray::TrayBuilder};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug)]
enum Action {
    Toggle,
    Quit,
}

fn menu(enabled: bool) -> Menu<Action> {
    Menu::new()
        .toggle(Action::Toggle, "Enabled", enabled)
        .separator()
        .with(MenuItem::action(Action::Quit, "Exit").icon('\u{E7E8}'))
}

fn icon(enabled: bool) -> fluent_tray::Result<TrayIcon> {
    let color = if enabled {
        [20, 165, 130, 255]
    } else {
        [130, 130, 130, 255]
    };
    let mut pixels = Vec::with_capacity(32 * 32 * 4);
    for y in -16..16 {
        for x in -16..16 {
            pixels.extend(if x * x + y * y <= 196 { color } else { [0; 4] });
        }
    }
    TrayIcon::from_rgba(pixels, 32, 32)
}

fn main() -> fluent_tray::Result<()> {
    let state = Arc::new(AtomicBool::new(true));
    let snapshot = state.clone();
    let (tray, mut events) = TrayBuilder::<Action>::default()
        .icon(icon(true)?)
        .tooltip("Enabled")
        .menu_provider(move || menu(snapshot.load(Ordering::Relaxed)))
        .build()?;
    println!("Click to toggle. Right-click for the menu and Exit.");
    while let Some(event) = events.recv_blocking() {
        match event {
            TrayEvent::Menu(MenuEvent::Selected(Action::Quit)) => break,
            TrayEvent::Click(_) | TrayEvent::Menu(MenuEvent::Selected(Action::Toggle)) => {
                let enabled = !state.fetch_xor(true, Ordering::Relaxed);
                tray.set_icon(icon(enabled)?)?;
                tray.set_tooltip(if enabled { "Enabled" } else { "Disabled" })?;
            }
            TrayEvent::Error(e) | TrayEvent::Menu(MenuEvent::Error(e)) => eprintln!("{e}"),
            _ => {}
        }
    }
    Ok(())
}
