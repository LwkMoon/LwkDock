//! The settings window.

use crate::autostart;
use crate::gfx::*;
use crate::settings::{Hide, Settings, Size};
use crate::theme::{self, AMBER, CREAM, Color, GOLD, THEMES, fade, get, rgb};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

pub const WIDTH: f32 = 540.0;
pub const HEIGHT: f32 = 602.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Page(usize),
    Theme(usize),
    Icons(Size),
    Magnify,
    Glass,
    When(Hide),
    Labels,
    Tiles,
    Previews,
    Live,
    Bin,
    Everywhere,
    WindowsKey,
    MenuBar,
    Taskbar,
    Autostart,
    Quit,
}
use Control::*;

const LOOK: [Control; 12] = [
    Page(0),
    Page(1),
    Theme(0),
    Theme(1),
    Icons(Size::Small),
    Icons(Size::Medium),
    Icons(Size::Large),
    Magnify,
    Glass,
    Labels,
    Tiles,
    Quit,
];
const DOCK: [Control; 14] = [
    Page(0),
    Page(1),
    When(Hide::Smart),
    When(Hide::Never),
    When(Hide::Always),
    Previews,
    Live,
    Bin,
    Everywhere,
    WindowsKey,
    MenuBar,
    Taskbar,
    Autostart,
    Quit,
];

fn all(page: usize) -> &'static [Control] {
    if page == 0 { &LOOK } else { &DOCK }
}

/// The rows with a switch: where the card is, and what is in it.
const LOOK_SWITCHES: (f32, &[Control]) = (388.0, &[Labels, Tiles]);
const DOCK_SWITCHES: (f32, &[Control]) = (THEMES_TOP + ROW, &[Previews, Live, Bin, Everywhere, WindowsKey, MenuBar, Taskbar, Autostart]);

const LEFT: f32 = 24.0;
const INNER: f32 = WIDTH - 2.0 * LEFT;
const THEMES_TOP: f32 = 88.0;
const SLIDERS_TOP: f32 = 240.0;
const HIDE_TOP: f32 = THEMES_TOP;
const ROW: f32 = 44.0;

/// One of three buttons next to each other, in the row at `top`.
fn choice(top: f32, i: i32) -> Rect {
    Rect::new(LEFT + INNER - 14.0 - 288.0 + i as f32 * 96.0, top + 7.0, 96.0, 30.0)
}

/// Where it is, in units of 1/96 inch.
fn area(c: Control) -> Rect {
    let row = |top: f32, i: f32| Rect::new(LEFT, top + i * ROW, INNER, ROW);
    match c {
        Page(i) => Rect::new(WIDTH - LEFT - 180.0 + i as f32 * 90.0, 28.0, 90.0, 32.0),
        Theme(i) => Rect::new(LEFT + i as f32 * 256.0, THEMES_TOP, 236.0, 134.0),
        Icons(i) => choice(SLIDERS_TOP, i as i32),
        Magnify => row(SLIDERS_TOP, 1.0),
        Glass => row(SLIDERS_TOP, 2.0),
        When(h) => choice(HIDE_TOP, h as i32),
        Quit => Rect::new(LEFT, HEIGHT - 48.0, 116.0, 32.0),
        switch => {
            let card = [LOOK_SWITCHES, DOCK_SWITCHES].into_iter().find(|c| c.1.contains(&switch)).unwrap_or(DOCK_SWITCHES);
            row(card.0, card.1.iter().position(|c| *c == switch).unwrap_or(0) as f32)
        }
    }
}

fn track(c: Control) -> Rect {
    let r = area(c);
    Rect::new(r.x + 170.0, r.cy() - 2.0, 250.0, 4.0)
}

#[derive(PartialEq)]
pub enum Action {
    Nothing,
    Changed,
    Quit,
}

#[derive(Default)]
pub struct State {
    page: usize,
    hover: Option<Control>,
    drag: Option<Control>,
    pressed: Option<Control>,
    focus: Option<Control>,
    autostart: bool,
}

impl State {
    pub fn on(page: usize) -> Self {
        Self { page, ..Default::default() }
    }
}

pub struct Prefs {
    pub window: HWND,
    surface: Option<Surface>,
    s: f32,
    state: State,
    pub dirty: bool,
}

