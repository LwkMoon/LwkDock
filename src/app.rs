//! The windows on the screen, and what happens when something changes.
//!
//! For each screen there are two: the view is large, shows the dock and lets every click
//! through. The pad is invisible, lies exactly on the dock and takes the mouse.
//!
//! Windows calls `on_message` at any time, even while the app is busy. So it
//! only writes down what happened, and the loop in `run` deals with it.

use crate::apps::{self, Id, hwnd};
use crate::bar::Bar;
use crate::center::Center;
use crate::dock::*;
use crate::edge::{self, Zone};
use crate::fan::{Fan, MOST, News};
use crate::files;
use crate::find::{self, Used};
use crate::gfx::*;
use crate::launch::{self, Launcher, Shelf};
use crate::live::Live;
use crate::peek::{Hit, Peek, Place};
use crate::picture::{self, Backdrop, Image, high, wide};
use crate::prefs::{Action, Prefs};
use crate::settings::{self, Hide, Settings};
use crate::status::{Sound, Status};
use crate::theme::{self, Theme};
use crate::winkey::Said;
use crate::{status, system, taskbar, tray, winkey};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

mod center;
mod fan;
mod keys;
mod start;
mod top;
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
const BAR_CLASS: PCWSTR = w!("LwkDock.Bar");
const LAUNCH_CLASS: PCWSTR = w!("LwkDock.Launcher");
const CENTER_CLASS: PCWSTR = w!("LwkDock.Center");
const FAN_CLASS: PCWSTR = w!("LwkDock.Folder");

pub const WM_SETTINGS: u32 = WM_APP + 1;
pub const WM_QUIT_DOCK: u32 = WM_APP + 2;
/// Something from the worker is ready.
const WM_DONE: u32 = WM_APP + 3;
/// The cursor came to the lower edge of the screen, or left it.
const WM_EDGE: u32 = WM_APP + 4;
/// Something changed in the Recycle Bin.
const WM_BIN: u32 = WM_APP + 5;
/// Windows has something to say about the place of the menu bar.
const WM_BAR: u32 = WM_APP + 6;
/// The volume changed.
const WM_SOUND: u32 = WM_APP + 7;
/// The Windows key was used.
const WM_WINKEY: u32 = WM_APP + 8;

// Timers.
const REFRESH: usize = 1;
const DWELL: usize = 2;
const LEAVE: usize = 3;
const WALLPAPER: usize = 4;
const SAVE: usize = 5;
const COVER: usize = 6;
const PEEK: usize = 7;
const TICK: usize = 8;
const AWAY: usize = 9;
const APPS: usize = 10;
const OUTSIDE: usize = 11;
const BESIDE: usize = 12;
const NEWS: usize = 13;
const HOLD: usize = 14;
const ASIDE: usize = 15;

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
    /// Explorer started again, and made a new taskbar.
    static NEW_TASKBAR: Cell<u32> = const { Cell::new(0) };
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
            | WM_CHAR
            | WM_ACTIVATE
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
            | WM_MOUSEWHEEL
            | WM_POWERBROADCAST
            | WM_BAR
            | WM_SOUND
            | WM_WINKEY
    ) || msg != 0 && msg == NEW_TASKBAR.get();
    if wanted {
        if msg == WM_MOUSEWHEEL && !pad {
            return LRESULT(0);
        }
        if pad && msg != WM_MOUSEWHEEL && (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) {
            // The pad moves, so its own coordinates would soon be wrong.
            let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            unsafe {
                let _ = ClientToScreen(window, &mut p);
            }
            l = LPARAM((p.x as u16 as isize) | ((p.y as u16 as isize) << 16));
        }
        INBOX.with_borrow_mut(|q| q.push(Msg { window: window.0 as isize, msg, w, l }));
    }
    if matches!(msg, WM_SETTINGS | WM_QUIT_DOCK) || msg == WM_WINKEY && matches!(Said::unpack(w), Said::Tap | Said::Number(..)) {
        // The loop in `run` waits for as long as a menu is open.
        unsafe {
            let _ = EndMenu();
        }
    }
    if msg == WM_ENDSESSION && w.0 != 0 {
        // There is no time for anything else when Windows shuts down.
        taskbar::bring_back();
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
    // A window that only moves, or gets another title, changes nothing in the
    // dock itself.
    if event != EVENT_OBJECT_LOCATIONCHANGE && event != EVENT_OBJECT_NAMECHANGE {
        after(&REFRESH_DUE, REFRESH, 80);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Screen {
    pub all: RECT,
    /// Without the taskbar.
    pub work: RECT,
    pub scale: f32,
}

impl Screen {
    pub fn main() -> Self {
        Self::of(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })
    }

    fn of(monitor: HMONITOR) -> Self {
        unsafe {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            Self { all: info.rcMonitor, work: info.rcWork, scale: x as f32 / 96.0 }
        }
    }

    /// The main one first.
    fn list(all: bool) -> Vec<Self> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
            unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(m) };
            true.into()
        }
        let main = Self::main();
        if cfg!(debug_assertions) && std::env::var_os("LWKDOCK_SPLIT").is_some() {
            // For tests on a single screen: treats its halves as two.
            return main.halves().into_iter().take(if all { 2 } else { 1 }).collect();
        }
        let mut found: Vec<HMONITOR> = Vec::new();
        if all {
            unsafe {
                let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize));
            }
        }
        let others = found.into_iter().map(Self::of).filter(|s| s.all != main.all);
        std::iter::once(main).chain(others).collect()
    }

    fn halves(&self) -> [Self; 2] {
        let middle = (self.all.left + self.all.right) / 2;
        let (mut a, mut b) = (*self, *self);
        (a.all.right, a.work.right, b.all.left, b.work.left) = (middle, middle, middle, middle);
        [a, b]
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
    Status,
    /// The list of all installed apps.
    Apps,
    /// An icon for the launcher: what it is known by, and where it comes from.
    Tile(launch::Missing, i32),
    Folder(Option<String>),
    /// The newest files of a folder in the dock.
    Newest(String),
}

