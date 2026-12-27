//! What belongs to the control centre: opening it, and what is clicked in it.

use super::*;
use crate::center::{self, Act, Center, Shown, tiles};
use crate::launch::{FIRST_PATIENCE, PATIENCE};
use crate::system::Order;
use crate::tray;
use windows::Win32::System::Power::*;

/// While it is open, it looks this often for what has changed.
const LOOK: u32 = 2000;

/// Asks the PC, and passes orders on. Some of that takes seconds.
pub(super) fn helper(view: isize) -> (Sender<Order>, Receiver<Done>) {
    let (orders, inbox) = channel::<Order>();
    let (outbox, done) = channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut all = false;
        while let Ok(first) = inbox.recv() {
            let batch: Vec<Order> = std::iter::once(first).chain(inbox.try_iter()).collect();
            // A slider sends more than can be done. Only the newest counts.
            let bright = |o: &Order| matches!(o, Order::Brightness(_));
            let newest = batch.iter().rposition(bright);
            for (i, order) in batch.iter().enumerate() {
                match order {
                    Order::Read(a) => all = *a,
                    o if bright(o) && Some(i) != newest => {}
                    o => system::obey(*o),
                }
            }
            if batch.iter().all(bright) {
                continue;
            }
            if batch.iter().any(|o| matches!(o, Order::PlayPause | Order::Next | Order::Back)) {
                // The player needs a moment.
                std::thread::sleep(Duration::from_millis(300));
            }
            for news in [|a| Done::Tray(tray::read(a)), |_| Done::System(system::read())] {
                if outbox.send(news(all)).is_err() {
                    return;
                }
                unsafe {
                    let _ = PostMessageW(Some(hwnd(view)), WM_DONE, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
    (orders, done)
}

impl App {
    /// The click on the arrow.
    pub(super) fn toggle_center(&mut self) {
        if let Some(c) = self.here.center.as_mut().filter(|c| !c.sheet.closing) {
            c.sheet.close(true);
            return self.fill_bars();
        }
        let Some((x, top)) = self.here.bar.as_ref().and_then(Bar::arrow) else { return };
        self.look();
        self.close_peek();
        let screen = self.here.screen;
        let at = center::place(x, top, screen.all, screen.scale);
        let shown = Shown {
            system: self.system.clone(),
            volume: self.sound.as_ref().map(Sound::level),
            battery: status::battery(),
            awake: self.awake,
            tray: self.tray_tiles(),
        };
        self.here.center = None;
        let class = (CENTER_CLASS, self.instance);
        match Center::new(&self.gfx, class, (x, at), screen.scale, picture::photo(at), self.theme(), shown) {
            Ok(c) => self.here.center = Some(c),
            Err(e) => return log!("control centre: {e}"),
        }
        self.center_waits(FIRST_PATIENCE);
        self.timer(NEWS, LOOK);
        self.fill_bars();
    }

    /// Asks for the state of everything in it.
    pub(super) fn look(&self) {
        // Where the taskbar is away, nothing else shows the icons next to it.
        let _ = self.orders.send(Order::Read(self.settings.replace_taskbar));
    }

    fn tray_tiles(&self) -> Vec<center::Tile> {
        tiles(&self.tray, |i| self.here.surface.as_ref()?.bitmap(i).ok())
    }

    pub(super) fn center_news(&mut self) {
        if self.here.center.as_ref().is_some_and(|c| !c.sheet.closing) {
            self.look();
            self.timer(NEWS, LOOK);
        }
    }

    pub(super) fn take_system(&mut self, system: system::State) {
        self.each(|a| {
            if let Some(c) = &mut a.here.center {
                c.sheet.dirty |= c.state.take(system.clone());
            }
        });
        self.system = system;
    }

    pub(super) fn take_tray(&mut self, icons: Vec<tray::Icon>) {
        if icons == self.tray {
            return;
        }
        log!("{} icons next to the clock", icons.len());
        self.tray = icons;
        self.each(|a| {
            let tiles = a.tray_tiles();
            if let Some(c) = &mut a.here.center {
                c.state.shown.tray = tiles;
                c.sheet.dirty = true;
            }
        });
    }

    /// The volume or the battery changed.
    pub(super) fn center_hears(&mut self, volume: Option<f32>, battery: Option<(u8, bool)>) {
        if let Some(c) = &mut self.here.center {
            let volume = if c.held() { c.state.shown.volume } else { volume };
            let shown = &mut c.state.shown;
            c.sheet.dirty |= (shown.volume, shown.battery) != (volume, battery);
            (shown.volume, shown.battery) = (volume, battery);
        }
    }

    pub(super) fn draw_center(&mut self) -> Result<()> {
        let theme = (self.theme(), self.settings.glass);
        let Some(c) = &mut self.here.center else { return Ok(()) };
        if c.sheet.gone() {
            self.here.center = None;
        } else if c.sheet.busy() {
            c.draw(&self.gfx, theme, if animations_off() { 10.0 } else { 1.0 / 60.0 })?;
        }
        Ok(())
    }

    /// Whether the cursor is on it, or on the bar it hangs from.
    fn at_center(&self) -> bool {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let bar = self.here.bar.as_ref().is_some_and(|b| b.under(p.x, p.y).is_some() && unsafe { PtInRect(&b.at, p).as_bool() });
        bar || self.here.center.as_ref().is_some_and(|c| c.held() || c.has(p.x, p.y))
    }

    /// The cursor left. It goes away too if the cursor does not come back.
    fn center_waits(&mut self, time: Duration) {
        if let Some(c) = self.here.center.as_mut().filter(|c| !c.sheet.closing) {
            c.sheet.until = Some(Instant::now() + time);
            self.timer(BESIDE, time.as_millis() as u32 + 10);
        }
    }

    pub(super) fn center_timer(&mut self) {
        let there = self.at_center();
        let Some(c) = self.here.center.as_mut().filter(|c| !c.sheet.closing) else { return };
        let Some(until) = c.sheet.until else { return };
        if let Some(left) = until.checked_duration_since(Instant::now()) {
            self.center_waits(left);
        } else if there {
            // On the bar, for example. Nothing tells when it leaves from there.
            self.center_waits(PATIENCE);
        } else {
            self.close_center(true);
        }
    }

    fn close_center(&mut self, back: bool) {
        if let Some(c) = &mut self.here.center {
            c.sheet.close(back);
        }
        self.fill_bars();
    }

    pub(super) fn handle_center(&mut self, m: Msg) {
        let Some(c) = self.here.center.as_mut().filter(|c| !c.sheet.closing) else { return };
        let window = c.sheet.window;
        let act = match m.msg {
            // Something else came to the front, such as the menu of an icon.
            WM_ACTIVATE if m.w.0 & 0xffff == 0 => return self.close_center(false),
            WM_CLOSE => Act::Close,
            WM_KEYDOWN if m.w.0 == VK_ESCAPE.0 as usize => Act::Close,
            WM_MOUSEWHEEL => c.wheel((m.w.0 >> 16) as i16 as f32 / 120.0),
            WM_CAPTURECHANGED => {
                c.let_go();
                Act::Nothing
            }
            _ => {
                let act = c.mouse(m.msg, point(m.l));
                match m.msg {
                    WM_MOUSEMOVE | WM_LBUTTONDOWN => c.sheet.until = None,
                    WM_MOUSELEAVE => self.center_waits(PATIENCE),
                    _ => {}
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
        self.center_act(act);
    }

    fn center_act(&mut self, act: Act) {
        match act {
            Act::Nothing => {}
            Act::Close => self.close_center(true),
            Act::Order(order) => {
                let _ = self.orders.send(order);
                if matches!(order, Order::Wifi(_)) {
                    // The bar shows it too, once there is a connection.
                    main_timer(TICK, 4000);
                }
            }
            Act::Volume(v) => {
                if let Some(s) = &self.sound {
                    s.set(v);
                }
            }
            Act::Mute => {
                if let Some(s) = &self.sound {
                    s.mute();
                }
            }
            Act::Awake => {
                self.awake = !self.awake;
                keep_awake(self.awake);
                let on = self.awake;
                self.each(|a| {
                    if let Some(c) = &mut a.here.center {
                        (c.state.shown.awake, c.sheet.dirty) = (on, true);
                    }
                });
            }
            Act::Open(page) => {
                apps::open(page);
                self.close_center(false);
            }
            Act::Shot => {
                self.close_center(true);
                // Not before it is out of the picture.
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(350));
                    apps::open("ms-screenclip:");
                });
            }
            Act::Lock => {
                self.close_center(false);
                top::lock();
            }
            // The app may open a window or a menu, and then this one goes. If it
            // does nothing yet, there can be a second click.
            Act::Tray(i, how) => {
                if let Some(icon) = self.tray.get(i)
                    && !tray::click(icon, how)
                {
                    log!("an icon next to the clock cannot be clicked");
                }
            }
        }
    }
}

/// Windows forgets this by itself when the dock ends.
fn keep_awake(on: bool) {
    let what = if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
    unsafe { SetThreadExecutionState(what) };
}
