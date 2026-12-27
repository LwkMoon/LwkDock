//! What belongs to the menu bar, the wallpaper behind it, and the taskbar that
//! it can stand in for.

use super::*;
use crate::bar::{Shown, Spot};
use std::os::windows::process::CommandExt;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;

const START: usize = 1;
const TASKS: usize = 2;
const WINDOWS: usize = 3;
const SETTINGS: usize = 4;
const LOCK: usize = 5;
const SLEEP: usize = 6;
const RESTART: usize = 7;
const OFF: usize = 8;
const QUIT: usize = 9;

impl App {
    pub(super) fn apply_taskbar(&mut self) {
        taskbar::set(self.settings.replace_taskbar);
    }

    /// Makes, places or removes the menu bar of this screen.
    pub(super) fn fit_bar(&mut self) -> Result<()> {
        if !self.settings.menu_bar {
            (self.here.bar, self.here.bar_wall) = (None, None);
            return Ok(());
        }
        if self.here.bar.is_none() {
            self.here.bar = Some(Bar::new(BAR_CLASS, self.instance, WM_BAR)?);
        }
        let screen = self.here.screen;
        if let Some(b) = &mut self.here.bar
            && let Some(strip) = b.place(&self.gfx, screen.all, screen.scale)?
        {
            self.here.bar_wall = None;
            let _ = self.jobs.send(Job::Wallpaper(screen.all, strip));
        }
        Ok(())
    }

    pub(super) fn ask_wallpaper(&mut self) {
        let strips = [Some(self.here.strip), self.here.bar.as_ref().map(|b| b.at)];
        for strip in strips.into_iter().flatten() {
            let _ = self.jobs.send(Job::Wallpaper(self.here.screen.all, strip));
        }
    }

    /// Does nothing if it is for another place, or for a size from before.
    pub(super) fn take_wallpaper(&mut self, b: &Backdrop, strip: RECT) {
        let for_bar = self.here.bar.as_ref().is_some_and(|b| b.at == strip);
        if !for_bar && strip != self.here.strip {
            return;
        }
        match self.gfx.scene(&b.sharp, &b.soft) {
            Ok(s) if for_bar => {
                self.here.bar_wall = Some((s, picture::bright(&b.soft)));
                if let Some(b) = &mut self.here.bar {
                    b.dirty = true;
                }
            }
            Ok(s) => self.here.wall = Some(s),
            Err(e) => log!("wallpaper: {e}"),
        }
    }

    /// Once a minute, and when the menu bar is switched on or off.
    pub(super) fn tick(&mut self) {
        self.ticking = self.settings.menu_bar;
        if !self.ticking {
            self.sound = None;
            return;
        }
        // Made again each time: other speakers may be in use by now.
        self.sound = None;
        self.sound = Sound::new(hwnd(VIEW.get()), WM_SOUND).ok();
        let _ = self.jobs.send(Job::Status);
        self.fill_bars();
        main_timer(TICK, status::next_minute());
    }

    pub(super) fn fill_bars(&mut self) {
        if !self.settings.menu_bar {
            return;
        }
        let front = unsafe { GetForegroundWindow() };
        let mut buf = [0u16; 200];
        let n = unsafe { GetWindowTextW(front, &mut buf) }.max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        let known = self.here.dock.items.iter().find(|i| i.windows.contains(&(front.0 as isize)));
        let (app, title) = match known {
            // The name comes a moment after the window.
            Some(i) if i.pin.name.is_empty() => (title, String::new()),
            Some(i) => (i.pin.name.clone(), title),
            None if matches!(apps::class(front).as_str(), "Progman" | "WorkerW" | "") => ("Desktop".into(), String::new()),
            // A menu, or the dock itself: what was in front before still counts.
            None if apps::is_shell(front) || apps::is_own(front) => {
                let old = self.here.bar.as_ref().map(|b| b.shown.clone()).unwrap_or_default();
                (old.app, old.title)
            }
            None => (title, String::new()),
        };
        let shown = Shown {
            app,
            title,
            status: self.status.clone(),
            volume: self.sound.as_ref().map(Sound::level),
            clock: status::clock(),
            open: false,
        };
        let (volume, battery) = (shown.volume, shown.status.battery);
        self.each(|a| {
            let open = a.here.center.as_ref().is_some_and(|c| !c.sheet.closing);
            if let Some(b) = &mut a.here.bar {
                b.set(Shown { open, ..shown.clone() });
            }
            a.center_hears(volume, battery);
        });
    }

