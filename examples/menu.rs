use fluent_tray::menu::{ContextMenu, Menu, MenuAnchor, MenuItem};

fn main() -> fluent_tray::Result<()> {
    let popup = ContextMenu::<String>::builder().build()?;
    let items = Menu::new()
        .with(MenuItem::action("open", "Open").icon('\u{E8E5}'))
        .with(MenuItem::submenu(
            "Theme",
            Menu::new().with_radio_group(
                [
                    ("system".to_owned(), "System"),
                    ("light".to_owned(), "Light"),
                    ("dark".to_owned(), "Dark"),
                ],
                &"system".to_owned(),
            ),
        ))
        .with_separator()
        .with(MenuItem::action("settings", "Settings").icon('\u{E713}'));
    if let Some(id) = popup.show_blocking(&items, MenuAnchor::cursor())? {
        println!("Selected {id}");
    }
    Ok(())
}
