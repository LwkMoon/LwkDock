//! What belongs to the menu of an icon: what is in it, and what is chosen.

use super::*;
use crate::launch::{FIRST_PATIENCE, PATIENCE};
use crate::menu::{self, Act, Do, entry};
use crate::recent;

/// The menu comes after this long, with recent files or without. In milliseconds.
const HURRY: u32 = 300;
/// So many windows of an app at most.
const WINDOWS: usize = 5;

/// An icon with a menu that is about to open.
pub(super) struct Called {
    pin: String,
}

impl App {
    /// The right click on an icon, or on the dock next to them.
    pub(super) fn call_menu(&mut self, i: Option<usize>, x: i32) {
        let of = i.map(|i| self.name_in_menu(i));
        let same = self.here.menu.as_ref().is_some_and(|m| !m.sheet.closing && m.of == of);
        self.close_menu(true);
        self.close_fan(true);
        self.close_peek();
        if same {
            return;
        }
        if let Some(l) = &mut self.here.launch {
            l.sheet.close(true);
        }
        match i.map(|i| &self.here.dock.items[i]).filter(|item| item.kind == Kind::App && apps::folder_of(&item.pin).is_none()) {
            Some(item) => {
                self.here.called_menu = Some(Called { pin: item.pin.path.clone() });
                let _ = self.folder_jobs.send(Job::Recent(item.pin.clone()));
                self.timer(HASTE, HURRY);
            }
            None => self.open_menu(i, x, recent::Found::default()),
        }
    }

    /// Tells the icons apart, also those that are no apps.
    fn name_in_menu(&self, i: usize) -> String {
        let item = &self.here.dock.items[i];
        if item.kind == Kind::App { item.pin.path.clone() } else { format!("{:?}", item.kind) }
    }

    /// The recent files are there, or it took too long.
    pub(super) fn take_recent(&mut self, path: Option<&str>, found: recent::Found) {
        let Some(called) = self.here.called_menu.take_if(|c| path.is_none_or(|p| p == c.pin)) else { return };
        self.stop(HASTE);
        let i = self.here.dock.items.iter().position(|i| i.kind == Kind::App && i.pin.path == called.pin);
        if let Some(i) = i.filter(|_| !self.hidden()) {
            self.open_menu(Some(i), 0, found);
        }
    }

    fn open_menu(&mut self, i: Option<usize>, x: i32, found: recent::Found) {
        let of = i.map(|i| self.name_in_menu(i));
        let groups = match i.map(|i| &self.here.dock.items[i]) {
            Some(item) if item.kind == Kind::App => {
                let title = |w: &isize| {
                    let mut buf = [0u16; 200];
                    let n = unsafe { GetWindowTextW(hwnd(*w), &mut buf) } as usize;
                    entry(&String::from_utf16_lossy(&buf[..n]), Do::Show(*w))
                };
                let open = item.windows.len();
                let mut last = vec![entry(if open == 0 { "Open" } else { "New window" }, Do::Open)];
                last.extend(found.private.map(|l| entry("New private window", Do::Private(l))));
                last.push(entry(if item.pinned { "Remove from dock" } else { "Keep in dock" }, Do::Keep));
                if open > 0 {
                    last.push(entry(if open == 1 { "Close" } else { "Close all windows" }, Do::CloseAll));
                }
                let folders = found.folders.into_iter().map(|l| entry(&l.title.clone(), Do::Folder(l)));
                let files = folders.chain(recent::words(&found.files).iter().zip(found.files).map(|(w, f)| entry(w, Do::File(f)))).collect();
                vec![item.windows.iter().take(WINDOWS).map(title).collect(), files, last]
            }
            Some(item) if item.kind == Kind::Bin => {
                let mut all = vec![entry("Open", Do::Open)];
                if self.here.dock.bin_full {
                    all.push(entry("Empty Recycle Bin...", Do::EmptyBin));
                }
                vec![all]
            }
            on => {
                let mut all = Vec::new();
                if on.is_some() {
                    all.push(entry("Windows Start menu", Do::StartMenu));
                }
                if self.settings.replace_taskbar {
                    all.push(entry("Show the taskbar for a moment", Do::Taskbar));
                }
                all.push(entry("LwkDock settings", Do::Settings));
                vec![all, vec![entry("Quit LwkDock", Do::Quit)]]
            }
        };
        let strip = self.strip();
        let (m, x) = (self.here.dock.m, i.map_or(x, |i| strip.left + self.here.dock.rest(i) as i32));
        let place = menu::Place { x, bottom: strip.bottom - (m.bar + m.margin) as i32, work: self.here.screen.work, s: m.s };
        self.here.menu = None;
        match Menu::new(&self.gfx, (MENU_CLASS, self.instance), &place, (of, groups), picture::photo, self.theme()) {
            Ok(m) => self.here.menu = Some(m),
            Err(e) => return log!("menu: {e}"),
        }
        // Icons do not swell into it, and their names would lie on it.
        self.here.dock.hover.to = 0.0;
        self.close_peek();
        self.check_cover();
        self.menu_waits(FIRST_PATIENCE);
    }

