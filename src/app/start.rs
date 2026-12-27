//! What belongs to the launcher: opening it, and what is chosen in it.

use super::top::popup;
use super::*;
use crate::launch::{Act, FIRST_PATIENCE, ICON, KEY_PATIENCE, Launcher, Leave, Load, Missing, PATIENCE, Place, Shelf};
use crate::{clipboard, files, find};

// In the `windows` crate these need another feature.
windows_core::link!("ole32.dll" "system" fn OleInitialize(none: *const std::ffi::c_void) -> HRESULT);
windows_core::link!("shell32.dll" "system" fn SHDoDragDrop(window: HWND, data: *mut std::ffi::c_void, source: *mut std::ffi::c_void, may: u32, did: *mut u32) -> HRESULT);

/// The list of apps is read again when it is older than this.
const OLD: Duration = Duration::from_secs(60);

impl App {
    /// The click on the moon.
    pub(super) fn toggle_launcher(&mut self) {
        if let Some(l) = self.here.launch.as_mut().filter(|l| !l.sheet.closing) {
            l.sheet.close(true);
            return self.launcher_left();
        }
        self.close_menu(true);
        self.close_fan(true);
        self.close_peek();
        self.read_apps();
        // Connects to the index, which takes longer than typing a word.
        let _ = self.queries.send(String::new());
        let _ = self.folder_jobs.send(Job::Folder(None));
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
        self.launcher_waits(FIRST_PATIENCE);
    }

