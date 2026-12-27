# LwkDock

A lightweight liquid glass dock for Windows 10 and 11, in black and gold. Native Rust, no installer, no admin rights, never goes online.

## What it does

- Bends and blurs your wallpaper through real glass, with a bright rim and a light that follows the cursor
- Icons swell under the cursor, and hop while an app starts
- Starts with the apps you pinned to the taskbar, and adds whatever else is open
- Slides away when a window needs the room; rest the cursor on the lower edge to call it back
- Leaves the Windows taskbar alone

## Themes

| Theme | Look |
|---|---|
| **Gold Moon** | Near-black glass, gold rim and glow |
| **Clear** | Pale see-through glass with a white rim |

Switch between them in the settings: right-click the moon, or start `lwkdock.exe` again.

## Use it

| | |
|---|---|
| Click an app | Opens it, brings it to the front, or minimises it. With several windows, each click shows the next one. |
| Middle-click an app | New window |
| Right-click an app | Its windows, new window, keep in or remove from the dock, close |
| Click the moon | Windows Start menu |
| Right-click the moon | Settings, quit |

Settings are kept in `%APPDATA%\LwkDock\settings.json`.

## Build it

Needs [Rust](https://rustup.rs) with the MSVC toolchain.

```powershell
cargo build --release
```

`cargo test` runs the tests. To draw the dock into a picture without starting it:

```powershell
lwkdock --shot out.png gold-moon 0.5
```

The third word is where the cursor is, from 0 to 1. `rest` draws the dock without a cursor, and `settings` the settings window.

## License

MIT
