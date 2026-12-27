//! What belongs to the folders in the dock: opening the fan, and what is
//! chosen in it.

use super::*;
use crate::fan::{self, Act};
use crate::launch::{FIRST_PATIENCE, KEY_PATIENCE, PATIENCE};

/// A folder that was clicked and is being read.
pub(super) struct Asked {
    folder: String,
    /// The pin it belongs to.
    pin: String,
    patience: Duration,
}

impl App {
    /// The click on a folder in the dock.
    pub(super) fn toggle_fan(&mut self, i: usize, folder: String, by_key: bool) {
        let open = self.here.fan.as_ref().filter(|f| !f.sheet.closing).map(|f| f.folder == folder);
        self.close_fan(true);
        if open == Some(true) {
            return;
        }
        if let Some(l) = &mut self.here.launch {
            l.sheet.close(true);
        }
        let patience = if by_key { KEY_PATIENCE } else { FIRST_PATIENCE };
        self.here.asked = Some(Asked { folder: folder.clone(), pin: self.here.dock.items[i].pin.path.clone(), patience });
        let _ = self.folder_jobs.send(Job::Newest(folder));
    }

    /// The folder has been read.
    pub(super) fn take_news(&mut self, news: News) {
        let Some(asked) = self.here.asked.take_if(|a| a.folder == news.folder) else { return };
        let dock = &mut self.here.dock;
        let Some(i) = dock.items.iter().position(|i| i.kind == Kind::App && i.pin.path == asked.pin) else { return };
        let (m, x) = (dock.m, dock.rest(i));
        let strip = self.strip();
        let place = fan::Place {
            x: strip.left + x as i32,
            bottom: strip.bottom - (m.bar + m.margin) as i32,
            work: self.here.screen.work,
            s: m.s,
        };
        self.here.fan = None;
        match Fan::new(&self.gfx, (FAN_CLASS, self.instance), &place, news, self.theme()) {
            Ok(f) => self.here.fan = Some(f),
            Err(e) => return log!("folder: {e}"),
        }
        // Icons do not swell into it, and their names would lie on it.
        self.here.dock.hover.to = 0.0;
        self.close_peek();
        self.check_cover();
        self.fan_waits(asked.patience);
    }

    pub(super) fn draw_fan(&mut self) -> Result<()> {
        let theme = self.theme();
        let Some(f) = &mut self.here.fan else { return Ok(()) };
        if f.sheet.gone() {
            self.here.fan = None;
            self.here.dock.quiet = self.here.launch.is_some();
            self.here.dirty = true;
        } else if f.busy() {
            let dt = if animations_off() { 10.0 } else { 1.0 / 60.0 };
            let missing = f.draw(&self.gfx, theme, &self.shelf, dt)?;
            self.want_icons(missing);
        }
        Ok(())
    }

    /// Whether the cursor is at the files or on the dock below them.
    fn at_fan(&self) -> bool {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.here.fan.as_ref().is_some_and(|f| f.near(p.x, p.y)) || unsafe { PtInRect(&self.here.pad_at, p).as_bool() }
    }

    /// The cursor left. The fan goes too if it does not come back.
    pub(super) fn fan_waits(&mut self, time: Duration) {
        if let Some(f) = self.here.fan.as_mut().filter(|f| !f.sheet.closing) {
            f.sheet.until = Some(Instant::now() + time);
            self.timer(ASIDE, time.as_millis() as u32 + 10);
        }
    }

    pub(super) fn fan_stays(&mut self) {
        if let Some(f) = &mut self.here.fan {
            f.sheet.until = None;
        }
    }

    pub(super) fn fan_timer(&mut self) {
        let there = self.at_fan();
        let Some(until) = self.here.fan.as_ref().and_then(|f| f.sheet.until) else { return };
        if there {
            self.fan_stays();
        } else if let Some(left) = until.checked_duration_since(Instant::now()) {
            self.fan_waits(left);
        } else {
            self.close_fan(true);
        }
    }

    /// `back`: brings back what was in front before.
    pub(super) fn close_fan(&mut self, back: bool) {
        self.here.asked = None;
        if let Some(f) = self.here.fan.as_mut().filter(|f| !f.sheet.closing) {
            f.sheet.close(back);
            self.launcher_left();
        }
    }

    pub(super) fn handle_fan(&mut self, m: Msg) {
        let Some(f) = self.here.fan.as_mut().filter(|f| !f.sheet.closing) else { return };
        let window = f.sheet.window;
        let act = match m.msg {
            // Something else came to the front.
            WM_ACTIVATE if m.w.0 & 0xffff == 0 => return self.close_fan(false),
            WM_CLOSE => Act::Close,
            WM_KEYDOWN => {
                let act = f.key(VIRTUAL_KEY(m.w.0 as u16));
                // Whoever uses the keys needs no cursor.
                self.fan_stays();
                act
            }
            WM_CAPTURECHANGED => {
                f.let_go();
                Act::Nothing
            }
            _ => {
                let act = f.mouse(m.msg, point(m.l));
                // The window is larger than what can be seen of it.
                let (near, waits) = (m.msg != WM_MOUSELEAVE && f.near(point(m.l).0, point(m.l).1), f.sheet.until.is_some());
                if near {
                    self.fan_stays();
                } else if !waits {
                    self.fan_waits(PATIENCE);
                }
                unsafe {
                    match m.msg {
                        WM_LBUTTONDOWN => drop(SetCapture(window)),
                        WM_LBUTTONUP => {
                            let _ = ReleaseCapture();
                            self.track(window);
                        }
                        WM_MOUSEMOVE => self.track(window),
                        _ => {}
                    }
                }
                act
            }
        };
        match act {
            Act::Nothing => {}
            Act::Close => self.close_fan(true),
            Act::File(f) => {
                apps::open(&f.path);
                self.close_fan(false);
            }
            Act::Folder => {
                if let Some(f) = &self.here.fan {
                    apps::open(&f.folder);
                }
                self.close_fan(false);
            }
            Act::Carry(file) => {
                self.close_fan(true);
                unsafe {
                    let _ = ShowWindow(window, SW_HIDE);
                    let _ = ReleaseCapture();
                }
                self.carry(&file.path);
                self.launcher_left();
            }
        }
    }
}