enum Done {
    Icon(String, Option<Image>, String),
    Wallpaper(Backdrop, RECT),
    Bin(bool),
    Status(Status),
    Apps(Vec<find::Entry>, Vec<files::Place>),
    Folder(Option<String>, Vec<files::Item>),
    Newest(News),
    /// Files for a query.
    Found(String, Vec<files::Item>),
    Tile(String, i32, Option<Image>),
    System(system::State),
    Tray(Vec<tray::Icon>),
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
                Job::Status => Done::Status(status::read()),
                Job::Apps => Done::Apps(find::installed(), files::places()),
                Job::Folder(path) => {
                    let items = path.as_deref().map_or_else(files::recent, files::list);
                    Done::Folder(path, items)
                }
                Job::Newest(folder) => {
                    let (items, count) = files::newest(&folder, MOST);
                    Done::Newest(News { folder, items, count })
                }
                Job::Tile((id, from), size) => {
                    let mut image = match id.starts_with(files::LOOK) {
                        true if files::in_the_cloud(&from) => None,
                        true => picture::look(&from, size),
                        false if files::away(&from) => None,
                        false => picture::icon(&from, size),
                    };
                    image.iter_mut().for_each(picture::round);
                    Done::Tile(id, size, image)
                }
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

/// Asks the index of Windows for files. Only the newest query counts.
fn finder(view: isize) -> (Sender<String>, Receiver<Done>) {
    let (queries, inbox) = channel::<String>();
    let (outbox, done) = channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut index: Option<files::Index> = None;
        loop {
            let mut query = match inbox.recv_timeout(Duration::from_secs(60)) {
                Ok(q) => q,
                // Nobody searches, so the connection only costs memory.
                Err(RecvTimeoutError::Timeout) => {
                    index = None;
                    match inbox.recv() {
                        Ok(q) => q,
                        Err(_) => return,
                    }
                }
                Err(_) => return,
            };
            // Waits for a short break in the typing.
            while let Ok(newer) = inbox.recv_timeout(Duration::from_millis(120)) {
                query = newer;
            }
            if index.is_none() {
                index = files::Index::open().inspect_err(|e| log!("index: {e}")).ok();
            }
            if query.is_empty() {
                continue;
            }
            let found = index.as_ref().map(|i| i.find(&query));
            let found = match found {
                Some(Err(e)) => {
                    log!("search: {e}");
                    // It may have been restarted. The next one opens it again.
                    index = None;
                    Vec::new()
                }
                other => other.and_then(Result::ok).unwrap_or_default(),
            };
            if outbox.send(Done::Found(query, found)).is_err() {
                return;
            }
            unsafe {
                let _ = PostMessageW(Some(hwnd(view)), WM_DONE, WPARAM(0), LPARAM(0));
            }
        }
    });
    (queries, done)
}

/// The dock on one screen.
struct Panel {
    view: HWND,
    pad: HWND,
    surface: Option<Surface>,
    screen: Screen,
    dock: Dock,
    /// The wallpaper, a photo of what covers it, and a live picture of that.
    wall: Option<Scene>,
    photo: Option<Scene>,
    live: Option<Live>,
    /// The dock came up over a window, so its glass shows the photo.
    over_window: bool,
    /// A window lies where the dock is.
    covered: bool,
    /// An app fills the whole screen.
    full: bool,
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
    pad_at: RECT,
    /// Where the view lies.
    strip: RECT,
    dirty: bool,
    last: Option<Instant>,
    bar: Option<Bar>,
    /// The wallpaper behind the menu bar, and whether it is a light one.
    bar_wall: Option<(Scene, bool)>,
    launch: Option<Launcher>,
    center: Option<Center>,
    fan: Option<Fan>,
    /// The folder that it will show.
    asked: Option<fan::Asked>,
}

