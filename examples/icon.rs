use fluent_tray::{Tray, TrayEvent};

fn main() -> fluent_tray::Result<()> {
    let (_tray, mut events) = Tray::builder().tooltip("Click to exit").build()?;
    while let Some(event) = events.recv_blocking() {
        match event {
            TrayEvent::Click(anchor) => {
                println!("Clicked at {anchor:?}");
                break;
            }
            TrayEvent::ContextMenu(anchor) => println!("Show your own popup at {anchor:?}"),
            TrayEvent::Error(e) => eprintln!("{e}"),
            _ => {}
        }
    }
    Ok(())
}
