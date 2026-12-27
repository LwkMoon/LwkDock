//! What belongs to the launcher: opening it, and what is chosen in it.

use super::top::popup;
use super::*;
use crate::launch::{Act, Launcher, Leave, Place, ICON};
use crate::{clipboard, find};
use std::time::Duration;

/// The list of apps is read again when it is older than this.
const OLD: Duration = Duration::from_secs(60);

impl App {
    /// The click on the moon.
    pub(super) fn toggle_launcher(&mut self) {
        if let Some(l) = self.here.launch.as_mut().filter(|l| !l.closing) {
            l.close(true);
            return self.launcher_left();
        }
        self.close_peek();
        self.read_apps();
        let px = (ICON * self.here.screen.scale).round() as i32;
        if px > self.shelf.px {
            self.shelf.icons.clear();
            self.shelf.px = px;
        }
        let place = self.launcher_place();
        let (theme, class) = (self.theme(), (LAUNCH_CLASS, self.instance));
        self.here.launch = None;
        match Launcher::new(&self.gfx, class, &place, picture::photo(place.window().0), theme) {
            Ok(mut l) => {
                l.state.fill(&self.shelf, &self.dock_names());
                self.here.launch = Some(l);
            }
            Err(e) => return log!("launcher: {e}"),
        }
        self.here.dock.hover.to = 0.0;
        self.close_peek();
        self.check_cover();
    }

    fn launcher_place(&self) -> Place {
        let (strip, dock) = (self.strip(), &self.here.dock);
        Place {
            x: strip.left + dock.bar.cx() as i32,
            moon: strip.left + dock.spot(0).cx() as i32,
            bottom: strip.bottom - (dock.m.bar + dock.m.margin) as i32,
            work: self.here.screen.work,
            s: dock.m.s,
        }
    }

    fn dock_names(&self) -> Vec<String> {
        self.here.dock.items.iter().filter(|i| i.pinned && i.kind == Kind::App).map(|i| i.pin.name.clone()).collect()
    }

    pub(super) fn read_apps(&mut self) {
        if self.shelf.read.is_none_or(|t| t.elapsed() > OLD) {
            let _ = self.slow_jobs.send(Job::Apps);
        }
    }

    /// The list of apps is there.
    pub(super) fn take_apps(&mut self, list: Vec<find::Entry>) {
        self.shelf.read = Some(Instant::now());
        if list == self.shelf.list {
            return;
        }
        self.shelf.list = list;
        self.each(|a| {
            let names = a.dock_names();
            if let Some(l) = &mut a.here.launch {
                l.state.fill(&a.shelf, &names);
                l.redraw();
            }
        });
        // Those that are seen first, so that they are there when it opens.
        let shelf = &self.shelf;
        let first = find::favourites(&shelf.list, &shelf.used, &self.dock_names(), 6);
        let rest = (0..shelf.list.len()).filter(|i| !shelf.list[*i].dull).take(24);
        let ids = first.into_iter().chain(rest).map(|i| shelf.list[i].id.clone()).collect();
        self.want_icons(ids);
    }

    pub(super) fn want_icons(&mut self, ids: Vec<String>) {
        if self.shelf.px == 0 {
            self.shelf.px = (ICON * self.here.screen.scale).round() as i32;
        }
        for id in ids {
            if !self.shelf.icons.contains_key(&id) {
                self.shelf.icons.insert(id.clone(), None);
                let _ = self.slow_jobs.send(Job::Tile(id, self.shelf.px));
            }
        }
    }

    pub(super) fn take_tile(&mut self, id: String, size: i32, image: Option<Image>) {
        if size != self.shelf.px {
            return;
        }
        let bitmap = image.and_then(|i| self.here.surface.as_ref()?.bitmap(&i).ok());
        self.shelf.icons.insert(id, bitmap);
        self.each(|a| {
            if let Some(l) = &mut a.here.launch {
                l.redraw();
            }
        });
    }

    pub(super) fn draw_launcher(&mut self) -> Result<()> {
        if self.here.launch.is_none() {
            return Ok(());
        }
        let (place, theme) = (self.launcher_place(), self.theme());
        let Some(l) = &mut self.here.launch else { return Ok(()) };
        l.point_at(&place);
        if l.gone() {
            self.here.launch = None;
            self.here.dock.quiet = false;
            self.here.dirty = true;
            return Ok(());
        }
        if l.busy() {
            let dt = if animations_off() { 10.0 } else { 1.0 / 60.0 };
            let missing = l.draw(&self.gfx, (theme, self.settings.glass), &self.shelf, dt)?;
            self.want_icons(missing);
        }
        Ok(())
    }

    /// The dock may go away again.
    fn launcher_left(&mut self) {
        self.timer(LEAVE, STAY);
        self.check_cover();
    }

