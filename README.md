# LwkDock

A lightweight liquid glass dock for Windows 10 and 11, in black and gold. Native Rust, no installer, no admin rights, never goes online.

![The dock in the Gold Moon theme](docs/gold-moon.png)

## What it does

- Bends and blurs what is behind it through real glass, with a bright rim and a light that follows the cursor. Over a window the glass is live.
- Icons swell under the cursor, and hop while an app starts
- Starts with the apps you pinned to the taskbar, and adds whatever else is open
- Slides away as soon as a window covers it, like LwkNotch; push the cursor against the very bottom of the screen to call it back
- Shows live previews of an app's windows when you rest on its icon
- Lets you drag icons to reorder them, pull them off to remove them, and drop apps or folders in to add them
- Has the Recycle Bin at its end: drop files on it, or right-click to empty it
- Shows up on every screen
- Comes in small, medium and large

Two things are off until you want them:

- **Menu bar**: a strip of glass at the top with the app in front, network, volume, battery and time. The middle stays free for LwkNotch.
- **Replace the taskbar**: puts the Windows taskbar away while LwkDock runs. It comes back when LwkDock quits, also after a crash.

![The menu bar](docs/menu-bar.png)

## The launcher

Click the moon and a panel of glass grows out of the dock, in place of the Windows Start menu.

![The launcher](docs/launcher.png) ![Its page with files](docs/launcher-files.png)

- Just type: it finds apps, pages of the Windows settings, folders and files, and works out sums like `12*(3+4)`. Enter opens the first result, or copies the sum.
- The apps you open most are at the top, then all of them from A to Z. Uninstallers, manuals and links only show up when you search for them.
- The Files page shows what you opened lately, and the folders you use most. Look through them right there, or drag a file out to another window: that makes a copy, so nothing ever leaves its place by accident.
- Drag an app down to the dock to keep it there, or right-click it.
- It goes away by itself a second after the cursor left it. While you type it stays.
- Lock, sleep, restart and shut down are in the lower right corner. The last two ask first.
- The arrow keys, Page Up and Page Down work too, and Tab changes the page. Escape clears the search, then closes the launcher.

Folders open in whatever Windows opens them with, so LwkExplorer works if it is the default.

## Themes

| Theme | Look |
|---|---|
| **Gold Moon** | Near-black glass, gold rim and glow |
| **Clear** | Pale see-through glass with a white rim |

![The dock in the Clear theme](docs/clear.png)

![The settings window](docs/settings.png) ![Its second page](docs/settings-dock.png)

Switch between them in the settings: right-click the moon, or start `lwkdock.exe` again.

## Use it

| | |
|---|---|
| Click an app | Opens it, brings it to the front, or minimises it. With several windows, each click shows the next one. |
| Middle-click an app | New window |
| Rest on an app | Its windows as live pictures: click one to show it, or its cross to close it |
| Drag an app | Moves it. Pull it up and off the dock to remove it, or drag an open app over the line to keep it. |
| Drop a file | Apps, shortcuts and folders are added. On the Recycle Bin, files are thrown away. |
| Right-click an app | Its windows, new window, keep in or remove from the dock, close |
| Click the moon | The launcher |
| Right-click the moon | The Windows Start menu, settings, quit, and the taskbar for a moment if it is put away |
| Click the moon in the menu bar | The launcher, Task Manager, settings, lock, sleep, restart, shut down |
| Scroll over the volume | Louder or quieter |

Settings are kept in `%APPDATA%\LwkDock\settings.json`, and how often you open each app from the launcher in `launcher.json` next to it.

## Good to know

- Files are found with the search index of Windows, in your own user folder. Folders that are left out of the index are not searched.
- While its glass is live, the dock is missing from screenshots and recordings, or it would see itself in the glass. Switch off "Live glass" if you want it in them: then the glass shows a photo taken as the dock comes up.
- Live glass needs Windows 10 version 2004 or newer. Before that, it is the photo too.
- With the taskbar put away, the icons next to the clock are behind the small arrow in the menu bar.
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

The third word is where the cursor is, from 0 to 1. `rest` draws the dock without a cursor, `settings` and `settings2` the two pages of the settings window, `bar` the menu bar, and `launcher`, `search` and `files` the launcher.

## License

MIT
