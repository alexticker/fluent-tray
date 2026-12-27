# fluent-tray

Windows notification area icons and standalone Fluent-style context menus for Rust.
Use the icon and menu together, or let your application own either side.
The public API uses Rust types and physical screen coordinates. No direct dependency
on Windows bindings, NSH or an async runtime is required in your application.

## Try it on Windows

Use Rust 1.88 or newer with the MSVC toolchain. From the repository root, run one of these examples.

| Command | Behavior |
| --- | --- |
| `cargo run --example tray` | Left-click the colored dot to toggle it. Right-click for a check mark and Exit. |
| `cargo run --example reopen` | Repeatedly right-click the blue square to test the opening animation. Left-click to exit. The sample actions only log their IDs. |
| `cargo run --example icon --no-default-features --features tray` | Run an icon without the menu renderer. Click to exit. |
| `cargo run --example menu --no-default-features --features menu` | Open a standalone menu at the cursor. Escape dismisses it. |

## Add a dependency

Until the first crates.io release, use a local checkout or depend on the public Git repository.

```toml
[dependencies]
fluent-tray = { git = "https://github.com/alexticker/fluent-tray.git" }
```

Both `tray` and `menu` are enabled by default. To use one independently, set
`default-features = false` and specify `features = ["tray"]` or `features = ["menu"]`.

## Manage a tray icon

```rust
use fluent_tray::{Menu, MenuItem, Tray, TrayEvent};

fn main() -> fluent_tray::Result<()> {
    let menu = Menu::new().with(MenuItem::action("exit", "Exit"));
    let (tray, mut events) = Tray::builder()
        .tooltip("Demo")
        .menu(menu)
        .build()?;

    while let Some(event) = events.recv_blocking() {
        match event {
            TrayEvent::Click(anchor) => println!("{:?}", anchor.position),
            TrayEvent::MenuAction(id) if id == "exit" => break,
            TrayEvent::Error(err) => eprintln!("{err}"),
            _ => {}
        }
    }
    drop(tray);
    Ok(())
}
```

Each tray owns a hidden top-level window and a dedicated Windows thread.
Keep the handle alive while the icon is in use. Dropping it removes the icon,
stops its thread and closes its event stream. Multiple icons can coexist.

- Use `TrayBuilder::<Action>::default()` for typed IDs. A right-click opens the attached menu.
  Add `.menu_on_click(true)` to also open it on primary activation.
- Update state with `set_icon`, `set_tooltip`, `set_visible`, `set_menu` and `set_theme`.
  These calls wait for the owner thread and return errors to the caller.
- Use `TrayIcon::from_rgba` for dynamic images, or `Resource` and `AdaptiveResource` for
  executable icon resources. The adaptive variant follows the taskbar's light or dark setting.
- Explorer must be running for initial registration. The tray listens for `TaskbarCreated`
  and retries restoration after Explorer restarts.
- `Click`, `MiddleClick`, `ContextMenu` and `Hover` carry a `TrayAnchor`. It includes
  the position, optional icon and monitor bounds, work area, DPI and an overflow-panel hint.
  Convert physical pixels to your framework's local coordinates using the target monitor's origin and scale.

## Integrate with NSH or another UI loop

If the framework already owns the tray, enable only `menu` and open a popup from
the framework's context-menu handler. Map your actions to menu IDs in the application.
To associate the popup with an existing window, pass its Win32 `HWND` as an `isize`
to `ContextMenu::builder().owner_hwnd(hwnd)` before calling `build()`.

For a thread running a Win32 message loop in a COM STA, keep a `ContextMenu` alive
and call `show` for nonblocking display. `popup` pumps a nested loop until dismissal.

```rust
use fluent_tray::menu::{ContextMenu, Menu, MenuItem, ShowOptions};

fn choose(x: i32, y: i32) -> fluent_tray::Result<Option<String>> {
    let popup = ContextMenu::<String>::builder().build()?;
    let items = Menu::new().with(MenuItem::action("open", "Open"));
    Ok(popup.popup((x, y), &items, ShowOptions::cursor()))
}
```

For an MTA thread or a process without its own Win32 loop, use `ThreadedMenu::spawn`.
Its callbacks execute on the menu thread. Calling a blocking popup on that same
menu inside a callback returns `None` to prevent deadlock. Use `show` to queue another popup.

If this crate owns the icon, move the receiver into an async UI task and use
`while let Some(event) = events.recv().await` to update framework state on the UI thread.
Keep the tray handle in application state. Leave the menu detached to handle
`TrayEvent::ContextMenu` with your own renderer.

## Rendering and input

The popup is drawn with Windows Composition, Direct2D and DirectWrite. It follows
WinUI menu styling without hosting XAML. On Windows 11 the renderer uses a host
backdrop for acrylic when available. It uses solid colors for high contrast,
disabled transparency or unsupported backdrops. The menu supports nested and
split actions, radio groups, toggles, SVG paths, glyphs, RGBA icons, keyboard
navigation, right-to-left layout, scrolling and UI Automation.

## Source layout

- [`src/lib.rs`](src/lib.rs) exports the public API. [`types.rs`](src/types.rs) and [`error.rs`](src/error.rs) hold shared types and errors.
- [`src/tray/`](src/tray/) manages notification icons, the hidden window and Explorer events.
- [`src/menu/`](src/menu/) defines menu items, icons, options, layout, themes and accessibility.
  - [`popup/`](src/menu/popup/) handles window lifetime, input, submenus and the optional menu thread.
  - [`render/`](src/menu/render/) draws the menu and manages composition animations, acrylic and SVG paths.
- [`examples/`](examples/) includes standalone demos and the animation regression check.

## Verification

Run `cargo run --example reopen -- --check` on an unobstructed Windows desktop
to check for a one-frame flash of the previous menu. The program samples a
single vertical strip over a temporary dark window. It checks eight reopens
with 25–80 ms gaps and four refreshes while visible. A drop of more than
12 percentage points in visible height fails the check. It also verifies
that the menu still animates. No screen images are saved.

```powershell
cargo test --locked --all-features
cargo test --locked --no-default-features --features tray
cargo test --locked --no-default-features --features menu
cargo clippy --locked --all-features --all-targets -- -D warnings
```

On an interactive Windows desktop, run
`cargo test --all-features explorer_lifecycle_and_callbacks -- --ignored`
to register a temporary icon, exercise updates, simulate Explorer's restart
notification and check cleanup. The test leaves Explorer running.

## License

[MIT](LICENSE). The menu originated in Luma. Tray handling draws on Center Dot's
Windows integration.