    pub(super) fn handle_launcher(&mut self, m: Msg) {
        let Some(l) = self.here.launch.as_mut().filter(|l| !l.closing) else { return };
        let window = l.window;
        let act = match m.msg {
            // Something else came to the front.
            WM_ACTIVATE if m.w.0 & 0xffff == 0 => {
                l.close(false);
                return self.launcher_left();
            }
            WM_CLOSE => Act::Close,
            WM_KEYDOWN => l.key(VIRTUAL_KEY(m.w.0 as u16), &self.shelf),
            WM_CHAR => {
                l.typed(m.w.0 as u16, &self.shelf, clipboard::read);
                Act::Nothing
            }
            WM_MOUSEWHEEL => {
                l.wheel((m.w.0 >> 16) as i16 as f32 / 120.0);
                l.redraw();
                Act::Nothing
            }
            WM_CAPTURECHANGED => {
                l.let_go();
                Act::Nothing
            }
            _ => {
                let act = l.mouse(m.msg, point(m.l), &self.shelf);
                let carried = l.carried();
                unsafe {
                    match m.msg {
                        WM_LBUTTONDOWN => drop(SetCapture(window)),
                        WM_LBUTTONUP => drop(ReleaseCapture()),
                        WM_MOUSEMOVE => self.track(window),
                        _ => {}
                    }
                }
                if let Some(e) = carried.filter(|_| m.msg == WM_MOUSEMOVE && point(m.l).1 >= self.here.pad_at.top) {
                    self.hand_over(e, m.l);
                }
                act
            }
        };
        self.launcher_act(act);
    }

    fn launcher_act(&mut self, act: Act) {
        let Some(window) = self.here.launch.as_ref().map(|l| l.window) else { return };
        let mut back = false;
        match act {
            Act::Nothing => return,
            Act::Close => back = true,
            Act::App(e) => {
                let entry = &self.shelf.list[e];
                apps::open(&entry.path());
                self.shelf.used.count(&entry.id);
            }
            Act::Page(address) => apps::open(address),
            Act::Copy(text) => {
                clipboard::write(&text, window);
                back = true;
            }
            Act::Leave(how) => leave(how),
            Act::Menu(e, x, y) => return self.app_menu(window, e, x, y),
        }
        if let Some(l) = &mut self.here.launch {
            l.close(back);
        }
        self.launcher_left();
    }

    fn app_menu(&mut self, window: HWND, e: usize, x: i32, y: i32) {
        const OPEN: usize = 1;
        const KEEP: usize = 2;
        let pin = apps::pin_of_app(&self.shelf.list[e]);
        let there = self.in_dock(&pin);
        let pinned = there.is_some_and(|i| self.here.dock.items[i].pinned);
        match popup(window, x, y, &[(OPEN, "Open"), (0, ""), (KEEP, if pinned { "Remove from dock" } else { "Keep in dock" })]) {
            OPEN => self.launcher_act(Act::App(e)),
            KEEP => match there {
                Some(i) => self.keep(i),
                None => {
                    self.settings.pins.get_or_insert_default().push(pin);
                    settings::save(&self.settings);
                    self.refresh();
                }
            },
            _ => {}
        }
    }

    /// Where the app is in the dock.
    fn in_dock(&self, pin: &settings::Pin) -> Option<usize> {
        self.here.dock.items.iter().position(|i| i.kind == Kind::App && i.grow.to > 0.0 && apps::same_pin(&i.pin, pin))
    }

    /// An app was dragged from the launcher down to the dock, which carries it
    /// from here on.
    fn hand_over(&mut self, e: usize, at: LPARAM) {
        let pin = apps::pin_of_app(&self.shelf.list[e]);
        if self.in_dock(&pin).is_none() {
            let x = (point(at).0 - self.strip().left) as f32;
            let dock = &self.here.dock;
            let before = dock.items.iter().zip(&dock.placed).filter(|(i, p)| i.kind == Kind::App && i.pinned && p.x + p.w / 2.0 < x).count();
            let mut pins = self.settings.pins.clone().unwrap_or_default();
            pins.insert(before.min(pins.len()), pin.clone());
            let open = apps::windows(&mut self.known);
            for pin in self.here.dock.sync(&pins, &open) {
                let _ = self.jobs.send(Job::Icon(pin, self.icon_px));
            }
            self.here.dock.layout();
        }
        let Some(i) = self.in_dock(&pin) else { return };
        let item = &mut self.here.dock.items[i];
        if item.bitmap.is_none() {
            // Until the larger one is loaded.
            item.bitmap = self.shelf.icons.get(&self.shelf.list[e].id).cloned().flatten();
        }
        if let Some(l) = &mut self.here.launch {
            l.let_go();
        }
        self.here.dock.cursor.jump((point(at).0 - self.strip().left) as f32);
        self.here.dock.grab(i);
        unsafe { SetCapture(self.here.pad) };
        self.mouse_at(at);
    }
}

/// Locks the PC, or switches it off after a question.
pub(super) fn leave(how: Leave) {
    match how {
        Leave::Lock => top::lock(),
        Leave::Sleep => top::sleep(),
        Leave::Restart => top::leave("Restart this PC now?", "/r"),
        Leave::Off => top::leave("Shut down this PC now?", "/s"),
    }
}
