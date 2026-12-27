//! The windows on the screen, and what happens when something changes.
//!
//! There are two: the view is large, shows the dock and lets every click
//! through. The pad is invisible, lies exactly on the dock and takes the mouse.
//!
//! Windows calls `on_message` at any time, even while the app is busy. So it
//! only writes down what happened, and the loop in `run` deals with it.

use crate::apps::{self, Id, hwnd};
use crate::dock::*;
use crate::edge::{self, Zone};
use crate::gfx::*;
use crate::peek::{Hit, Peek, Place};
use crate::picture::{self, Backdrop, Image, high, wide};
use crate::prefs::{Action, Prefs};
use crate::settings::{self, Hide, Settings};
use crate::theme::{self, Theme};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

pub const VIEW_CLASS: PCWSTR = w!("LwkDock.View");
const PAD_CLASS: PCWSTR = w!("LwkDock.Pad");
const PREFS_CLASS: PCWSTR = w!("LwkDock.Settings");
const PEEK_CLASS: PCWSTR = w!("LwkDock.Peek");

pub const WM_SETTINGS: u32 = WM_APP + 1;
pub const WM_QUIT_DOCK: u32 = WM_APP + 2;
/// Something from the worker is ready.
const WM_DONE: u32 = WM_APP + 3;
/// The cursor came to the lower edge of the screen, or left it.
const WM_EDGE: u32 = WM_APP + 4;
/// Something changed in the Recycle Bin.
const WM_BIN: u32 = WM_APP + 5;

// Timers.
const REFRESH: usize = 1;
const DWELL: usize = 2;
const LEAVE: usize = 3;
const WALLPAPER: usize = 4;
const SAVE: usize = 5;
const COVER: usize = 6;
const PEEK: usize = 7;

// In milliseconds, the same as in LwkNotch.
/// How long the cursor rests on the edge before the dock comes out.
const REST_ON_EDGE: u32 = 250;
/// The dock goes away this long after the cursor left it...
const STAY: u32 = 450;
/// ...and stays longer at first, as it takes a moment to reach it.
const STAY_AT_FIRST: u32 = STAY + 1200;
/// How long the cursor rests on an icon before its windows are shown.
const REST_ON_ICON: u32 = 380;

struct Msg {
    window: isize,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
}

thread_local! {
    static INBOX: RefCell<Vec<Msg>> = const { RefCell::new(Vec::new()) };
    static VIEW: Cell<isize> = const { Cell::new(0) };
    static REFRESH_DUE: Cell<bool> = const { Cell::new(false) };
    static COVER_DUE: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn on_message(window: HWND, msg: u32, w: WPARAM, mut l: LPARAM) -> LRESULT {
    let class = unsafe { GetClassLongPtrW(window, GCL_CBWNDEXTRA) };
    let pad = class == PAD_EXTRA as usize;
    let wanted = matches!(
        msg,
        WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_MBUTTONUP
            | WM_RBUTTONUP
            | WM_KEYDOWN
            | WM_TIMER
            | WM_CLOSE
            | WM_DISPLAYCHANGE
            | WM_DPICHANGED
            | WM_SETTINGCHANGE
            | WM_SETTINGS
            | WM_QUIT_DOCK
            | WM_DONE
            | WM_EDGE
            | WM_BIN
            | WM_DROPFILES
            | WM_CAPTURECHANGED
    );
    if wanted {
        if pad && (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) {
            // The pad moves, so its own coordinates would soon be wrong.
            let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            unsafe {
                let _ = ClientToScreen(window, &mut p);
            }
            l = LPARAM((p.x as u16 as isize) | ((p.y as u16 as isize) << 16));
        }
        INBOX.with_borrow_mut(|q| q.push(Msg { window: window.0 as isize, msg, w, l }));
    }
    if matches!(msg, WM_SETTINGS | WM_QUIT_DOCK) {
        // The loop in `run` waits for as long as a menu is open.
        unsafe {
            let _ = EndMenu();
        }
    }
    match msg {
        WM_MOUSEACTIVATE if pad => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE | WM_TIMER | WM_DPICHANGED | WM_DROPFILES => LRESULT(0),
        _ => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

/// Marks the classes of the windows that take the mouse but never the keyboard.
const PAD_EXTRA: i32 = 8;

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, window: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || child != 0 || window.is_invalid() {
        return;
    }
    let after = |due: &'static std::thread::LocalKey<Cell<bool>>, timer, ms| {
        if !due.replace(true) {
            unsafe { SetTimer(Some(hwnd(VIEW.get())), timer, ms, None) };
        }
    };
    after(&COVER_DUE, COVER, 40);
    // A window that only moves changes nothing in the dock itself.
    if event != EVENT_OBJECT_LOCATIONCHANGE {
        after(&REFRESH_DUE, REFRESH, 80);
    }
}

/// The main screen.
#[derive(Clone, Copy, PartialEq)]
pub struct Screen {
    pub all: RECT,
    /// Without the taskbar.
    pub work: RECT,
    pub scale: f32,
}

impl Screen {
    pub fn main() -> Self {
        unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            Self { all: info.rcMonitor, work: info.rcWork, scale: x as f32 / 96.0 }
        }
    }
}