    /// The Windows key was tapped. Closes it, or opens it on the screen with the cursor.
    pub(super) fn key_launcher(&mut self) {
        let open = |p: &Panel| p.launch.as_ref().is_some_and(|l| !l.sheet.closing);
        if self.any(open) {
            return self.each(|a| {
                if open(&a.here) {
                    a.toggle_launcher();
                }
            });
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let there = self.others.iter().position(|o| unsafe { PtInRect(&o.screen.all, p).as_bool() });
        if let Some(i) = there {
            std::mem::swap(&mut self.here, &mut self.others[i]);
        }
        self.toggle_launcher();
        self.launcher_waits(KEY_PATIENCE);
        if let Some(i) = there {
            std::mem::swap(&mut self.here, &mut self.others[i]);
        }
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
    pub(super) fn take_apps(&mut self, list: Vec<find::Entry>, places: Vec<files::Place>) {
        self.shelf.read = Some(Instant::now());
        if list == self.shelf.list && places == self.shelf.places {
            return;
        }
        (self.shelf.list, self.shelf.places) = (list, places);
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
        let missing = first.into_iter().chain(rest).map(|i| (shelf.list[i].id.clone(), shelf.list[i].path())).collect();
        self.want_icons(missing);
    }

    /// Something for the launcher has come, if it is open.
    pub(super) fn launcher_hears(&mut self, f: impl FnOnce(&mut Launcher, &Shelf)) {
        if let Some(l) = &mut self.here.launch {
            f(l, &self.shelf);
            l.redraw();
        }
    }

    pub(super) fn want_icons(&mut self, missing: Vec<Missing>) {
        if self.shelf.px == 0 {
            self.shelf.px = (ICON * self.here.screen.scale).round() as i32;
        }
        for one in missing {
            if !self.shelf.icons.contains_key(&one.0) {
                self.shelf.icons.insert(one.0.clone(), None);
                let _ = self.slow_jobs.send(Job::Tile(one, self.shelf.px));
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
            if let Some(f) = &mut a.here.fan {
                f.sheet.dirty = true;
            }
            if let Some(m) = &mut a.here.menu {
                m.sheet.dirty = true;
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
        if l.sheet.gone() {
            self.here.launch = None;
            self.here.dock.quiet = self.here.crowned();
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

    /// Whether the cursor is on the launcher or on the dock below it.
    fn at_launcher(&self) -> bool {
        let (mut p, mut r) = (POINT::default(), RECT::default());
        unsafe {
            let _ = GetCursorPos(&mut p);
            if let Some(l) = &self.here.launch {
                let _ = GetWindowRect(l.sheet.window, &mut r);
            }
            PtInRect(&r, p).as_bool() || PtInRect(&self.here.pad_at, p).as_bool()
        }
    }

    /// The cursor left. The launcher goes too if it does not come back.
    pub(super) fn launcher_waits(&mut self, time: Duration) {
        if let Some(l) = self.here.launch.as_mut().filter(|l| !l.sheet.closing) {
            l.sheet.until = Some(Instant::now() + time);
            self.timer(OUTSIDE, time.as_millis() as u32 + 10);
        }
    }

    pub(super) fn launcher_stays(&mut self) {
        if let Some(l) = &mut self.here.launch {
            l.sheet.until = None;
        }
    }

    pub(super) fn launcher_timer(&mut self) {
        let there = self.at_launcher();
        let Some(l) = self.here.launch.as_mut().filter(|l| !l.sheet.closing) else { return };
        let Some(until) = l.sheet.until else { return };
        if there {
            l.sheet.until = None;
        } else if let Some(left) = until.checked_duration_since(Instant::now()) {
            self.launcher_waits(left);
        } else {
            l.sheet.close(true);
            self.launcher_left();
        }
    }

    /// The dock may go away again.
    pub(super) fn launcher_left(&mut self) {
        self.timer(LEAVE, STAY);
        self.check_cover();
    }

    pub(super) fn handle_launcher(&mut self, m: Msg) {
        let Some(l) = self.here.launch.as_mut().filter(|l| !l.sheet.closing) else { return };
        let window = l.sheet.window;
        match m.msg {
            WM_MOUSELEAVE => self.launcher_waits(PATIENCE),
            // Whoever types needs no cursor.
            WM_KEYDOWN | WM_CHAR | WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN => self.launcher_stays(),
            _ => {}
        }
        let Some(l) = &mut self.here.launch else { return };
        let asked = l.state.query.clone();
        let act = match m.msg {
            // Something else came to the front.
            WM_ACTIVATE if m.w.0 & 0xffff == 0 => {
                l.sheet.close(false);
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
                        WM_LBUTTONUP => {
                            let _ = ReleaseCapture();
                            // While it was held, nothing told that the cursor left.
                            self.track(window);
                        }
                        WM_MOUSEMOVE => self.track(window),
                        _ => {}
                    }
                }
                match carried.filter(|_| m.msg == WM_MOUSEMOVE) {
                    Some((Load::App(e), _)) if point(m.l).1 >= self.here.pad_at.top => self.hand_over(e, m.l),
                    Some((Load::File(f), true)) => return self.carry_out(&f),
                    _ => {}
                }
                act
            }
        };
        if let Some(l) = self.here.launch.as_ref().filter(|l| l.state.query != asked && l.state.seeking) {
            let _ = self.queries.send(l.state.query.clone());
        }
        self.launcher_act(act);
    }

    fn launcher_act(&mut self, act: Act) {
        let Some(window) = self.here.launch.as_ref().map(|l| l.sheet.window) else { return };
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
            // With whatever this kind of file is opened. Folders go to the
            // file manager that is the default.
            Act::File(f) => apps::open(&f.path),
            Act::Window(folder) => apps::open(&folder),
            Act::FileMenu(f, x, y) => return self.file_menu(window, &f, x, y),
            Act::Go(folder) => {
                let _ = self.folder_jobs.send(Job::Folder(folder.clone()));
                return self.launcher_hears(|l, shelf| l.state.go(folder, shelf));
            }
        }
        if let Some(l) = &mut self.here.launch {
            l.sheet.close(back);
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
        if !self.at_launcher() {
            self.launcher_waits(PATIENCE);
        }
    }

    fn file_menu(&mut self, window: HWND, f: &files::Item, x: i32, y: i32) {
        const OPEN: usize = 1;
        const FOLDER: usize = 2;
        const KEEP: usize = 3;
        let mut items = vec![(OPEN, if f.folder { "Open in a window" } else { "Open" }), (FOLDER, "Show the folder it is in")];
        // What the dock can hold.
        let pin = apps::pin_of(&f.path);
        if pin.as_ref().is_some_and(|p| self.in_dock(p).is_none()) {
            items.extend([(0, ""), (KEEP, "Keep in dock")]);
        }
        match (popup(window, x, y, &items), pin) {
            (OPEN, _) => self.launcher_act(Act::File(f.clone())),
            (FOLDER, _) => {
                if let Some(up) = std::path::Path::new(&f.path).parent() {
                    self.launcher_act(Act::Go(Some(up.to_string_lossy().into_owned())));
                }
            }
            (KEEP, Some(pin)) => {
                self.settings.pins.get_or_insert_default().push(pin);
                settings::save(&self.settings);
                self.refresh();
            }
            _ => {}
        }
        if !self.at_launcher() {
            self.launcher_waits(PATIENCE);
        }
    }

    /// A file was dragged out of the launcher, which makes room for it. Others
    /// get a copy of it or a link: it never leaves its place this way.
    fn carry_out(&mut self, f: &files::Item) {
        if let Some(l) = &mut self.here.launch {
            l.let_go();
            l.sheet.close(true);
            unsafe {
                let _ = ShowWindow(l.sheet.window, SW_HIDE);
                let _ = ReleaseCapture();
            }
        }
        self.carry(&f.path);
        self.launcher_left();
    }

    /// Lets Windows carry a file, until the mouse button is let go.
    pub(super) fn carry(&self, path: &str) {
        const COPY_OR_LINK: u32 = 1 | 4;
        let drag = || unsafe {
            OleInitialize(std::ptr::null()).ok()?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            let mut did = 0;
            // Comes back when the mouse button is let go.
            SHDoDragDrop(self.here.pad, data.as_raw(), std::ptr::null_mut(), COPY_OR_LINK, &mut did).ok()
        };
        if let Err(e) = drag() {
            log!("dragging a file: {e}");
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
