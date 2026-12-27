# LwkDock

A lightweight liquid glass dock for Windows 10 and 11, in black and gold. Native Rust, no installer, no admin rights, never goes online.

**[Website](https://dock.lwkmoon.dev)** &middot; [Releases](https://github.com/LwkMoon/LwkDock/releases)

![The dock in the Gold Moon theme](docs/gold-moon.png)

## Download

1. Get `LwkDock.exe` from the [latest release](https://github.com/LwkMoon/LwkDock/releases/latest) and put it in a folder where it can stay.
2. Start it. Windows may say "Windows protected your PC", as the file is not signed: click "More info", then "Run anyway".
3. Right-click the moon for the settings. "Start with Windows" is in there.

To remove it, switch off "Start with Windows", right-click the moon, choose "Quit LwkDock", and delete the file. The settings are in `%APPDATA%\LwkDock`.

This is an early version. So far it has been tried on one laptop with Windows 10 and one screen. If something is off on Windows 11, with more screens or in games, please [open an issue](https://github.com/LwkMoon/LwkDock/issues).

## What it does

- Bends and blurs what is behind it through real glass, with a bright rim and a light that follows the cursor. Over a window the glass is live.
- Icons swell under the cursor, and hop while an app starts
- Starts with the apps you pinned to the taskbar, and adds whatever else is open
- Slides away as soon as a window covers it, like LwkNotch; push the cursor against the very bottom of the screen to call it back
- Lights up in gold under an app that wants you, until you open it. If its window title starts with a number, like "(3) Chat", that is next to the name when you point at the icon.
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

Click the moon or tap the Windows key, and a panel of glass grows out of the dock, in place of the Windows Start menu.

![The launcher](docs/launcher.png) ![Its page with files](docs/launcher-files.png)

- Just type: it finds apps, pages of the Windows settings, folders and files, and works out sums like `12*(3+4)`. Enter opens the first result, or copies the sum.
- The apps you open most are at the top, then all of them from A to Z. Uninstallers, manuals and links only show up when you search for them.
- The Files page shows what you opened lately, and the folders you use most. Look through them right there, or drag a file out to another window: that makes a copy, so nothing ever leaves its place by accident.
- Drag an app down to the dock to keep it there, or right-click it.
- It goes away by itself a second after the cursor left it, or after ten seconds if you opened it with the Windows key and touch nothing. While you type it stays.
- Lock, sleep, restart and shut down are in the lower right corner. The last two ask first.
- The arrow keys, Page Up and Page Down work too, and Tab changes the page. Escape clears the search, then closes the launcher.

Folders open in whatever Windows opens them with, so LwkExplorer works if it is the default.

## Folders in the dock

Drop a folder on the dock, for example Downloads. A click on it fans out what is newest in there.

![A folder in the dock](docs/folder.png)

- Click a file to open it, or drag it out to another window, which gets a copy.
- Photos and videos show a small picture of what is in them.
- The button at the end opens the whole folder, in whatever Windows opens folders with. A middle click on the folder in the dock does the same right away.
- The six newest, fewer on a low screen. Hidden files and unfinished downloads are left out.
- The arrow keys and Enter work too. Another click or Escape closes it, and it goes away by itself a second after the cursor left it.

## The menu of an app

Right-click an app in the dock to jump back into what you did with it.

![The menu of an app](docs/menu.png)

- Its open windows, then the last five files you opened with it. A file opens in that app, not in the usual one for its kind.
- For editors like VS Code, up to three of the five are the project folders used last.
- Browsers also get "New private window".
- The files come from the lists that Windows keeps itself. If an app shows none, it does not tell Windows about them, or recent items are switched off in the Windows settings.
- The arrow keys and Enter work too, and Escape closes it.

## The control centre

Click the small arrow in the menu bar, next to the network. It needs the menu bar to be switched on.

![The control centre](docs/control-centre.png)

- Wi-Fi and Bluetooth: the round button switches it, the words next to it open its page in the Windows settings.
- What is playing, with back, pause and next
- Dark mode, keep awake (no sleep while it is on), night light and a screenshot of a part of the screen
- Thick sliders for brightness and sound. Scroll over them, or click the speaker to mute it.
- The icons that Windows hides next to its clock, right in the panel. Left, right and double clicks go to the app, as always.
- It goes away by itself a second after the cursor left it.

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
| Click a folder | Its newest files. A middle click opens the folder itself. |
| Middle-click an app | New window |
| Rest on an app | Its windows as live pictures: click one to show it, or its cross to close it |
| Drag an app | Moves it. Pull it up and off the dock to remove it, or drag an open app over the line to keep it. |
| Drop a file | Apps, shortcuts and folders are added. On the Recycle Bin, files are thrown away. |
| Right-click an app | Its windows, the files you opened with it last, new window, keep in or remove from the dock, close |
| Click the moon, or tap the Windows key | The launcher. Another tap closes it. |
| Windows key and 1 to 9 | The app at that place in the dock, just like a click on it. 0 is the tenth. |
| Windows key, Shift and a number | New window of that app |
| Hold the Windows key | The dock comes out and shows the numbers |
| Right-click the moon | The Windows Start menu, settings, quit, and the taskbar for a moment if it is put away |
| Click the moon in the menu bar | The launcher, Task Manager, settings, lock, sleep, restart, shut down |
| Click the arrow or the volume in the menu bar | The control centre |
| Scroll over the volume | Louder or quieter |

Settings are kept in `%APPDATA%\LwkDock\settings.json`, and how often you open each app from the launcher in `launcher.json` next to it.

## Good to know

- Other shortcuts such as Win+E stay as they are, and Ctrl+Esc still opens the Windows Start menu. In a game that fills the screen the Windows key does what it always did. To have it back everywhere, switch off "Windows key" in the settings.
- For that key LwkDock has to see key presses. It only looks at the Windows key and what is pressed with it, and keeps nothing.
- While a program that runs as administrator is in front, Windows does not show key presses to other apps, so there the key opens the Windows Start menu, and numbers go by the Windows taskbar.
- The gold light comes on when an app flashes, like it would in the Windows taskbar, or when the number in its title goes up. Windows does not let other apps read the badges and progress bars of the taskbar, so those are not shown.
- Files are found with the search index of Windows, in your own user folder. Folders that are left out of the index are not searched.
- While its glass is live, the dock is missing from screenshots and recordings, or it would see itself in the glass. Switch off "Live glass" if you want it in them: then the glass shows a photo taken as the dock comes up.
- Files that are only in the cloud show a plain icon, as a picture of them would download them. Folders in the network open in a window right away.
- Live glass needs Windows 10 version 2004 or newer. Before that, it is the photo too.
- The control centre shows the hidden icons next to the clock. With the taskbar put away, it shows the others too, apart from those that are in the menu bar anyway.
- There is no official way to those icons. It works in Windows 10. Newer versions of Windows 11 keep them where other apps cannot get at them, and then that part is left out.
- Night light opens its page in the settings, as Windows lets no other app switch it. Brightness only works for a built-in screen.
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

The third word is where the cursor is, from 0 to 1. `rest` draws the dock without a cursor, `settings` and `settings2` the two pages of the settings window, `bar` the menu bar, `center` the control centre, and `launcher`, `search` and `files` the launcher.

## License

MIT