impl Panel {
    fn new(instance: HINSTANCE, screen: Screen, settings: &Settings) -> Result<Self> {
        let quiet = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let (view, pad) = unsafe {
            let make = |ex, class| CreateWindowExW(ex, class, w!("LwkDock"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None);
            let view = make(quiet | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, VIEW_CLASS)?;
            let pad = make(quiet, PAD_CLASS)?;
            // Nearly invisible: windows that cannot be seen at all get no clicks.
            SetLayeredWindowAttributes(pad, COLORREF(0), 1, LWA_ALPHA)?;
            // Without this Windows cannot leave the view out of the live picture.
            SetLayeredWindowAttributes(view, COLORREF(0), 255, LWA_ALPHA)?;
            DragAcceptFiles(pad, true);
            (view, pad)
        };
        Ok(Self {
            view,
            pad,
            surface: None,
            screen,
            dock: Dock::new(Metrics::new(settings, screen.scale, wide(&screen.work) as f32)),
            wall: None,
            photo: None,
            live: None,
            over_window: false,
            covered: false,
            full: false,
            shown: false,
            called: false,
            on_pad: false,
            pressed_at: (0, 0),
            peek: None,
            peek_at: None,
            on_peek: false,
            pad_at: RECT::default(),
            strip: RECT::default(),
            dirty: false,
            last: None,
            bar: None,
            bar_wall: None,
            launch: None,
            center: None,
            fan: None,
            asked: None,
        })
    }

    fn owns(&self, window: HWND) -> bool {
        let peek = self.peek.as_ref().map(|p| p.window);
        let launch = self.launch.as_ref().map(|l| l.sheet.window);
        let center = self.center.as_ref().map(|c| c.sheet.window);
        let fan = self.fan.as_ref().map(|f| f.sheet.window);
        [Some(self.view), Some(self.pad), peek, launch, center, fan, self.bar.as_ref().map(|b| b.window)].contains(&Some(window))
    }

    /// Something has to be drawn, and can be.
    fn busy(&self) -> bool {
        self.wall.is_some() && (self.dirty || self.dock.moving())
            || self.peek.as_ref().is_some_and(Peek::busy)
            || self.launch.as_ref().is_some_and(|l| l.busy() || l.sheet.gone())
            || self.center.as_ref().is_some_and(|c| c.sheet.busy() || c.sheet.gone())
            || self.fan.as_ref().is_some_and(|f| f.busy() || f.sheet.gone())
            || self.bar_wall.is_some() && self.bar.as_ref().is_some_and(|b| b.dirty)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        (self.peek, self.launch, self.center, self.fan) = (None, None, None, None);
        (self.live, self.bar, self.surface) = (None, None, None);
        unsafe {
            let _ = DestroyWindow(self.pad);
            let _ = DestroyWindow(self.view);
        }
    }
}

struct App {
    instance: HINSTANCE,
    gfx: Gfx,
    /// The dock that is dealt with right now. That is the one on the main
    /// screen, except while something happens on another one.
    here: Panel,
    others: Vec<Panel>,
    settings: Settings,
    prefs: Option<Prefs>,
    /// Size of the loaded icons.
    icon_px: i32,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    /// The same for what the launcher needs, so the dock never waits for it.
    slow_jobs: Sender<Job>,
    slow_done: Receiver<Done>,
    folder_jobs: Sender<Job>,
    folder_done: Receiver<Done>,
    queries: Sender<String>,
    found: Receiver<Done>,
    shelf: Shelf,
    /// For the control centre.
    orders: Sender<system::Order>,
    told: Receiver<Done>,
    system: system::State,
    tray: Vec<tray::Icon>,
    awake: bool,
    known: HashMap<isize, Id>,
    hooks: Vec<HWINEVENTHOOK>,
    front_hook: Option<(u32, HWINEVENTHOOK)>,
    /// A game has the screen for itself.
    game: bool,
    /// The clock of the menu bar runs.
    ticking: bool,
    /// The views of the docks that wait for the cursor at the edge.
    waiting: Vec<isize>,
    bin_watch: u32,
    status: Status,
    sound: Option<Sound>,
    /// Another screen, or a setting that changes the windows.
    refit: bool,
    /// The graphics card went away, for example for a driver update.
    broken: bool,
    quit: bool,
}

pub fn run(show_settings: bool) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default();
        for (class, extra) in [(VIEW_CLASS, 0), (PAD_CLASS, PAD_EXTRA), (PREFS_CLASS, 0), (PEEK_CLASS, PAD_EXTRA), (BAR_CLASS, PAD_EXTRA), (LAUNCH_CLASS, PAD_EXTRA), (CENTER_CLASS, PAD_EXTRA), (FAN_CLASS, PAD_EXTRA)] {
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
        let mut settings = settings::load();
        if settings.pins.is_none() {
            settings.pins = Some(apps::taskbar_pins());
            settings::save(&settings);
        }
        crate::autostart::repair();
        let here = Panel::new(instance, Screen::list(false)[0], &settings)?;
        let view = here.view;
        VIEW.set(view.0 as isize);
        NEW_TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        edge::start(view, WM_EDGE);
        winkey::start(view, WM_WINKEY);
        let (jobs, done) = worker(view.0 as isize);
        let (slow_jobs, slow_done) = worker(view.0 as isize);
        let (folder_jobs, folder_done) = worker(view.0 as isize);
        let (queries, found) = finder(view.0 as isize);
        let (orders, told) = center::helper(view.0 as isize);
        let mut app = App {
            instance,
            gfx: Gfx::new()?,
            here,
            others: Vec::new(),
            settings,
            prefs: None,
            icon_px: 0,
            jobs,
            done,
            slow_jobs,
            slow_done,
            folder_jobs,
            folder_done,
            queries,
            found,
            orders,
            told,
            system: system::State::default(),
            tray: Vec::new(),
            awake: false,
            shelf: Shelf { used: Used::load(), ..Default::default() },
            known: HashMap::new(),
            hooks: Vec::new(),
            front_hook: None,
            game: false,
            ticking: false,
            waiting: Vec::new(),
            bin_watch: 0,
            status: Status::default(),
            sound: None,
            refit: false,
            broken: false,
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
        app.fit_all();
        // Last, as Windows can take a while for it. Also brings the taskbar back if
        // the last time ended badly.
        main_timer(AWAY, 300);
        // Not while everything else starts.
        main_timer(APPS, 4000);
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
            let busy = self.any(Panel::busy) || self.prefs.as_ref().is_some_and(|p| p.dirty);
            unsafe {
                if !busy && self.any(|p| p.live.is_some()) {
                    // Looks at the screen again after a moment, or at once if
                    // there is a message.
                    let ms = if self.any(|p| p.dock.hover.to > 0.0) { 16 } else { 33 };
                    MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                } else if !busy {
                    // Sleeps here while nothing moves.
                    self.each(|a| a.here.last = None);
                    if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            for m in INBOX.take() {
                self.handle(m);
            }
            if self.broken {
                self.repair();
            }
            if std::mem::take(&mut self.refit) {
                self.fit_all();
            }
            if let Some(p) = &mut self.prefs
                && p.dirty
                && let Err(e) = p.draw(&self.gfx, &self.settings)
            {
                self.lost(e);
            }
            self.each(Self::draw);
        }
    }

    fn any(&self, f: impl Fn(&Panel) -> bool) -> bool {
        f(&self.here) || self.others.iter().any(f)
    }

    /// Does something for the dock on each screen.
    fn each(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        for i in 0..self.others.len() {
            std::mem::swap(&mut self.here, &mut self.others[i]);
            f(self);
            std::mem::swap(&mut self.here, &mut self.others[i]);
        }
    }

    /// Everything on this screen that has to be drawn.
    fn draw(&mut self) {
        if let Some(live) = &mut self.here.live {
            // The rim shows a little of what lies next to it.
            let glass = self.here.dock.bar.grow(14.0 * self.here.dock.m.s);
            match live.update(&self.gfx, glass) {
                Ok(new) => self.here.dirty |= new,
                Err(e) => {
                    // Happens when the screen changes, or is locked.
                    log!("live glass: {e}");
                    self.here.live = None;
                    self.here.dirty = true;
                    main_timer(COVER, 500);
                }
            }
        }
        if self.here.wall.is_some() && (self.here.dirty || self.here.dock.moving()) {
            self.frame();
        }
        let theme = self.theme();
        let mut drawn = Ok(());
        if let Some(p) = self.here.peek.as_mut().filter(|p| p.busy()) {
            drawn = p.draw(&self.gfx, theme, 1.0 / 60.0);
        }
        if let (Some(b), Some((wall, bright))) = (self.here.bar.as_mut().filter(|b| b.dirty), &self.here.bar_wall) {
            drawn = drawn.and(b.draw(&self.gfx, wall, *bright, theme, self.settings.glass));
        }
        if let Err(e) = drawn.and_then(|_| self.draw_launcher()).and_then(|_| self.draw_center()).and_then(|_| self.draw_fan()) {
            self.lost(e);
        }
    }

    fn end(&mut self) {
        unsafe {
            for h in self.hooks.drain(..).chain(self.front_hook.take().map(|h| h.1)) {
                let _ = UnhookWinEvent(h);
            }
            edge::watch(Vec::new());
            let _ = SHChangeNotifyDeregister(self.bin_watch);
        }
        if let Some(p) = self.prefs.take() {
            p.close();
        }
        self.sound = None;
        self.others.clear();
        self.here.bar = None;
        taskbar::bring_back();
        settings::save(&self.settings);
    }

    fn theme(&self) -> &'static Theme {
        theme::get(&self.settings.theme)
    }

    // ---------------------------------------------------------------- drawing

    fn strip(&self) -> RECT {
        let w = self.here.screen.work;
        RECT { top: w.bottom - self.here.dock.m.height as i32, ..w }
    }

    /// One dock for each screen, all in their places.
    fn fit_all(&mut self) {
        let mut screens = Screen::list(self.settings.everywhere).into_iter();
        if let Some(main) = screens.next() {
            self.here.screen = main;
        }
        let mut old = std::mem::take(&mut self.others);
        for screen in screens {
            let known = old.iter().position(|p| p.screen.all == screen.all);
            let panel = match known {
                Some(i) => Ok(old.remove(i)),
                None => Panel::new(self.instance, screen, &self.settings),
            };
            match panel {
                Ok(mut p) => {
                    p.screen = screen;
                    self.others.push(p);
                }
                Err(e) => log!("another screen: {e}"),
            }
        }
        drop(old);
        // Before the wallpaper, which takes longer to load.
        if self.ticking != self.settings.menu_bar {
            self.tick();
        }
        self.each(|a| {
            if let Err(e) = a.fit_bar().and_then(|_| a.fit_screen()) {
                a.lost(e);
            }
        });
        self.refresh();
    }

    /// Makes the view as large as the settings and the screen ask for.
    fn fit_screen(&mut self) -> Result<()> {
        self.here.dock.m = Metrics::new(&self.settings, self.here.screen.scale, wide(&self.here.screen.work) as f32);
        self.here.dock.gain = self.settings.magnification;
        self.here.dock.layout();
        let r = self.strip();
        let (w, h) = (wide(&r) as u32, high(&r) as u32);
        if self.here.surface.as_ref().is_none_or(|s| (s.width, s.height) != (w, h)) {
            // The old wallpaper does until the new part of it is there.
            (self.here.surface, self.here.photo, self.here.live) = (None, None, None);
            self.here.surface = Some(Surface::window(&self.gfx, self.here.view, w, h)?);
        }
        if self.here.wall.is_none() || r != self.here.strip {
            self.here.strip = r;
            self.here.live = None;
            let _ = self.jobs.send(Job::Wallpaper(self.here.screen.all, r));
        }
        unsafe {
            SetWindowPos(self.here.view, Some(HWND_TOPMOST), r.left, r.top, w as i32, h as i32, SWP_NOACTIVATE | SWP_NOREDRAW)?;
        }
        self.here.dirty = true;
        Ok(())
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = self.here.last.replace(now).map_or(1.0 / 60.0, |l| (now - l).as_secs_f32()).min(0.05);
        self.here.dirty = false;
        if animations_off() {
            self.here.dock.step(10.0);
        }
        self.here.dock.step(dt);
        self.place_pad();
        if self.hidden() && !self.here.dock.slide.moving() {
            self.here.live = None;
            return self.show_view(false);
        }
        let live = self.here.live.as_ref().filter(|l| l.ready()).map(|l| &l.scene);
        let photo = self.here.photo.as_ref().filter(|_| self.here.over_window);
        let scene = live.or(photo).or(self.here.wall.as_ref());
        let (Some(surface), Some(scene)) = (&self.here.surface, scene) else { return };
        let drawn = self.here.dock.draw(&self.gfx, surface, scene, self.theme(), &self.settings).and_then(|_| surface.present());
        if let Err(e) = drawn {
            self.lost(e);
        }
    }

    fn lost(&mut self, e: Error) {
        log!("drawing: {e}");
        self.broken = true;
    }

    fn repair(&mut self) {
        self.broken = false;
        self.shelf.icons.clear();
        self.each(|a| {
            let p = &mut a.here;
            (p.surface, p.peek, p.live, p.wall, p.photo, p.bar_wall) = (None, None, None, None, None, None);
            (p.launch, p.center, p.fan) = (None, None, None);
            p.dock.items.iter_mut().for_each(|i| (i.bitmap, i.asked) = (None, false));
            if let Some(b) = &mut p.bar {
                b.forget_surface();
            }
        });
        if let Some(p) = &mut self.prefs {
            p.forget_surface();
        }
        match Gfx::new() {
            Ok(g) => (self.gfx, self.refit) = (g, true),
            Err(e) => {
                log!("no graphics: {e}");
                self.quit = true;
            }
        }
    }

    // ------------------------------------------------------- where the mouse is

    fn hidden(&self) -> bool {
        self.here.dock.slide.to > 0.5
    }

    /// Lays the pad on the dock.
    fn place_pad(&mut self) {
        let (strip, b, m) = (self.strip(), self.here.dock.bar, self.here.dock.m);
        let (l, r) = (strip.left + b.x.floor() as i32, strip.left + b.right().ceil() as i32);
        let mut height = m.bar + m.margin;
        if self.here.dock.hover.to > 0.0 {
            // Up to the top of the largest icon.
            height = height.max(m.margin + m.under + m.icon * (1.0 + self.settings.magnification));
        }
        let top = strip.bottom - height.ceil() as i32;
        let at = RECT { left: l, top, right: r, bottom: strip.bottom };
        if at != self.here.pad_at {
            self.here.pad_at = at;
            unsafe {
                let _ = SetWindowPos(self.here.pad, Some(HWND_TOPMOST), l, top, r - l, strip.bottom - top, SWP_NOACTIVATE | SWP_NOREDRAW);
            }
        }
    }

    /// Where the cursor calls the dock: as wide as the dock, at the very edge of
    /// the screen, which is below the taskbar.
    fn zone(&self) -> Zone {
        let (left, b) = (self.strip().left as f32, self.here.dock.bar);
        let half = (b.w / 2.0).max(150.0 * self.here.dock.m.s);
        Zone { left: (left + b.cx() - half) as i32, right: (left + b.cx() + half) as i32, bottom: self.here.screen.all.bottom }
    }

    /// Decides whether the dock is out or away.
    fn show_or_hide(&mut self) {
        // The launcher or the fan hangs on it.
        let held = self.here.launch.as_ref().is_some_and(|l| !l.sheet.closing)
            || self.here.fan.as_ref().is_some_and(|f| !f.sheet.closing);
        let away = self.game
            || !held && match self.settings.hide {
                Hide::Never => self.here.full && !self.here.called,
                Hide::Smart => (self.here.covered || self.here.full) && !self.here.called,
                Hide::Always => !self.here.called,
            };
        self.watch_behind(away);
        if !self.here.covered || self.here.live.is_some() {
            self.here.over_window = false;
        } else if !away && self.here.dock.slide.x > 0.99 && !self.here.dock.slide.moving() {
            // The dock is out of sight now, so it is not in the photo.
            self.here.photo = picture::photo(self.strip()).and_then(|b| self.gfx.scene(&b.sharp, &b.soft)).ok();
            self.here.over_window = true;
        }
        self.here.dock.slide.to = away as i32 as f32;
        if away {
            (self.here.peek, self.here.peek_at, self.here.on_peek) = (None, None, false);
            // A hidden window is not told that the mouse left it.
            (self.here.on_pad, self.here.dock.hover.to, self.here.dock.pressed) = (false, 0.0, None);
        } else {
            self.show_view(true);
        }
        self.place_pad();
        unsafe {
            let _ = ShowWindow(self.here.pad, if away { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
        if let Some(b) = &mut self.here.bar {
            b.show(!self.here.full && !self.game);
        }
        self.here.dirty = true;
    }

    /// Keeps the glass live while the dock lies over a window.
    fn watch_behind(&mut self, away: bool) {
        let out = !away || self.here.dock.slide.x < 0.99;
        if !self.settings.live || !self.here.covered || !out {
            self.here.live = None;
        } else if self.here.live.is_none() && self.here.surface.is_some() && !away {
            match Live::new(&self.gfx, self.here.view, self.here.screen.all, self.strip()) {
                Ok(l) => self.here.live = Some(l),
                // Then a photo has to do.
                Err(e) => log!("live glass: {e}"),
            }
        }
    }

    /// Off the screen while the dock is away, so it cannot slow a game down.
    fn show_view(&mut self, on: bool) {
        if std::mem::replace(&mut self.here.shown, on) == on {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.here.view, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if on {
                // The pad has to stay above the view.
                for w in [self.here.view, self.here.pad] {
                    let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.here.view), id, ms, None) };
    }

    fn stop(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.here.view), id);
        }
    }

    fn mouse_at(&mut self, l: LPARAM) {
        let (at, strip) = (point(l), self.strip());
        let (x, y) = ((at.0 - strip.left) as f32, (at.1 - strip.top) as f32);
        if !self.here.on_pad {
            self.here.on_pad = true;
            self.track(self.here.pad);
            if self.settings.bin {
                let _ = self.jobs.send(Job::Bin);
            }
        }
        if self.here.dock.hover.x < 0.02 {
            self.here.dock.cursor.jump(x);
        }
        self.here.dock.cursor.to = x;
        self.stop(LEAVE);
        if !self.hidden() {
            self.here.called = true;
            // Icons do not swell into what is above them.
            self.here.dock.hover.to = (self.here.launch.is_none() && self.here.fan.is_none()) as i32 as f32;
        }
        self.here.dirty = true;
        self.launcher_stays();
        self.fan_stays();

        let far = (at.0 - self.here.pressed_at.0).abs().max((at.1 - self.here.pressed_at.1).abs()) as f32 > 6.0 * self.here.dock.m.s;
        if let Some(i) = self.here.dock.pressed.filter(|i| far && self.here.dock.items[*i].kind == Kind::App) {
            self.here.dock.grab(i);
            self.close_peek();
            unsafe { SetCapture(self.here.pad) };
        }
        if self.here.dock.drag.is_some() {
            return self.here.dock.drag_to(x, y);
        }
        if self.here.dock.pressed.is_none() {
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
        if self.here.dock.drag.is_some() {
            return;
        }
        self.here.on_pad = false;
        self.launcher_waits(launch::PATIENCE);
        self.fan_waits(launch::PATIENCE);
        self.here.dock.pressed = None;
        // The cursor may be on its way to the windows above.
        if self.here.peek.is_none() {
            self.here.dock.hover.to = 0.0;
        }
        self.stop(PEEK);
        self.here.peek_at = self.here.peek.as_ref().map(|p| p.of.clone());
        self.timer(LEAVE, STAY);
        self.here.dirty = true;
    }

    /// Lets go of the icon that was dragged.
    fn drop_icon(&mut self) {
        if let Some(pins) = self.here.dock.release() {
            self.settings.pins = Some(pins);
            settings::save(&self.settings);
            self.refresh();
        }
        let mut p = POINT::default();
        unsafe {
            let _ = ReleaseCapture();
            let _ = GetCursorPos(&mut p);
            if !PtInRect(&self.here.pad_at, p).as_bool() {
                self.mouse_left();
            }
        }
        self.here.dirty = true;
    }

    // ------------------------------------------------- the windows of one app

    /// Looks which windows the cursor asks for.
    fn aim(&mut self) {
        let item = self.here.dock.pointed().map(|i| &self.here.dock.items[i]);
        let wanted = item.filter(|i| self.settings.previews && self.here.launch.is_none() && self.here.fan.is_none() && !i.windows.is_empty()).map(|i| i.pin.path.clone());
        if wanted != self.here.peek_at {
            self.here.peek_at = wanted;
            self.timer(PEEK, if self.here.peek.is_some() { 90 } else { REST_ON_ICON });
        }
    }

    fn show_peek(&mut self) {
        let old = self.here.peek.take();
        let first = old.is_none();
        let i = self.here.peek_at.as_ref().and_then(|p| self.here.dock.items.iter().position(|i| i.kind == Kind::App && i.pin.path == *p));
        if let Some(i) = i.filter(|_| !self.hidden() && self.here.dock.drag.is_none()) {
            let (item, m, strip) = (&self.here.dock.items[i], self.here.dock.m, self.strip());
            let grown = m.margin + m.under + m.icon * (1.0 + self.settings.magnification);
            let place = Place {
                x: strip.left + self.here.dock.spot(i).cx() as i32,
                bottom: strip.bottom - (grown.max(m.bar + m.margin) + 5.0 * m.s) as i32,
                work: self.here.screen.work,
                s: m.s,
            };
            let window = (PEEK_CLASS, self.instance);
            match Peek::new(&self.gfx, window, &item.pin.path, &item.windows, item.bitmap.clone(), &place, first) {
                Ok(p) => self.here.peek = Some(p),
                Err(e) => log!("windows of an app: {e}"),
            }
        }
        // The old one only goes when the new one is there, so nothing flickers.
        if let (Some(new), Some(_)) = (&mut self.here.peek, &old) {
            let theme = theme::get(&self.settings.theme);
            let _ = new.draw(&self.gfx, theme, 1.0 / 60.0);
        }
        drop(old);
        self.here.on_peek = false;
        self.here.dock.quiet = self.here.peek.is_some();
        self.here.dirty = true;
    }

    /// Until the cursor points at another icon.
    fn close_peek(&mut self) {
        self.stop(PEEK);
        self.here.peek = None;
        (self.here.on_peek, self.here.dock.quiet) = (false, self.here.launch.is_some() || self.here.fan.is_some());
    }

    fn handle_peek(&mut self, m: Msg) {
        let Some(p) = &mut self.here.peek else { return };
        let (window, at) = (p.window, point(m.l));
        match m.msg {
            WM_MOUSEMOVE => {
                p.point(Some(at));
                if !std::mem::replace(&mut self.here.on_peek, true) {
                    self.track(window);
                }
                self.stop(LEAVE);
                self.stop(PEEK);
                self.here.dock.hover.to = 1.0;
            }
            WM_MOUSELEAVE => {
                p.point(None);
                self.here.on_peek = false;
                self.timer(LEAVE, STAY);
            }
            WM_LBUTTONUP | WM_MBUTTONUP => match p.hit(at.0, at.1) {
                Some(Hit::Show(w)) if m.msg == WM_LBUTTONUP => {
                    apps::show(w);
                    self.close_peek();
                    self.here.dock.hover.to = 0.0;
                    self.timer(LEAVE, STAY);
                }
                Some(Hit::Show(w) | Hit::Close(w)) => apps::close(w),
                None => {}
            },
            _ => {}
        }
        self.here.dirty = true;
    }

    /// Files were let go over the dock.
    fn dropped(&mut self, files: Vec<String>) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        self.here.dock.cursor.to = (p.x - self.strip().left) as f32;
        let at = self.here.dock.pointed();
        if at.is_some_and(|i| self.here.dock.items[i].kind == Kind::Bin) {
            return apps::recycle(files);
        }
        let before = at.unwrap_or(self.here.dock.items.len());
        let place = self.here.dock.items[..before].iter().filter(|i| i.kind == Kind::App && i.pinned).count();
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
        if self.any(|p| p.dock.drag.is_some()) {
            // Not now: the row would change under the cursor.
            return main_timer(REFRESH, 200);
        }
        let open = apps::windows(&mut self.known);
        let pins = self.settings.pins.clone().unwrap_or_default();
        let screens = std::iter::once(&self.here).chain(&self.others);
        let size = screens.map(|p| icon_size(&p.dock.m, &self.settings)).max().unwrap_or(128);
        let again = std::mem::replace(&mut self.icon_px, size) != size;
        self.each(|a| {
            let dock = &mut a.here.dock;
            dock.show_bin = a.settings.bin;
            if again {
                dock.items.iter_mut().for_each(|i| i.asked = false);
            }
            for pin in dock.sync(&pins, &open) {
                let _ = a.jobs.send(Job::Icon(pin, size));
            }
            dock.layout();
            if let Some(p) = &a.here.peek {
                let now = a.here.dock.items.iter().find(|i| i.pin.path == p.of).map(|i| i.windows.clone()).unwrap_or_default();
                let (mut new, mut old) = (now, p.windows());
                new.sort();
                old.sort();
                if new != old {
                    a.here.peek_at = (!new.is_empty()).then(|| p.of.clone());
                    a.show_peek();
                }
            }
        });
        if self.settings.replace_taskbar {
            taskbar::keep_away();
        }
        self.check_cover();
    }

    /// Looks whether a dock is in the way of something.
    fn check_cover(&mut self) {
        self.game = apps::game();
        winkey::watch(self.settings.windows_key && !self.game);
        self.each(|a| {
            let (strip, m, bar) = (a.strip(), a.here.dock.m, a.here.dock.bar);
            // Where it lies when it is out, even if it is away now.
            let place = RECT {
                left: strip.left + bar.x as i32,
                right: strip.left + bar.right() as i32,
                top: strip.bottom - (m.bar + m.margin) as i32,
                bottom: strip.bottom,
            };
            a.here.covered = apps::covered(&place);
            a.here.full = apps::full_screen(&a.here.screen.all);
            a.show_or_hide();
        });
        self.watch_edges();
        self.fill_bars();
        unsafe {
            // The window in front is also watched while it moves. Only its
            // thread: all of them would wake the dock too often.
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            if self.front_hook.as_ref().is_none_or(|h| h.0 != thread) {
                if let Some((_, h)) = self.front_hook.take() {
                    let _ = UnhookWinEvent(h);
                }
                if thread != 0 {
                    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
                    let (from, to) = (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE);
                    self.front_hook = Some((thread, SetWinEventHook(from, to, None, Some(on_event), 0, thread, flags)));
                }
            }
        }
    }

    /// Waits for the cursor at the edge of each screen where the dock is away.
    fn watch_edges(&mut self) {
        let (mut zones, mut views) = (Vec::new(), Vec::new());
        self.each(|a| {
            if a.hidden() && !a.game {
                zones.push(a.zone());
                views.push(a.here.view.0 as isize);
            }
        });
        self.waiting = views;
        edge::watch(zones);
    }

    /// `by_key`: with a number instead of the mouse.
    fn click(&mut self, i: usize, by_key: bool) {
        let item = &self.here.dock.items[i];
        if item.kind == Kind::App
            && item.windows.is_empty()
            && let Some(folder) = apps::folder_of(&item.pin)
        {
            return self.toggle_fan(i, folder, by_key);
        }
        // The launcher brings back what was in front, so that has to be there.
        self.close_fan(self.here.dock.items[i].kind == Kind::Moon);
        // The order of the windows may be a moment old.
        let open = apps::windows(&mut self.known);
        let item = &self.here.dock.items[i];
        match item.kind {
            Kind::Moon => return self.toggle_launcher(),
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
        apps::open(&self.here.dock.items[i].pin.path);
        self.here.dock.start_hop(i);
    }

    fn menu(&mut self, i: Option<usize>, x: i32, y: i32) {
        const OPEN: usize = 1;
        const KEEP: usize = 2;
        const CLOSE: usize = 3;
        const SETTINGS: usize = 4;
        const QUIT: usize = 5;
        const EMPTY: usize = 6;
        const TASKBAR: usize = 7;
        const WINDOWS: usize = 8;
        const WINDOW: usize = 100;
        self.close_peek();
        let bin = i.is_some_and(|i| self.here.dock.items[i].kind == Kind::Bin);
        let item = i.map(|i| &self.here.dock.items[i]).filter(|i| i.kind == Kind::App);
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
                if self.here.dock.bin_full {
                    add(EMPTY, "Empty Recycle Bin...");
                }
            } else {
                if i.is_some() {
                    add(WINDOWS, "Windows Start menu");
                }
                if self.settings.replace_taskbar {
                    add(TASKBAR, "Show the taskbar for a moment");
                }
                add(SETTINGS, "LwkDock settings");
                line();
                add(QUIT, "Quit LwkDock");
            }
            let before = GetForegroundWindow();
            // Without this, a click elsewhere would not close the menu.
            let _ = SetForegroundWindow(self.here.pad);
            let flags = TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_RIGHTBUTTON;
            let chosen = TrackPopupMenu(menu, flags, x, y, None, self.here.pad, None).0 as usize;
            let _ = DestroyMenu(menu);
            if chosen == 0 || chosen == KEEP {
                let _ = SetForegroundWindow(before);
            }
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            if !PtInRect(&self.here.pad_at, p).as_bool() {
                self.mouse_left();
            }
            chosen
        };
        match (chosen, i) {
            (SETTINGS, _) => self.open_settings(),
            (TASKBAR, _) => taskbar::lend(),
            (WINDOWS, _) => winkey::windows_menu(),
            (QUIT, _) => self.quit = true,
            (OPEN, _) if bin => apps::open(apps::BIN),
            (EMPTY, _) => apps::empty_bin(),
            (OPEN, Some(i)) => self.open(i),
            (KEEP, Some(i)) => self.keep(i),
            (CLOSE, Some(i)) => self.here.dock.items[i].windows.iter().for_each(|w| apps::close(*w)),
            (n, Some(i)) if n >= WINDOW => {
                if let Some(w) = self.here.dock.items[i].windows.get(n - WINDOW) {
                    apps::show(*w);
                }
            }
            _ => {}
        }
    }