    pub(super) fn draw_menu(&mut self) -> Result<()> {
        let theme = (self.theme(), self.settings.glass);
        let Some(m) = &mut self.here.menu else { return Ok(()) };
        if m.sheet.gone() {
            self.here.menu = None;
            self.here.dock.quiet = self.here.crowned();
            self.here.dirty = true;
        } else if m.sheet.busy() {
            let missing = m.draw(&self.gfx, theme, &self.shelf, if animations_off() { 10.0 } else { 1.0 / 60.0 })?;
            self.want_icons(missing);
        }
        Ok(())
    }

    /// The cursor left. The menu goes too if it does not come back.
    pub(super) fn menu_waits(&mut self, time: Duration) {
        if let Some(m) = self.here.menu.as_mut().filter(|m| !m.sheet.closing) {
            m.sheet.until = Some(Instant::now() + time);
            self.timer(IDLE, time.as_millis() as u32 + 10);
        }
    }

    pub(super) fn menu_stays(&mut self) {
        if let Some(m) = &mut self.here.menu {
            m.sheet.until = None;
        }
    }

    pub(super) fn menu_timer(&mut self) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let Some(m) = &self.here.menu else { return };
        let Some(until) = m.sheet.until else { return };
        if unsafe { PtInRect(&m.sheet.at, p).as_bool() || PtInRect(&self.here.pad_at, p).as_bool() } {
            self.menu_stays();
        } else if let Some(left) = until.checked_duration_since(Instant::now()) {
            self.menu_waits(left);
        } else {
            self.close_menu(true);
        }
    }

    /// `back`: brings back what was in front before.
    pub(super) fn close_menu(&mut self, back: bool) {
        self.here.called_menu = None;
        if let Some(m) = self.here.menu.as_mut().filter(|m| !m.sheet.closing) {
            m.sheet.close(back);
            self.launcher_left();
        }
    }

    pub(super) fn handle_menu(&mut self, m: Msg) {
        let Some(menu) = self.here.menu.as_mut().filter(|m| !m.sheet.closing) else { return };
        let window = menu.sheet.window;
        let act = match m.msg {
            // Something else came to the front.
            WM_ACTIVATE if m.w.0 & 0xffff == 0 => return self.close_menu(false),
            WM_CLOSE => Act::Close,
            WM_KEYDOWN => {
                let act = menu.key(VIRTUAL_KEY(m.w.0 as u16));
                // Whoever uses the keys needs no cursor.
                self.menu_stays();
                act
            }
            WM_MOUSELEAVE => {
                let act = menu.mouse(m.msg, (0, 0));
                self.menu_waits(PATIENCE);
                act
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP => {
                let act = menu.mouse(m.msg, point(m.l));
                self.track(window);
                self.menu_stays();
                act
            }
            _ => Act::Nothing,
        };
        match act {
            Act::Nothing => {}
            Act::Close => self.close_menu(true),
            Act::Do(what) => self.menu_does(what),
        }
    }

    fn menu_does(&mut self, what: Do) {
        let of = self.here.menu.as_ref().and_then(|m| m.of.clone());
        // Those that bring nothing else to the front.
        self.close_menu(matches!(what, Do::Keep | Do::CloseAll | Do::EmptyBin | Do::Taskbar));
        let i = (0..self.here.dock.items.len()).find(|i| of.as_ref() == Some(&self.name_in_menu(*i)));
        match (what, i) {
            (Do::Show(w), _) => apps::show(w),
            (Do::File(f), Some(i)) => recent::open(&self.here.dock.items[i].pin, &f),
            (Do::Folder(l) | Do::Private(l), _) => recent::follow(l),
            (Do::Open, Some(i)) if self.here.dock.items[i].kind == Kind::Bin => apps::open(apps::BIN),
            (Do::Open, Some(i)) => self.open(i),
            (Do::Keep, Some(i)) => self.keep(i),
            (Do::CloseAll, Some(i)) => self.here.dock.items[i].windows.iter().for_each(|w| apps::close(*w)),
            (Do::EmptyBin, _) => apps::empty_bin(),
            (Do::StartMenu, _) => winkey::windows_menu(),
            (Do::Taskbar, _) => taskbar::lend(),
            (Do::Settings, _) => self.open_settings(),
            (Do::Quit, _) => self.quit = true,
            // The app has gone meanwhile.
            (_, None) => {}
        }
    }
}