fn value(c: Control, s: &Settings) -> (f32, String) {
    match c {
        Magnify if s.magnification < 0.01 => (0.0, "Off".into()),
        Magnify => (s.magnification, format!("{:.0}%", s.magnification * 100.0)),
        _ => (s.glass, format!("{:.0}%", s.glass * 100.0)),
    }
}

fn set_value(c: Control, s: &mut Settings, v: f32) {
    let v = v.clamp(0.0, 1.0);
    match c {
        Magnify => s.magnification = (v * 100.0).round() / 100.0,
        Glass => s.glass = (v * 100.0).round() / 100.0,
        _ => {}
    }
}

impl Prefs {
    pub fn new(class: PCWSTR, instance: HINSTANCE, s: f32, screen: RECT, dock: i32) -> Result<Self> {
        unsafe {
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let mut r = RECT { left: 0, top: 0, right: (WIDTH * s) as i32, bottom: (HEIGHT * s) as i32 };
            windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi(&mut r, style, false, WS_EX_NOREDIRECTIONBITMAP, (s * 96.0) as u32)?;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let x = (screen.left + screen.right - w) / 2;
            // Above the dock, if there is room.
            let y = ((screen.top + screen.bottom - h) / 2).min(screen.bottom - dock - h).max(screen.top);
            let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW;
            let window = CreateWindowExW(ex, class, w!("LwkDock settings"), style, x, y, w, h, None, None, Some(instance), None)?;
            let state = State { autostart: autostart::is_enabled(), ..Default::default() };
            Ok(Self { window, surface: None, s, state, dirty: true })
        }
    }

    pub fn front(&self) {
        unsafe {
            let _ = ShowWindow(self.window, if IsIconic(self.window).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.window);
        }
    }

    /// After the graphics card was lost.
    pub fn forget_surface(&mut self) {
        self.surface = None;
        self.dirty = true;
    }

    pub fn close(mut self) {
        self.surface = None;
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }

    pub fn draw(&mut self, gfx: &Gfx, settings: &Settings) -> Result<()> {
        self.dirty = false;
        if self.surface.is_none() {
            self.surface = Some(Surface::window(gfx, self.window, (WIDTH * self.s) as u32, (HEIGHT * self.s) as u32)?);
        }
        let dark = BOOL::from(get(&settings.theme).dark);
        unsafe {
            let _ = DwmSetWindowAttribute(self.window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        }
        let surface = self.surface.as_ref().ok_or(E_FAIL)?;
        paint(gfx, surface, self.s, settings, &self.state)?;
        surface.present()
    }

    pub fn message(&mut self, msg: u32, w: WPARAM, l: LPARAM, settings: &mut Settings) -> Action {
        let (x, y) = ((l.0 as i16) as f32 / self.s, ((l.0 >> 16) as i16) as f32 / self.s);
        let under = all(self.state.page).iter().copied().find(|c| area(*c).has(x, y));
        match msg {
            WM_MOUSEMOVE => {
                if let Some(c) = self.state.drag {
                    return self.slide(c, x, settings);
                }
                if self.state.hover != under {
                    self.state.hover = under;
                    self.dirty = true;
                }
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.window,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
            }
            WM_MOUSELEAVE => {
                self.state.hover = None;
                self.dirty = true;
            }
            WM_LBUTTONDOWN => {
                self.state.focus = None;
                self.state.pressed = under;
                self.dirty = true;
                unsafe { SetCapture(self.window) };
                if let Some(c @ (Magnify | Glass)) = under
                    && x > track(c).x - 12.0
                {
                    self.state.drag = Some(c);
                    return self.slide(c, x, settings);
                }
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.dirty = true;
                let (pressed, drag) = (self.state.pressed.take(), self.state.drag.take());
                if let Some(c) = pressed.filter(|_| drag.is_none() && pressed == under) {
                    return self.press(c, settings);
                }
            }
            WM_KEYDOWN => return self.key(VIRTUAL_KEY(w.0 as u16), settings),
            _ => {}
        }
        Action::Nothing
    }

    fn slide(&mut self, c: Control, x: f32, settings: &mut Settings) -> Action {
        let t = track(c);
        let before = settings.clone();
        set_value(c, settings, (x - t.x) / t.w);
        self.dirty = true;
        if *settings == before { Action::Nothing } else { Action::Changed }
    }

    fn press(&mut self, c: Control, settings: &mut Settings) -> Action {
        self.dirty = true;
        match c {
            Page(i) => {
                self.state.page = i;
                return Action::Nothing;
            }
            Theme(i) => settings.theme = THEMES[i].id.into(),
            Icons(i) => settings.size = i,
            When(h) => settings.hide = h,
            Labels => settings.labels = !settings.labels,
            Tiles => settings.tiles = !settings.tiles,
            Previews => settings.previews = !settings.previews,
            Live => settings.live = !settings.live,
            Bin => settings.bin = !settings.bin,
            Everywhere => settings.everywhere = !settings.everywhere,
            WindowsKey => settings.windows_key = !settings.windows_key,
            MenuBar => settings.menu_bar = !settings.menu_bar,
            Taskbar => settings.replace_taskbar = !settings.replace_taskbar,
            Autostart => {
                autostart::set_enabled(!self.state.autostart);
                self.state.autostart = autostart::is_enabled();
                return Action::Nothing;
            }
            Quit => return Action::Quit,
            _ => return Action::Nothing,
        }
        Action::Changed
    }

    fn key(&mut self, key: VIRTUAL_KEY, settings: &mut Settings) -> Action {
        self.dirty = true;
        let list = all(self.state.page);
        let at = self.state.focus.and_then(|f| list.iter().position(|c| *c == f));
        let n = list.len();
        match key {
            VK_TAB => {
                let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let next = match at {
                    None if back => n - 1,
                    None => 0,
                    Some(i) if back => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                };
                self.state.focus = Some(list[next]);
            }
            VK_ESCAPE => unsafe {
                let _ = PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            VK_SPACE | VK_RETURN => {
                if let Some(c) = self.state.focus {
                    return self.press(c, settings);
                }
            }
            VK_LEFT | VK_RIGHT => {
                if let Some(c @ (Magnify | Glass)) = self.state.focus {
                    let v = value(c, settings).0 + if key == VK_LEFT { -0.05 } else { 0.05 };
                    set_value(c, settings, v);
                    return Action::Changed;
                }
            }
            _ => {}
        }
        Action::Nothing
    }
}

fn title(c: Control) -> (&'static str, &'static str) {
    match c {
        Magnify => ("Magnification", ""),
        Glass => ("Glass", ""),
        Labels => ("App names", "Shown above the icon you point at"),
        Tiles => ("Icon tiles", "Gives all icons the same shape"),
        Previews => ("Window previews", "Live, above the icon you rest on"),
        Live => ("Live glass", "Shows what moves behind the dock"),
        Bin => ("Recycle Bin", "At the end of the dock"),
        Everywhere => ("On every screen", "Not only on the main one"),
        WindowsKey => ("Windows key", "Launcher, and apps with 1 to 9"),
        MenuBar => ("Menu bar", "At the top: app, network and time"),
        Taskbar => ("Replace the taskbar", "It comes back when LwkDock quits"),
        Autostart => ("Start with Windows", ""),
        _ => ("", ""),
    }
}

/// Draws the whole window. Also used for pictures.
pub fn paint(gfx: &Gfx, to: &Surface, s: f32, settings: &Settings, state: &State) -> Result<()> {
    let t = get(&settings.theme);
    let px = |r: Rect| Rect::new((r.x * s).round(), (r.y * s).round(), (r.w * s).round(), (r.h * s).round());
    let hair = s.round().max(1.0);
    to.clear(gfx, t.page);
    to.draw(gfx, |c| {
        let text = |str: &str, r: Rect, size: f32, bold: bool, align: Align, col: Color| c.text(str, px(r), size * s, bold, align, col);
        c.moon(43.0 * s, 44.0 * s, 15.0 * s, if t.dark { CREAM } else { AMBER }, GOLD);
        text("LwkDock", Rect::new(72.0, 20.0, 300.0, 28.0), 20.0, true, Align::Left, t.text);
        text("Changes show on the dock right away.", Rect::new(72.0, 46.0, 400.0, 20.0), 12.5, false, Align::Left, t.dim);

        for (i, name) in ["Look", "Dock"].into_iter().enumerate() {
            let (r, on) = (area(Page(i)), state.page == i);
            if on || state.hover == Some(Page(i)) {
                c.fill(px(r.grow(-2.0)), 8.0 * s, if on { t.card } else { t.page });
            }
            if on {
                c.outline(px(r.grow(-2.0)), 8.0 * s, hair, t.accent);
            }
            text(name, r, 13.0, on, Align::Center, if on || state.hover == Some(Page(i)) { t.text } else { t.dim });
        }
        let card = |top: f32, rows: usize| {
            let card = px(Rect::new(LEFT, top, INNER, rows as f32 * ROW));
            c.fill(card, 12.0 * s, t.card);
            c.outline(card, 12.0 * s, hair, t.line);
            for i in 1..rows {
                c.fill(px(Rect::new(LEFT + 14.0, top + i as f32 * ROW, INNER - 28.0, 0.0)).grow_down(hair), 0.0, t.line);
            }
        };
        let sizes = [(Size::Small, "Small"), (Size::Medium, "Medium"), (Size::Large, "Large")];
        let hides = [(Hide::Smart, "When covered"), (Hide::Never, "Never"), (Hide::Always, "Always")];
        let (name, top, choices, switches) = if state.page == 0 {
            card(SLIDERS_TOP, 3);
            card(LOOK_SWITCHES.0, LOOK_SWITCHES.1.len());
            ("Size", SLIDERS_TOP, sizes.map(|(i, name)| (Icons(i), name, settings.size == i)), LOOK_SWITCHES.1)
        } else {
            card(HIDE_TOP, 1 + DOCK_SWITCHES.1.len());
            ("Hide the dock", HIDE_TOP, hides.map(|(h, name)| (When(h), name, settings.hide == h)), DOCK_SWITCHES.1)
        };
        if state.page == 0 {
            for (i, theme) in THEMES.iter().enumerate() {
                let r = area(Theme(i));
                let chosen = std::ptr::eq(theme, t);
                c.fill(px(r), 12.0 * s, t.card);
                sample(c, px(Rect::new(r.x + 6.0, r.y + 6.0, r.w - 12.0, 88.0)), s, theme);
                text(theme.name, Rect::new(r.x + 14.0, r.y + 98.0, 160.0, 32.0), 13.5, true, Align::Left, t.text);
                let hovered = state.hover == Some(Theme(i));
                let line = if chosen {
                    t.accent
                } else if hovered {
                    t.dim
                } else {
                    t.line
                };
                c.outline(px(r), 12.0 * s, if chosen { 2.0 * s } else { hair }, line);
                let (x, y) = ((r.right() - 22.0) * s, (r.y + 114.0) * s);
                if chosen {
                    c.dot(x, y, 8.0 * s, t.accent);
                    c.dot(x, y, 3.0 * s, t.on_accent);
                } else {
                    c.dot(x, y, 8.0 * s, t.line);
                    c.dot(x, y, 8.0 * s - hair, t.card);
                }
            }

            for control in [Magnify, Glass] {
                let (r, (v, shown)) = (area(control), value(control, settings));
                text(title(control).0, Rect::new(r.x + 14.0, r.y, 150.0, r.h), 13.5, false, Align::Left, t.text);
                text(&shown, Rect::new(r.right() - 74.0, r.y, 60.0, r.h), 12.5, false, Align::Right, t.dim);
                let bar = track(control);
                c.fill(px(bar), 2.0 * s, t.line);
                c.fill(px(Rect::new(bar.x, bar.y, bar.w * v, bar.h)), 2.0 * s, t.accent);
                let (x, y) = ((bar.x + bar.w * v) * s, bar.cy() * s);
                let big = state.hover == Some(control) || state.drag == Some(control);
                c.dot(x, y, if big { 9.0 } else { 8.0 } * s, t.accent);
                c.dot(x, y, 3.0 * s, t.on_accent);
            }
        }
        text(name, Rect::new(LEFT + 14.0, top, 160.0, ROW), 13.5, false, Align::Left, t.text);
        let first = area(choices[0].0);
        c.fill(px(Rect::new(first.x, first.y, 288.0, first.h)), 8.0 * s, t.page);
        for (control, name, on) in choices {
            let r = area(control);
            if on {
                c.fill(px(r.grow(-2.0)), 6.0 * s, t.accent);
            } else if state.hover == Some(control) {
                c.fill(px(r.grow(-2.0)), 6.0 * s, t.line);
            }
            text(name, r, 12.5, on, Align::Center, if on { t.on_accent } else { t.text });
        }

        for &control in switches {
            let on = match control {
                Labels => settings.labels,
                Tiles => settings.tiles,
                Previews => settings.previews,
                Live => settings.live,
                Bin => settings.bin,
                Everywhere => settings.everywhere,
                WindowsKey => settings.windows_key,
                MenuBar => settings.menu_bar,
                Taskbar => settings.replace_taskbar,
                _ => state.autostart,
            };
            let (r, (name, hint)) = (area(control), title(control));
            text(name, Rect::new(r.x + 14.0, r.y, 150.0, r.h), 13.5, false, Align::Left, t.text);
            text(hint, Rect::new(r.x + 170.0, r.y, 240.0, r.h), 12.5, false, Align::Left, t.dim);
            let knob = Rect::new(r.right() - 14.0 - 38.0, r.cy() - 11.0, 38.0, 22.0);
            c.fill(px(knob), 11.0 * s, if on { t.accent } else { t.line });
            let x = if on { knob.right() - 11.0 } else { knob.x + 11.0 };
            c.dot(x * s, knob.cy() * s, 8.0 * s, if on { t.on_accent } else { t.dim });
        }

        let r = area(Quit);
        let back = if state.hover == Some(Quit) { t.line } else { t.card };
        c.fill(px(r), 8.0 * s, back);
        c.outline(px(r), 8.0 * s, hair, t.line);
        text("Quit LwkDock", r, 13.0, false, Align::Center, t.text);
        let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
        text(version, Rect::new(WIDTH - LEFT - 200.0, r.y, 200.0, r.h), 12.0, false, Align::Right, t.dim);

        if let Some(f) = state.focus {
            c.outline(px(area(f).grow(3.0)), 13.0 * s, 2.0 * s, t.text);
        }
    })
}

impl Rect {
    fn grow_down(mut self, by: f32) -> Self {
        self.h += by;
        self
    }
}

/// A small dock in the colours of a theme.
fn sample(c: &Canvas, r: Rect, s: f32, theme: &theme::Theme) {
    let radius = 8.0 * s;
    if theme.dark {
        c.fill_gradient(r, radius, rgb(0x050404), rgb(0x2A1E0C));
        c.moon(r.right() - 38.0 * s, r.y + 28.0 * s, 13.0 * s, CREAM, GOLD);
        for (x, y) in [(22.0, 18.0), (58.0, 34.0), (96.0, 14.0), (132.0, 30.0)] {
            c.dot(r.x + x * s, r.y + y * s, 0.9 * s, fade(CREAM, 0.6));
        }
    } else {
        c.fill_gradient(r, radius, rgb(0x3F6FD8), rgb(0xD98BB4));
    }
    let bar = Rect::new(r.cx() - 72.0 * s, r.bottom() - 38.0 * s, 144.0 * s, 30.0 * s);
    c.fill(bar, 9.0 * s, fade(theme.tint, if theme.dark { 0.82 } else { 0.34 }));
    c.outline(bar, 9.0 * s, s.max(1.0), fade(theme.rim, 0.8));
    for i in 0..5 {
        let tile = Rect::new(bar.x + (9.0 + i as f32 * 26.0) * s, bar.y + 4.0 * s, 20.0 * s, 20.0 * s);
        if i == 0 {
            c.fill(tile, 5.0 * s, rgb(0x15120D));
            c.moon(tile.cx(), tile.cy(), 5.5 * s, CREAM, GOLD);
        } else {
            c.fill(tile, 5.0 * s, if theme.dark { rgb(0x3A3227) } else { [1.0, 1.0, 1.0, 0.92] });
        }
        if i == 1 || i == 2 {
            c.dot(tile.cx(), bar.bottom() - 3.0 * s, 1.2 * s, theme.dot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_do_not_overlap_and_fit() {
        for (list, i) in [&LOOK[..], &DOCK].into_iter().flat_map(|l| (0..l.len()).map(move |i| (l, i))) {
            let (a, r) = (&list[i], area(list[i]));
            assert!(r.x >= 0.0 && r.right() <= WIDTH && r.bottom() <= HEIGHT, "{a:?}");
            for b in &list[i + 1..] {
                let o = area(*b);
                let apart = r.right() <= o.x || o.right() <= r.x || r.bottom() <= o.y || o.bottom() <= r.y;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn sliders_reach_both_ends() {
        let mut s = Settings::default();
        for c in [Magnify, Glass] {
            for v in [0.0, 1.0] {
                set_value(c, &mut s, v);
                assert_eq!(value(c, &s).0, v);
            }
        }
    }
}