    /// Pins an app, or no longer.
    fn keep(&mut self, i: usize) {
        let item = &self.here.dock.items[i];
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
            let dock = (self.here.dock.m.bar + self.here.dock.m.margin).ceil() as i32;
            match Prefs::new(PREFS_CLASS, self.instance, self.here.screen.scale, self.here.screen.work, dock) {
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
        let mut window = hwnd(m.window);
        if m.msg == WM_EDGE {
            self.each(|a| a.stop(DWELL));
            let Some(view) = m.w.0.checked_sub(1).and_then(|i| self.waiting.get(i)) else { return };
            window = hwnd(*view);
        }
        match self.others.iter().position(|p| p.owns(window)) {
            Some(i) => {
                std::mem::swap(&mut self.here, &mut self.others[i]);
                self.handle_here(m, window);
                std::mem::swap(&mut self.here, &mut self.others[i]);
            }
            None => self.handle_here(m, window),
        }
    }

    fn handle_here(&mut self, m: Msg, window: HWND) {
        if self.prefs.as_ref().is_some_and(|p| p.window == window) {
            return self.handle_prefs(m);
        }
        if self.here.peek.as_ref().is_some_and(|p| p.window == window) {
            return self.handle_peek(m);
        }
        if self.here.bar.as_ref().is_some_and(|b| b.window == window) {
            return self.handle_bar(m);
        }
        if self.here.launch.as_ref().is_some_and(|l| l.sheet.window == window) {
            return self.handle_launcher(m);
        }
        if self.here.center.as_ref().is_some_and(|c| c.sheet.window == window) {
            return self.handle_center(m);
        }
        if self.here.fan.as_ref().is_some_and(|f| f.sheet.window == window) {
            return self.handle_fan(m);
        }
        let mouse = (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&m.msg) || matches!(m.msg, WM_MOUSELEAVE | WM_CAPTURECHANGED);
        if mouse && window != self.here.pad {
            // From a window that is gone by now.
            return;
        }
        if m.msg == NEW_TASKBAR.get() {
            taskbar::hide_again();
            self.refit = true;
            return;
        }
        match m.msg {
            WM_MOUSEMOVE => self.mouse_at(m.l),
            WM_MOUSELEAVE => self.mouse_left(),
            WM_LBUTTONDOWN if !self.hidden() => {
                self.mouse_at(m.l);
                self.here.pressed_at = point(m.l);
                self.here.dock.pressed = self.here.dock.pointed();
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED if self.here.dock.drag.is_some() => self.drop_icon(),
            WM_DROPFILES => {
                let files = apps::dropped_files(m.w);
                self.dropped(files);
            }
            WM_LBUTTONUP => {
                self.here.dirty = true;
                if let Some(i) = self.here.dock.pressed.take()
                    && self.here.dock.pointed() == Some(i)
                {
                    self.close_peek();
                    self.click(i, false);
                }
            }
            WM_MBUTTONUP if !self.hidden() => {
                if let Some(i) = self.here.dock.pointed().filter(|i| self.here.dock.items[*i].kind == Kind::App) {
                    self.open(i);
                }
            }
            WM_RBUTTONUP if !self.hidden() => {
                self.mouse_at(m.l);
                self.menu(self.here.dock.pointed(), m.l.0 as i16 as i32, self.here.pad_at.top - 4);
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
                        self.here.called = true;
                        self.check_cover();
                        // Goes away again if the cursor never comes to it.
                        self.timer(LEAVE, STAY_AT_FIRST);
                    }
                    PEEK if !self.here.on_peek => self.show_peek(),
                    LEAVE if !self.here.on_pad && !self.here.on_peek => {
                        let mut p = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut p);
                        }
                        // Also while a file is dragged there: then no message
                        // tells that the cursor is on the dock.
                        let there = !self.hidden() && unsafe { PtInRect(&self.here.pad_at, p).as_bool() };
                        if there || self.zone().has(p) || self.here.dock.numbers.to > 0.0 {
                            self.timer(LEAVE, STAY);
                        } else {
                            self.here.called = false;
                            self.close_peek();
                            (self.here.peek_at, self.here.dock.hover.to) = (None, 0.0);
                            self.check_cover();
                        }
                    }
                    WALLPAPER => self.each(Self::ask_wallpaper),
                    TICK => self.tick(),
                    AWAY => self.apply_taskbar(),
                    APPS => {
                        self.read_apps();
                        self.look();
                    }
                    BESIDE => self.center_timer(),
                    NEWS => self.center_news(),
                    HOLD => self.hold_timer(),
                    OUTSIDE => self.launcher_timer(),
                    ASIDE => self.fan_timer(),
                    SAVE => settings::save(&self.settings),
                    _ => {}
                }
            }
            WM_DONE => self.collect(),
            WM_EDGE if self.hidden() => self.timer(DWELL, REST_ON_EDGE),
            WM_SOUND => self.fill_bars(),
            // Also after sleep, when the clock is behind.
            WM_POWERBROADCAST if window.0 as isize == VIEW.get() => self.tick(),
            WM_BIN if self.settings.bin => {
                let _ = self.jobs.send(Job::Bin);
            }
            WM_WINKEY => self.windows_key(Said::unpack(m.w)),
            WM_SETTINGS => self.open_settings(),
            WM_QUIT_DOCK => self.quit = true,
            WM_SETTINGCHANGE if window.0 as isize == VIEW.get() => {
                if m.w.0 == SPI_SETDESKWALLPAPER.0 as usize {
                    main_timer(WALLPAPER, 600);
                } else {
                    let now = Screen::list(self.settings.everywhere);
                    let same = now.len() == self.others.len() + 1 && now.iter().all(|s| self.any(|p| p.screen == *s));
                    self.refit |= !same;
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED if window.0 as isize == VIEW.get() => {
                self.refit = true;
                main_timer(WALLPAPER, 600);
            }
            _ => {}
        }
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
                self.apply_taskbar();
                self.fit_all();
                // Not on every step of a slider.
                main_timer(SAVE, 500);
            }
        }
    }

    /// Takes what the worker has ready.
    fn collect(&mut self) {
        let next = |a: &Self| {
            let more = || a.folder_done.try_recv().or_else(|_| a.found.try_recv()).or_else(|_| a.told.try_recv());
            a.done.try_recv().or_else(|_| a.slow_done.try_recv()).or_else(|_| more())
        };
        while let Ok(done) = next(self) {
            match done {
                Done::Icon(path, image, name) => self.each(|a| {
                    let p = &mut a.here;
                    let Some(surface) = &p.surface else { return };
                    for item in p.dock.items.iter_mut().filter(|i| i.kind == Kind::App && i.pin.path == path) {
                        item.bitmap = image.as_ref().and_then(|i| surface.bitmap(i).ok());
                        if item.pin.name.is_empty() {
                            item.pin.name = name.clone();
                        }
                    }
                }),
                Done::Wallpaper(b, strip) => self.each(|a| a.take_wallpaper(&b, strip)),
                Done::Bin(full) => self.each(|a| a.here.dock.bin_full = full),
                Done::Status(s) => self.status = s,
                Done::Folder(path, items) => {
                    log!("folder with {} items", items.len());
                    if path.is_none() {
                        self.shelf.recent = items.clone();
                    }
                    self.each(|a| a.launcher_hears(|l, _| l.state.fill_folder(&path, &items)));
                    continue;
                }
                Done::Newest(news) => {
                    log!("the newest of {}", news.count);
                    self.each(|a| a.take_news(news.clone()));
                    continue;
                }
                Done::Found(query, items) => {
                    log!("found {} files", items.len());
                    self.each(|a| a.launcher_hears(|l, shelf| l.state.take_found(&query, &items, shelf)));
                    continue;
                }
                Done::Apps(list, places) => {
                    self.take_apps(list, places);
                    continue;
                }
                Done::System(s) => {
                    self.take_system(s);
                    continue;
                }
                Done::Tray(icons) => {
                    self.take_tray(icons);
                    continue;
                }
                Done::Tile(id, size, image) => {
                    self.take_tile(id, size, image);
                    continue;
                }
            }
            self.each(|a| a.here.dirty = true);
        }
        // There may be a new name or status for them.
        self.fill_bars();
    }
}

/// A timer that is not about one screen.
fn main_timer(id: usize, ms: u32) {
    unsafe { SetTimer(Some(hwnd(VIEW.get())), id, ms, None) };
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
