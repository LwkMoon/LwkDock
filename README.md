# LwkDock

A lightweight liquid glass dock for Windows 10 and 11, in black and gold. Native Rust, no installer, no admin rights, never goes online.

![The dock in the Gold Moon theme](docs/gold-moon.png)

## What it does

- Bends and blurs your wallpaper through real glass, with a bright rim and a light that follows the cursor
- Icons swell under the cursor, and hop while an app starts
- Starts with the apps you pinned to the taskbar, and adds whatever else is open
- Slides away as soon as a window covers it, like LwkNotch; push the cursor against the very bottom of the screen to call it back
- Comes in small, medium and large
- Leaves the Windows taskbar alone

## Themes

| Theme | Look |
|---|---|
| **Gold Moon** | Near-black glass, gold rim and glow |
| **Clear** | Pale see-through glass with a white rim |

![The dock in the Clear theme](docs/clear.png)

![The settings window](docs/settings.png)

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

## Good to know

- It lives on the main screen only.
- Over an open window, the glass shows a photo of it taken as the dock comes up, so what moves behind it stands still in the glass.
- `lwkdock --quit` closes a running dock.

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