    pub(super) fn handle_bar(&mut self, m: Msg) {
        let Some(b) = &mut self.here.bar else { return };
        let (window, at) = (b.window, point(m.l));
        match m.msg {
            // Another bar came or went, so there may be another place for it.
            WM_BAR if m.w.0 as u32 == ABN_POSCHANGED => self.refit = true,
            WM_MOUSEMOVE => {
                b.point(Some(at));
                self.track(window);
            }
            WM_MOUSELEAVE => b.point(None),
            WM_MOUSEWHEEL if b.under(at.0, at.1) == Some(Spot::Sound) => {
                let turned = (m.w.0 >> 16) as i16 as f32 / 120.0;
                if let Some(s) = &self.sound {
                    s.change(turned * 0.04);
                }
            }
            WM_LBUTTONUP => match b.under(at.0, at.1) {
                Some(Spot::Moon) => self.moon_menu(window),
                // Its slider is in there.
                Some(Spot::Center | Spot::Sound) => self.toggle_center(),
                Some(Spot::Network) => apps::open("ms-settings:network"),
                Some(Spot::Battery) => apps::open("ms-settings:batterysaver"),
                Some(Spot::Clock) => apps::open("ms-settings:dateandtime"),
                None => {}
            },
            WM_RBUTTONUP => self.moon_menu(window),
            _ => {}
        }
    }

    fn moon_menu(&mut self, window: HWND) {
        let Some(at) = self.here.bar.as_ref().map(|b| b.at) else { return };
        let chosen = popup(
            window,
            at.left + 6,
            at.bottom,
            &[
                (START, "Launcher"),
                (TASKS, "Task Manager"),
                (WINDOWS, "Windows settings"),
                (0, ""),
                (SETTINGS, "LwkDock settings"),
                (QUIT, "Quit LwkDock"),
                (0, ""),
                (LOCK, "Lock"),
                (SLEEP, "Sleep"),
                (RESTART, "Restart..."),
                (OFF, "Shut down..."),
            ],
        );
        match chosen {
            START => self.toggle_launcher(),
            TASKS => apps::open("taskmgr.exe"),
            WINDOWS => apps::open("ms-settings:"),
            SETTINGS => self.open_settings(),
            QUIT => self.quit = true,
            LOCK => lock(),
            SLEEP => sleep(),
            RESTART => leave("Restart this PC now?", "/r"),
            OFF => leave("Shut down this PC now?", "/s"),
            _ => {}
        }
    }
}

pub(super) fn lock() {
    unsafe {
        let _ = LockWorkStation();
    }
}

pub(super) fn sleep() {
    // Takes until the PC wakes up again.
    std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) });
}

/// Asks first. Apps with unsaved work can still stop it.
pub(super) fn leave(question: &'static str, how: &'static str) {
    std::thread::spawn(move || {
        let look = MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND;
        if unsafe { MessageBoxW(None, &HSTRING::from(question), w!("LwkDock"), look) } == IDOK {
            const NO_WINDOW: u32 = 0x0800_0000;
            if let Err(e) = std::process::Command::new("shutdown.exe").args([how, "/t", "0"]).creation_flags(NO_WINDOW).spawn() {
                log!("shutdown: {e}");
            }
        }
    });
}

/// Shows a menu that hangs down from a place. Returns what was chosen, or 0.
pub(super) fn popup(owner: HWND, x: i32, y: i32, items: &[(usize, &str)]) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for (id, text) in items {
            let kind = if *id == 0 { MF_SEPARATOR } else { MF_STRING };
            let _ = AppendMenuW(menu, kind, *id, &HSTRING::from(*text));
        }
        let before = GetForegroundWindow();
        // Without this, a click elsewhere would not close the menu.
        let _ = SetForegroundWindow(owner);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_TOPALIGN | TPM_LEFTALIGN, x, y, None, owner, None).0 as usize;
        let _ = DestroyMenu(menu);
        if chosen == 0 {
            let _ = SetForegroundWindow(before);
        }
        chosen
    }
}