/// How large icons have to be loaded to stay sharp.
pub fn icon_size(m: &Metrics, s: &Settings) -> i32 {
    if m.icon * (1.0 + s.magnification) > 130.0 { 256 } else { 128 }
}

enum Job {
    Icon(settings::Pin, i32),
    Wallpaper(RECT, RECT),
    /// Looks whether there is something in the Recycle Bin.
    Bin,
}

enum Done {
    Icon(String, Option<Image>, String),
    Wallpaper(Backdrop, RECT),
    Bin(bool),
}

/// Icons and wallpapers take a while, so another thread loads them.
fn worker(view: isize) -> (Sender<Job>, Receiver<Done>) {
    let (jobs, inbox) = channel();
    let (outbox, done) = channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for job in inbox {
            let result = match job {
                Job::Icon(pin, size) => Done::Icon(pin.path.clone(), picture::icon(&pin.path, size), apps::name_of(&pin)),
                Job::Bin => Done::Bin(apps::bin_full()),
                Job::Wallpaper(screen, strip) => Done::Wallpaper(picture::wallpaper(screen, strip), strip),
            };
            if outbox.send(result).is_err() {
                break;
            }
            unsafe {
                let _ = PostMessageW(Some(hwnd(view)), WM_DONE, WPARAM(0), LPARAM(0));
            }
        }
    });
    (jobs, done)
}

struct App {
    instance: HINSTANCE,
    gfx: Gfx,
    view: HWND,
    pad: HWND,
    surface: Option<Surface>,
    screen: Screen,
    settings: Settings,
    dock: Dock,
    prefs: Option<Prefs>,
    /// The wallpaper, and a photo of what covers it.
    wall: Option<Scene>,
    photo: Option<Scene>,
    /// The dock came up over a window, so its glass shows the photo.
    over_window: bool,
    /// Size of the loaded icons.
    icon_px: i32,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    known: HashMap<isize, Id>,
    hooks: Vec<HWINEVENTHOOK>,
    front_hook: Option<(u32, HWINEVENTHOOK)>,
    /// A window lies where the dock is.
    covered: bool,
    /// An app fills the whole screen.
    full: bool,
    /// A game has the screen for itself.
    game: bool,
    /// The view is on the screen. It is not while the dock is away.
    shown: bool,
    /// The cursor called the dock back, or is on it.
    called: bool,
    on_pad: bool,
    /// Where a mouse button went down, on the screen.
    pressed_at: (i32, i32),
    peek: Option<Peek>,
    /// The app whose windows are to be shown, and whether the cursor is on them.
    peek_at: Option<String>,
    on_peek: bool,
    bin_watch: u32,
    pad_at: RECT,
    dirty: bool,
    last: Option<Instant>,
    quit: bool,
}

pub fn run(show_settings: bool) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default();
        for (class, extra) in [(VIEW_CLASS, 0), (PAD_CLASS, PAD_EXTRA), (PREFS_CLASS, 0), (PEEK_CLASS, PAD_EXTRA)] {
            let c = WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: instance,
                hIcon: icon,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: class,
                cbWndExtra: extra,
                ..Default::default()
            };
            RegisterClassW(&c);
        }
        dark_menus();
        let quiet = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let make = |ex, class| CreateWindowExW(ex, class, w!("LwkDock"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None);
        let view = make(quiet | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, VIEW_CLASS)?;
        let pad = make(quiet, PAD_CLASS)?;
        // Nearly invisible: windows that cannot be seen at all get no clicks.
        SetLayeredWindowAttributes(pad, COLORREF(0), 1, LWA_ALPHA)?;
        DragAcceptFiles(pad, true);
        VIEW.set(view.0 as isize);

        let mut settings = settings::load();
        if settings.pins.is_none() {
            settings.pins = Some(apps::taskbar_pins());
            settings::save(&settings);
        }
        crate::autostart::repair();
        edge::start(view, WM_EDGE);
        let (jobs, done) = worker(view.0 as isize);
        let screen = Screen::main();
        let dock = Dock::new(Metrics::new(&settings, screen.scale, wide(&screen.work) as f32));
        let mut app = App {
            instance,
            gfx: Gfx::new()?,
            view,
            pad,
            surface: None,
            screen,
            settings,
            dock,
            prefs: None,
            wall: None,
            photo: None,
            over_window: false,
            icon_px: 0,
            jobs,
            done,
            known: HashMap::new(),
            hooks: Vec::new(),
            front_hook: None,
            covered: false,
            full: false,
            game: false,
            shown: false,
            called: false,
            on_pad: false,
            pressed_at: (0, 0),
            peek: None,
            peek_at: None,
            on_peek: false,
            bin_watch: 0,
            pad_at: RECT::default(),
            dirty: false,
            last: None,
            quit: false,
        };
        // Only what can change the dock: another window in front, minimised or
        // restored, moved by hand, opened, closed, or on another desktop.
        for (from, to) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            app.hooks.push(SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
        }
        app.bin_watch = apps::watch_bin(view, WM_BIN);
        app.fit_screen()?;
        app.refresh();
        if show_settings {
            app.open_settings();
        }
        app.main_loop();
        app.end();
    }
    Ok(())
}

/// Menus follow the dark mode of Windows. There is no official call for it.
unsafe fn dark_menus() {
    unsafe {
        if let Ok(lib) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            && let Some(f) = GetProcAddress(lib, PCSTR(135 as _))
        {
            let set_preferred_app_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_preferred_app_mode(1);
        }
    }
}

impl App {
    fn main_loop(&mut self) {
        let mut msg = MSG::default();
        while !self.quit {
            // Nothing can be drawn before the wallpaper is there.
            let ready = self.wall.is_some();
            let peeking = self.peek.as_ref().is_some_and(Peek::busy);
            let busy = ready && (self.dirty || self.dock.moving()) || peeking || self.prefs.as_ref().is_some_and(|p| p.dirty);
            unsafe {
                // Sleeps here while nothing moves.
                if !busy {
                    self.last = None;
                    if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                        break;
                    }
                    DispatchMessageW(&msg);
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    DispatchMessageW(&msg);
                }
            }
            for m in INBOX.take() {
                self.handle(m);
            }
            if let Some(p) = &mut self.prefs
                && p.dirty
                && let Err(e) = p.draw(&self.gfx, &self.settings)
            {
                self.lost(e);
            }
            if self.wall.is_some() && (self.dirty || self.dock.moving()) {
                self.frame();
            }
            let theme = self.theme();
            if let Some(p) = &mut self.peek
                && p.busy()
                && let Err(e) = p.draw(&self.gfx, theme, 1.0 / 60.0)
            {
                self.lost(e);
            }
        }
    }

    fn end(&mut self) {
        unsafe {
            for h in self.hooks.drain(..).chain(self.front_hook.take().map(|h| h.1)) {
                let _ = UnhookWinEvent(h);
            }
            edge::watch(Vec::new());
            self.peek = None;
            let _ = SHChangeNotifyDeregister(self.bin_watch);
            self.surface = None;
            if let Some(p) = self.prefs.take() {
                p.close();
            }
            let _ = DestroyWindow(self.pad);
            let _ = DestroyWindow(self.view);
        }
        settings::save(&self.settings);
    }

    fn theme(&self) -> &'static Theme {
        theme::get(&self.settings.theme)
    }

    // ---------------------------------------------------------------- drawing

    fn strip(&self) -> RECT {
        let w = self.screen.work;
        RECT { top: w.bottom - self.dock.m.height as i32, ..w }
    }

    /// Makes the view as large as the settings and the screen ask for.
    fn fit_screen(&mut self) -> Result<()> {
        self.screen = Screen::main();
        self.dock.m = Metrics::new(&self.settings, self.screen.scale, wide(&self.screen.work) as f32);
        self.dock.gain = self.settings.magnification;
        self.dock.layout();
        let r = self.strip();
        let (w, h) = (wide(&r) as u32, high(&r) as u32);
        if self.surface.as_ref().is_none_or(|s| (s.width, s.height) != (w, h)) {
            self.surface = None;
            self.photo = None;
            self.surface = Some(Surface::window(&self.gfx, self.view, w, h)?);
            let _ = self.jobs.send(Job::Wallpaper(self.screen.all, r));
        }
        unsafe {
            SetWindowPos(self.view, Some(HWND_TOPMOST), r.left, r.top, w as i32, h as i32, SWP_NOACTIVATE | SWP_NOREDRAW)?;
        }
        self.dirty = true;
        Ok(())
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = self.last.replace(now).map_or(1.0 / 60.0, |l| (now - l).as_secs_f32()).min(0.05);
        self.dirty = false;
        if animations_off() {
            self.dock.step(10.0);
        }
        self.dock.step(dt);
        self.place_pad();
        if self.hidden() && !self.dock.slide.moving() {
            return self.show_view(false);
        }
        let photo = self.photo.as_ref().filter(|_| self.over_window);
        let scene = photo.or(self.wall.as_ref());
        let (Some(surface), Some(scene)) = (&self.surface, scene) else { return };
        let drawn = self.dock.draw(&self.gfx, surface, scene, self.theme(), &self.settings).and_then(|_| surface.present());
        if let Err(e) = drawn {
            self.lost(e);
        }
    }

    /// The graphics card went away, for example for a driver update.
    fn lost(&mut self, e: Error) {
        log!("drawing: {e}");
        self.surface = None;
        self.peek = None;
        (self.wall, self.photo) = (None, None);
        self.dock.items.iter_mut().for_each(|i| (i.bitmap, i.asked) = (None, false));
        if let Some(p) = &mut self.prefs {
            p.forget_surface();
        }
        match Gfx::new() {
            Ok(g) => {
                self.gfx = g;
                if self.fit_screen().is_err() {
                    self.quit = true;
                }
                self.refresh();
            }
            Err(e) => {
                log!("no graphics: {e}");
                self.quit = true;
            }
        }
    }

    // ------------------------------------------------------- where the mouse is

    fn hidden(&self) -> bool {
        self.dock.slide.to > 0.5
    }

    /// Lays the pad on the dock.
    fn place_pad(&mut self) {
        let (strip, b, m) = (self.strip(), self.dock.bar, self.dock.m);
        let (l, r) = (strip.left + b.x.floor() as i32, strip.left + b.right().ceil() as i32);
        let mut height = m.bar + m.margin;
        if self.dock.hover.to > 0.0 {
            // Up to the top of the largest icon.
            height = height.max(m.margin + m.under + m.icon * (1.0 + self.settings.magnification));
        }
        let top = strip.bottom - height.ceil() as i32;
        let at = RECT { left: l, top, right: r, bottom: strip.bottom };
        if at != self.pad_at {
            self.pad_at = at;
            unsafe {
                let _ = SetWindowPos(self.pad, Some(HWND_TOPMOST), l, top, r - l, strip.bottom - top, SWP_NOACTIVATE | SWP_NOREDRAW);
            }
        }
    }

    /// Where the cursor calls the dock: as wide as the dock, at the very edge of
    /// the screen, which is below the taskbar.
    fn zone(&self) -> Zone {
        let (left, b) = (self.strip().left as f32, self.dock.bar);
        let half = (b.w / 2.0).max(150.0 * self.dock.m.s);
        Zone { left: (left + b.cx() - half) as i32, right: (left + b.cx() + half) as i32, bottom: self.screen.all.bottom }
    }

    /// Decides whether the dock is out or away.
    fn show_or_hide(&mut self) {
        let away = self.game
            || match self.settings.hide {
                Hide::Never => self.full && !self.called,
                Hide::Smart => (self.covered || self.full) && !self.called,
                Hide::Always => !self.called,
            };
        if !self.covered {
            self.over_window = false;
        } else if !away && self.dock.slide.x > 0.99 && !self.dock.slide.moving() {
            // The dock is out of sight now, so it is not in the photo.
            self.photo = picture::photo(self.strip()).and_then(|b| self.gfx.scene(&b.sharp, &b.soft)).ok();
            self.over_window = true;
        }
        self.dock.slide.to = away as i32 as f32;
        if away {
            (self.peek, self.peek_at, self.on_peek) = (None, None, false);
            // A hidden window is not told that the mouse left it.
            (self.on_pad, self.dock.hover.to, self.dock.pressed) = (false, 0.0, None);
        } else {
            self.show_view(true);
        }
        self.place_pad();
        unsafe {
            let _ = ShowWindow(self.pad, if away { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
        edge::watch(if away && !self.game { vec![self.zone()] } else { Vec::new() });
        self.dirty = true;
    }

    /// Off the screen while the dock is away, so it cannot slow a game down.
    fn show_view(&mut self, on: bool) {
        if std::mem::replace(&mut self.shown, on) == on {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.view, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if on {
                // The pad has to stay above the view.
                for w in [self.view, self.pad] {
                    let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.view), id, ms, None) };
    }

    fn stop(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.view), id);
        }
    }

    fn mouse_at(&mut self, l: LPARAM) {
        let (at, strip) = (point(l), self.strip());
        let (x, y) = ((at.0 - strip.left) as f32, (at.1 - strip.top) as f32);
        if !self.on_pad {
            self.on_pad = true;
            self.track(self.pad);
            if self.settings.bin {
                let _ = self.jobs.send(Job::Bin);
            }
        }
        if self.dock.hover.x < 0.02 {
            self.dock.cursor.jump(x);
        }
        self.dock.cursor.to = x;
        self.stop(LEAVE);
        if !self.hidden() {
            self.called = true;
            self.dock.hover.to = 1.0;
        }
        self.dirty = true;

        let far = (at.0 - self.pressed_at.0).abs().max((at.1 - self.pressed_at.1).abs()) as f32 > 6.0 * self.dock.m.s;
        if let Some(i) = self.dock.pressed.filter(|i| far && self.dock.items[*i].kind == Kind::App) {
            self.dock.grab(i);
            self.close_peek();
            unsafe { SetCapture(self.pad) };
        }
        if self.dock.drag.is_some() {
            return self.dock.drag_to(x, y);
        }
        if self.dock.pressed.is_none() {
            self.aim();
        }
    }

    fn track(&self, window: HWND) {
        let size = size_of::<TRACKMOUSEEVENT>() as u32;
        let mut t = TRACKMOUSEEVENT { cbSize: size, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
        unsafe {
            let _ = TrackMouseEvent(&mut t);
        }
    }

    fn mouse_left(&mut self) {
        if self.dock.drag.is_some() {
            return;
        }
        self.on_pad = false;
        self.dock.pressed = None;
        // The cursor may be on its way to the windows above.
        if self.peek.is_none() {
            self.dock.hover.to = 0.0;
        }
        self.stop(PEEK);
        self.peek_at = self.peek.as_ref().map(|p| p.of.clone());
        self.timer(LEAVE, STAY);
        self.dirty = true;
    }

    /// Lets go of the icon that was dragged.
    fn drop_icon(&mut self) {
        if let Some(pins) = self.dock.release() {
            self.settings.pins = Some(pins);
            settings::save(&self.settings);
            self.refresh();
        }
        let mut p = POINT::default();
        unsafe {
            let _ = ReleaseCapture();
            let _ = GetCursorPos(&mut p);
            if !PtInRect(&self.pad_at, p).as_bool() {
                self.mouse_left();
            }
        }
        self.dirty = true;
    }

    // ------------------------------------------------- the windows of one app

    /// Looks which windows the cursor asks for.
    fn aim(&mut self) {
        let item = self.dock.pointed().map(|i| &self.dock.items[i]);
        let wanted = item.filter(|i| self.settings.previews && !i.windows.is_empty()).map(|i| i.pin.path.clone());
        if wanted != self.peek_at {
            self.peek_at = wanted;
            self.timer(PEEK, if self.peek.is_some() { 90 } else { REST_ON_ICON });
        }
    }

    fn show_peek(&mut self) {
        let old = self.peek.take();
        let first = old.is_none();
        let i = self.peek_at.as_ref().and_then(|p| self.dock.items.iter().position(|i| i.kind == Kind::App && i.pin.path == *p));
        if let Some(i) = i.filter(|_| !self.hidden() && self.dock.drag.is_none()) {
            let (item, m, strip) = (&self.dock.items[i], self.dock.m, self.strip());
            let grown = m.margin + m.under + m.icon * (1.0 + self.settings.magnification);
            let place = Place {
                x: strip.left + self.dock.spot(i).cx() as i32,
                bottom: strip.bottom - (grown.max(m.bar + m.margin) + 5.0 * m.s) as i32,
                work: self.screen.work,
                s: m.s,
            };
            let window = (PEEK_CLASS, self.instance);
            match Peek::new(&self.gfx, window, &item.pin.path, &item.windows, item.bitmap.clone(), &place, first) {
                Ok(p) => self.peek = Some(p),
                Err(e) => log!("windows of an app: {e}"),
            }
        }
        // The old one only goes when the new one is there, so nothing flickers.
        if let (Some(new), Some(_)) = (&mut self.peek, &old) {
            let theme = theme::get(&self.settings.theme);
            let _ = new.draw(&self.gfx, theme, 1.0 / 60.0);
        }
        drop(old);
        self.on_peek = false;
        self.dock.quiet = self.peek.is_some();
        self.dirty = true;
    }

    /// Until the cursor points at another icon.
    fn close_peek(&mut self) {
        self.stop(PEEK);
        self.peek = None;
        (self.on_peek, self.dock.quiet) = (false, false);
    }

    fn handle_peek(&mut self, m: Msg) {
        let Some(p) = &mut self.peek else { return };
        let (window, at) = (p.window, point(m.l));
        match m.msg {
            WM_MOUSEMOVE => {
                p.point(Some(at));
                if !std::mem::replace(&mut self.on_peek, true) {
                    self.track(window);
                }
                self.stop(LEAVE);
                self.stop(PEEK);
                self.dock.hover.to = 1.0;
            }
            WM_MOUSELEAVE => {
                p.point(None);
                self.on_peek = false;
                self.timer(LEAVE, STAY);
            }
            WM_LBUTTONUP | WM_MBUTTONUP => match p.hit(at.0, at.1) {
                Some(Hit::Show(w)) if m.msg == WM_LBUTTONUP => {
                    apps::show(w);
                    self.close_peek();
                    self.dock.hover.to = 0.0;
                    self.timer(LEAVE, STAY);
                }
                Some(Hit::Show(w) | Hit::Close(w)) => apps::close(w),
                None => {}
            },
            _ => {}
        }
        self.dirty = true;
    }

    /// Files were let go over the dock.
    fn dropped(&mut self, files: Vec<String>) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.dock.cursor.to = (p.x - self.strip().left) as f32;
        let at = self.dock.pointed();
        if at.is_some_and(|i| self.dock.items[i].kind == Kind::Bin) {
            return apps::recycle(files);
        }
        let before = at.unwrap_or(self.dock.items.len());
        let place = self.dock.items[..before].iter().filter(|i| i.kind == Kind::App && i.pinned).count();
        let pins = self.settings.pins.get_or_insert_default();
        for pin in files.iter().filter_map(|f| apps::pin_of(f)) {
            if !pins.iter().any(|p| p.path.eq_ignore_ascii_case(&pin.path)) {
                pins.insert(place.min(pins.len()), pin);
            }
        }
        settings::save(&self.settings);
        self.refresh();
    }

    // ---------------------------------------------------------------- the apps

    /// Looks at all windows again.
    fn refresh(&mut self) {
        if self.dock.drag.is_some() {
            // Not now: the row would change under the cursor.
            return self.timer(REFRESH, 200);
        }
        self.dock.show_bin = self.settings.bin;
        let open = apps::windows(&mut self.known);
        let pins = self.settings.pins.clone().unwrap_or_default();
        let size = icon_size(&self.dock.m, &self.settings);
        if size != self.icon_px {
            self.icon_px = size;
            self.dock.items.iter_mut().for_each(|i| i.asked = false);
        }
        for pin in self.dock.sync(&pins, &open) {
            let _ = self.jobs.send(Job::Icon(pin, size));
        }
        self.dock.layout();
        if let Some(p) = &self.peek {
            let now = self.dock.items.iter().find(|i| i.pin.path == p.of).map(|i| i.windows.clone()).unwrap_or_default();
            let (mut a, mut b) = (now.clone(), p.windows());
            a.sort();
            b.sort();
            if a != b {
                self.peek_at = (!now.is_empty()).then(|| p.of.clone());
                self.show_peek();
            }
        }
        self.check_cover();
    }

    /// Looks whether the dock is in the way of something.
    fn check_cover(&mut self) {
        let (strip, m) = (self.strip(), self.dock.m);
        // Where it lies when it is out, even if it is away now.
        let place = RECT {
            left: strip.left + self.dock.bar.x as i32,
            right: strip.left + self.dock.bar.right() as i32,
            top: strip.bottom - (m.bar + m.margin) as i32,
            bottom: strip.bottom,
        };
        self.covered = apps::covered(&place);
        self.full = apps::full_screen(&self.screen.all);
        self.game = apps::game();
        unsafe {
            // The window in front is also watched while it moves. Only its
            // thread: all of them would wake the dock too often.
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            if self.front_hook.as_ref().is_none_or(|h| h.0 != thread) {
                if let Some((_, h)) = self.front_hook.take() {
                    let _ = UnhookWinEvent(h);
                }
                if thread != 0 {
                    let (e, flags) = (EVENT_OBJECT_LOCATIONCHANGE, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                    self.front_hook = Some((thread, SetWinEventHook(e, e, None, Some(on_event), 0, thread, flags)));
                }
            }
        }
        self.show_or_hide();
    }

    fn click(&mut self, i: usize) {
        // The order of the windows may be a moment old.
        let open = apps::windows(&mut self.known);
        let item = &self.dock.items[i];
        match item.kind {
            Kind::Moon => return press_windows_key(),
            Kind::Bin => return apps::open(apps::BIN),
            _ => {}
        }
        let mine: Vec<isize> = open.iter().map(|w| w.hwnd).filter(|w| item.windows.contains(w)).collect();
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        match mine.as_slice() {
            [] => self.open(i),
            [only] if *only == front => apps::minimize(front),
            // The one that was in front the longest time ago.
            [.., last] if mine.contains(&front) => apps::show(*last),
            [first, ..] => apps::show(*first),
        }
    }

    fn open(&mut self, i: usize) {
        apps::open(&self.dock.items[i].pin.path);
        self.dock.start_hop(i);
    }

    fn menu(&mut self, i: Option<usize>, x: i32, y: i32) {
        const OPEN: usize = 1;
        const KEEP: usize = 2;
        const CLOSE: usize = 3;
        const SETTINGS: usize = 4;
        const QUIT: usize = 5;
        const EMPTY: usize = 6;
        const WINDOW: usize = 100;
        self.close_peek();
        let bin = i.is_some_and(|i| self.dock.items[i].kind == Kind::Bin);
        let item = i.map(|i| &self.dock.items[i]).filter(|i| i.kind == Kind::App);
        let chosen = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let add = |id: usize, text: &str| {
                let _ = AppendMenuW(menu, MF_STRING, id, &HSTRING::from(text));
            };
            let line = || {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            };
            if let Some(item) = item {
                for (n, w) in item.windows.iter().take(10).enumerate() {
                    let mut buf = [0u16; 60];
                    let len = GetWindowTextW(hwnd(*w), &mut buf);
                    // "&" would underline the next letter.
                    add(WINDOW + n, &String::from_utf16_lossy(&buf[..len as usize]).replace('&', "&&"));
                }
                if !item.windows.is_empty() {
                    line();
                }
                add(OPEN, if item.windows.is_empty() { "Open" } else { "New window" });
                add(KEEP, if item.pinned { "Remove from dock" } else { "Keep in dock" });
                if !item.windows.is_empty() {
                    line();
                    add(CLOSE, if item.windows.len() == 1 { "Close" } else { "Close all windows" });
                }
            } else if bin {
                add(OPEN, "Open");
                if self.dock.bin_full {
                    add(EMPTY, "Empty Recycle Bin...");
                }
            } else {
                add(SETTINGS, "LwkDock settings");
                line();
                add(QUIT, "Quit LwkDock");
            }
            let before = GetForegroundWindow();
            // Without this, a click elsewhere would not close the menu.
            let _ = SetForegroundWindow(self.pad);
            let flags = TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_RIGHTBUTTON;
            let chosen = TrackPopupMenu(menu, flags, x, y, None, self.pad, None).0 as usize;
            let _ = DestroyMenu(menu);
            if chosen == 0 || chosen == KEEP {
                let _ = SetForegroundWindow(before);
            }
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            if !PtInRect(&self.pad_at, p).as_bool() {
                self.mouse_left();
            }
            chosen
        };
        match (chosen, i) {
            (SETTINGS, _) => self.open_settings(),
            (QUIT, _) => self.quit = true,
            (OPEN, _) if bin => apps::open(apps::BIN),
            (EMPTY, _) => apps::empty_bin(),
            (OPEN, Some(i)) => self.open(i),
            (KEEP, Some(i)) => self.keep(i),
            (CLOSE, Some(i)) => self.dock.items[i].windows.iter().for_each(|w| apps::close(*w)),
            (n, Some(i)) if n >= WINDOW => {
                if let Some(w) = self.dock.items[i].windows.get(n - WINDOW) {
                    apps::show(*w);
                }
            }
            _ => {}
        }
    }

    /// Pins an app, or no longer.
    fn keep(&mut self, i: usize) {
        let item = &self.dock.items[i];
        let (pin, pinned) = (item.pin.clone(), item.pinned);
        let pins = self.settings.pins.get_or_insert_default();
        if pinned {
            pins.retain(|p| p.path != pin.path);
        } else {
            pins.push(pin);
        }
        settings::save(&self.settings);
        self.refresh();
    }

    fn open_settings(&mut self) {
        if self.prefs.is_none() {
            let dock = (self.dock.m.bar + self.dock.m.margin).ceil() as i32;
            match Prefs::new(PREFS_CLASS, self.instance, self.screen.scale, self.screen.work, dock) {
                Ok(p) => self.prefs = Some(p),
                Err(e) => log!("settings: {e}"),
            }
        }
        if let Some(p) = &self.prefs {
            p.front();
        }
    }

    // ------------------------------------------------------------ what happened

    fn handle(&mut self, m: Msg) {
        let window = hwnd(m.window);
        if self.prefs.as_ref().is_some_and(|p| p.window == window) {
            return self.handle_prefs(m);
        }
        if self.peek.as_ref().is_some_and(|p| p.window == window) {
            return self.handle_peek(m);
        }
        match m.msg {
            WM_MOUSEMOVE => self.mouse_at(m.l),
            WM_MOUSELEAVE => self.mouse_left(),
            WM_LBUTTONDOWN if !self.hidden() => {
                self.mouse_at(m.l);
                self.pressed_at = point(m.l);
                self.dock.pressed = self.dock.pointed();
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if self.dock.drag.is_some() => self.drop_icon(),
            WM_DROPFILES => {
                let files = apps::dropped_files(m.w);
                self.dropped(files);
            }
            WM_LBUTTONUP => {
                self.dirty = true;
                if let Some(i) = self.dock.pressed.take()
                    && self.dock.pointed() == Some(i)
                {
                    self.close_peek();
                    self.click(i);
                }
            }
            WM_MBUTTONUP if !self.hidden() => {
                if let Some(i) = self.dock.pointed().filter(|i| self.dock.items[*i].kind == Kind::App) {
                    self.open(i);
                }
            }
            WM_RBUTTONUP if !self.hidden() => {
                self.mouse_at(m.l);
                self.menu(self.dock.pointed(), m.l.0 as i16 as i32, self.pad_at.top - 4);
            }
            WM_TIMER => {
                self.stop(m.w.0);
                match m.w.0 {
                    REFRESH => {
                        REFRESH_DUE.set(false);
                        self.refresh();
                    }
                    COVER => {
                        COVER_DUE.set(false);
                        self.check_cover();
                    }
                    DWELL if self.hidden() => {
                        self.called = true;
                        self.check_cover();
                        // Goes away again if the cursor never comes to it.
                        self.timer(LEAVE, STAY_AT_FIRST);
                    }
                    PEEK if !self.on_peek => self.show_peek(),
                    LEAVE if !self.on_pad && !self.on_peek => {
                        let mut p = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut p);
                        }
                        // Also while a file is dragged there: then no message
                        // tells that the cursor is on the dock.
                        let there = !self.hidden() && unsafe { PtInRect(&self.pad_at, p).as_bool() };
                        if there || self.zone().has(p) {
                            self.timer(LEAVE, STAY);
                        } else {
                            self.called = false;
                            self.close_peek();
                            (self.peek_at, self.dock.hover.to) = (None, 0.0);
                            self.check_cover();
                        }
                    }
                    WALLPAPER => {
                        let _ = self.jobs.send(Job::Wallpaper(self.screen.all, self.strip()));
                    }
                    SAVE => settings::save(&self.settings),
                    _ => {}
                }
            }
            WM_DONE => self.collect(),
            WM_EDGE if m.w.0 > 0 && self.hidden() => self.timer(DWELL, REST_ON_EDGE),
            WM_EDGE => self.stop(DWELL),
            WM_BIN if self.settings.bin => {
                let _ = self.jobs.send(Job::Bin);
            }
            WM_SETTINGS => self.open_settings(),
            WM_QUIT_DOCK => self.quit = true,
            WM_SETTINGCHANGE if window == self.view => {
                if m.w.0 == SPI_SETDESKWALLPAPER.0 as usize {
                    self.timer(WALLPAPER, 600);
                } else if Screen::main() != self.screen {
                    self.new_screen();
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED if window == self.view => self.new_screen(),
            _ => {}
        }
    }

    fn new_screen(&mut self) {
        if let Err(e) = self.fit_screen() {
            self.lost(e);
        }
        self.timer(WALLPAPER, 600);
        self.refresh();
    }

    fn handle_prefs(&mut self, m: Msg) {
        if m.msg == WM_CLOSE {
            if let Some(p) = self.prefs.take() {
                p.close();
            }
            return settings::save(&self.settings);
        }
        let Some(p) = &mut self.prefs else { return };
        match p.message(m.msg, m.w, m.l, &mut self.settings) {
            Action::Nothing => {}
            Action::Quit => self.quit = true,
            Action::Changed => {
                if let Err(e) = self.fit_screen() {
                    self.lost(e);
                }
                if icon_size(&self.dock.m, &self.settings) != self.icon_px || self.dock.show_bin != self.settings.bin {
                    self.refresh();
                }
                self.show_or_hide();
                // Not on every step of a slider.
                self.timer(SAVE, 500);
            }
        }
    }

    /// Takes what the worker has ready.
    fn collect(&mut self) {
        while let Ok(done) = self.done.try_recv() {
            match done {
                Done::Icon(path, image, name) => {
                    let Some(surface) = &self.surface else { continue };
                    for item in self.dock.items.iter_mut().filter(|i| i.kind == Kind::App && i.pin.path == path) {
                        item.bitmap = image.as_ref().and_then(|i| surface.bitmap(i).ok());
                        if item.pin.name.is_empty() {
                            item.pin.name = name.clone();
                        }
                    }
                }
                // Skipped if the dock has another size by now.
                Done::Wallpaper(b, strip) if strip == self.strip() => match self.gfx.scene(&b.sharp, &b.soft) {
                    Ok(s) => self.wall = Some(s),
                    Err(e) => log!("wallpaper: {e}"),
                },
                Done::Wallpaper(..) => {}
                Done::Bin(full) => self.dock.bin_full = full,
            }
            self.dirty = true;
        }
    }
}

/// The place in a mouse message, on the screen.
fn point(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

/// Whether animations are switched off in Windows.
fn animations_off() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), Default::default());
    }
    !on.as_bool()
}

fn press_windows_key() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, dwFlags: flags, ..Default::default() } },
    };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}
