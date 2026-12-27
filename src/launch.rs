//! The launcher: a panel of glass that grows out of the dock above the moon,
//! with a search field, all installed apps, and the buttons to leave.

use crate::find::{self, Entry, Hit, Used};
use crate::gfx::*;
use crate::motion::Spring;
use crate::picture::{Backdrop, Image};
use crate::theme::{Theme, fade};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// In units of 1/96 inch, from the corner of the panel.
const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 540.0;
const PAD: f32 = 18.0;
/// Around the panel, for its shadow.
const MARGIN: f32 = 22.0;
/// The tip that points at the moon.
const TAIL: f32 = 10.0;
const FIELD: Rect = Rect::new(PAD, 16.0, WIDTH - 2.0 * PAD, 40.0);
/// The part that scrolls begins here, and ends above the buttons.
const TOP: f32 = 66.0;
const FOOT: f32 = 46.0;
const COLUMNS: usize = 6;
const CELL: (f32, f32) = ((WIDTH - 2.0 * PAD) / COLUMNS as f32, 88.0);
pub const ICON: f32 = 48.0;
const LABEL: f32 = 28.0;
const ROW: f32 = 44.0;

/// What the buttons do, their symbols and names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leave {
    Lock,
    Sleep,
    Restart,
    Off,
}

const BUTTONS: [(Leave, &str, &str); 4] = [
    (Leave::Lock, "\u{E72E}", "Lock"),
    (Leave::Sleep, "\u{E708}", "Sleep"),
    (Leave::Restart, "\u{E777}", "Restart"),
    (Leave::Off, "\u{E7E8}", "Shut down"),
];

/// The installed apps and their icons, for the launcher on any screen.
#[derive(Default)]
pub struct Shelf {
    pub list: Vec<Entry>,
    pub used: Used,
    /// By id. Without a picture while it is being loaded, or if there is none.
    pub icons: HashMap<String, Option<ID2D1Bitmap1>>,
    pub px: i32,
    /// When the list was read.
    pub read: Option<Instant>,
}

/// An app in the grid, in units from the top of what scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    entry: usize,
    at: Rect,
}

/// Lays the apps in rows: those used most, then all of them. Also returns where
/// the two headings are, and the height of it all.
fn grid(tops: &[usize], all: &[usize]) -> (Vec<Cell>, [f32; 2], f32) {
    let mut cells = Vec::new();
    let mut y = 0.0;
    let headings = [tops, all].map(|part| {
        let heading = y;
        if !part.is_empty() {
            y += LABEL;
            for (i, &entry) in part.iter().enumerate() {
                let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
                cells.push(Cell { entry, at: Rect::new(PAD + column * CELL.0, y + row * CELL.1, CELL.0, CELL.1) });
            }
            y += part.len().div_ceil(COLUMNS) as f32 * CELL.1;
        }
        heading
    });
    (cells, headings, y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Cell(usize),
    Row(usize),
    Clear,
    Button(usize),
}

/// What the panel shows.
pub struct State {
    pub query: String,
    hits: Vec<Hit>,
    cells: Vec<Cell>,
    headings: [f32; 2],
    tops: usize,
    /// Of all that scrolls.
    length: f32,
    height: f32,
    /// The entry that Enter opens.
    chosen: Option<usize>,
    pub hover: Option<Spot>,
    scroll: Spring,
    /// Where the moon is, in units.
    tail: f32,
    /// An app that the cursor carries.
    drag: Option<(usize, f32, f32)>,
}

impl State {
    pub fn new(height: f32, tail: f32) -> Self {
        Self {
            query: String::new(),
            hits: Vec::new(),
            cells: Vec::new(),
            headings: [0.0; 2],
            tops: 0,
            length: 0.0,
            height,
            chosen: None,
            hover: None,
            scroll: Spring::new(0.0, 24.0, 1.0),
            tail,
            drag: None,
        }
    }

    fn room(&self) -> f32 {
        self.height - FOOT - TOP
    }

    /// For a new list of apps. `names` are the apps in the dock.
    pub fn fill(&mut self, shelf: &Shelf, names: &[String]) {
        let tops = find::favourites(&shelf.list, &shelf.used, names, COLUMNS);
        let all: Vec<usize> = (0..shelf.list.len()).filter(|i| !shelf.list[*i].dull).collect();
        (self.cells, self.headings, self.length) = grid(&tops, &all);
        self.tops = tops.len();
        (self.hover, self.drag, self.chosen) = (None, None, None);
        self.look(shelf);
        self.scroll_to(self.scroll.to);
    }

    fn look(&mut self, shelf: &Shelf) {
        self.hits = find::search(&shelf.list, &shelf.used, &self.query, (self.room() / ROW) as usize);
        self.chosen = (!self.hits.is_empty()).then_some(0);
    }

    pub fn ask(&mut self, query: String, shelf: &Shelf) {
        self.query = query;
        self.hover = None;
        self.scroll.jump(0.0);
        self.look(shelf);
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn scroll_to(&mut self, y: f32) {
        self.scroll.to = y.min(self.length - self.room()).max(0.0);
    }

    fn row(i: usize) -> Rect {
        Rect::new(PAD, TOP + i as f32 * ROW, WIDTH - 2.0 * PAD, ROW)
    }

    fn button(&self, i: usize) -> Rect {
        let from_right = (BUTTONS.len() - i) as f32;
        Rect::new(WIDTH - PAD + 4.0 - from_right * 38.0, self.height - FOOT + 6.0, 34.0, 34.0)
    }

    fn cross() -> Rect {
        Rect::new(FIELD.right() - 36.0, FIELD.y + 5.0, 30.0, 30.0)
    }

    pub fn under(&self, x: f32, y: f32) -> Option<Spot> {
        if let Some(i) = (0..BUTTONS.len()).find(|i| self.button(*i).has(x, y)) {
            return Some(Spot::Button(i));
        }
        if !self.query.is_empty() && Self::cross().has(x, y) {
            return Some(Spot::Clear);
        }
        if y < TOP || y >= self.height - FOOT {
            return None;
        }
        if self.searching() {
            return (0..self.hits.len()).find(|i| Self::row(*i).has(x, y)).map(Spot::Row);
        }
        self.cells.iter().position(|c| c.at.has(x, y - TOP + self.scroll.x)).map(Spot::Cell)
    }

    /// The app at a place, if there is one.
    pub fn entry(&self, spot: Spot) -> Option<usize> {
        match spot {
            Spot::Cell(i) => self.cells.get(i).map(|c| c.entry),
            Spot::Row(i) => match self.hits.get(i) {
                Some(Hit::App(e)) => Some(*e),
                _ => None,
            },
            _ => None,
        }
    }

    /// Moves the choice: `x` places on, or `y` rows down.
    fn step(&mut self, x: i32, y: i32) {
        if self.searching() {
            let last = self.hits.len().saturating_sub(1) as i32;
            self.chosen = (!self.hits.is_empty()).then(|| (self.chosen.unwrap_or(0) as i32 + x + y).clamp(0, last) as usize);
            return;
        }
        let Some(now) = self.chosen.filter(|i| *i < self.cells.len()) else {
            // The first one that can be seen.
            self.chosen = self.cells.iter().position(|c| c.at.y >= self.scroll.to);
            return;
        };
        let from = self.cells[now].at;
        let next = if y == 0 {
            (now as i32 + x).clamp(0, self.cells.len() as i32 - 1) as usize
        } else {
            // The next row that way, which can be shorter.
            let rows = self.cells.iter().enumerate().filter(|(_, c)| if y > 0 { c.at.y > from.y } else { c.at.y < from.y });
            let far = |r: &Rect| ((r.y - from.y).abs(), (r.x - from.x).abs());
            rows.min_by(|a, b| far(&a.1.at).partial_cmp(&far(&b.1.at)).unwrap()).map_or(now, |(i, _)| i)
        };
        self.chosen = Some(next);
        let at = self.cells[next].at;
        if at.y - LABEL < self.scroll.to {
            self.scroll_to(at.y - LABEL);
        } else if at.bottom() > self.scroll.to + self.room() {
            self.scroll_to(at.bottom() - self.room());
        }
    }
}

/// Size of the picture for a panel of this height, in units.
pub fn outside(height: f32) -> (f32, f32) {
    (WIDTH + 2.0 * MARGIN, height + MARGIN + TAIL)
}

/// Draws the panel. Returns the ids of the apps whose icons are missing.
pub fn paint(gfx: &Gfx, to: &Surface, s: f32, scene: &Scene, (theme, glass): (&Theme, f32), state: &State, shelf: &Shelf) -> Result<Vec<String>> {
    let px = |r: Rect| Rect::new(((r.x + MARGIN) * s).round(), ((r.y + MARGIN) * s).round(), (r.w * s).round(), (r.h * s).round());
    let all = px(Rect::new(0.0, 0.0, WIDTH, state.height));
    to.clear(gfx, [0.0; 4]);
    // Words have to stay readable over anything, so there is more colour in it
    // than in the dock.
    let strength = (theme.tint_range.0 + (theme.tint_range.1 - theme.tint_range.0) * glass).max(if theme.dark { 0.80 } else { 0.74 });
    let slab = Glass {
        view: [to.width as f32, to.height as f32],
        scale: s,
        radius: 20.0 * s,
        slab: [all.cx(), all.cy(), all.w / 2.0, all.h / 2.0],
        tint: fade(theme.tint, strength),
        rim: theme.rim,
        halo: theme.halo,
        opacity: 1.0,
        shadow: theme.shadow,
        bend: 26.0,
        tail: (state.tail + MARGIN) * s,
        ..Default::default()
    };
    to.glass(gfx, &slab, scene);

    let mut missing = Vec::new();
    to.draw(gfx, |c| {
        let (text, dim) = (theme.text, if theme.dark { theme.dim } else { fade(theme.text, 0.72) });
        let line = s.round().max(1.0);
        let faint = fade(theme.text, 0.07);
        let mut icon = |entry: &Entry, r: Rect, opacity: f32| match shelf.icons.get(&entry.id) {
            Some(Some(b)) => c.image(b, r, opacity),
            Some(None) => c.fill(r.grow(-r.w * 0.08), r.w * 0.2, fade(faint, opacity)),
            None => {
                missing.push(entry.id.clone());
                c.fill(r.grow(-r.w * 0.08), r.w * 0.2, fade(faint, opacity));
            }
        };

        // The search field.
        let field = px(FIELD);
        c.fill(field, 11.0 * s, fade(theme.page, if theme.dark { 0.75 } else { 0.70 }));
        c.outline(field, 11.0 * s, line, fade(theme.accent, 0.9));
        c.symbol("\u{E721}", px(Rect::new(FIELD.x + 4.0, FIELD.y, 36.0, FIELD.h)), 15.0 * s, theme.accent);
        let inner = px(Rect::new(FIELD.x + 42.0, FIELD.y - 0.5, FIELD.w - 84.0, FIELD.h));
        let size = 15.0 * s;
        if state.query.is_empty() {
            let hint = Rect::new(inner.x + 6.0 * s, inner.y, inner.w - 6.0 * s, inner.h);
            c.text("Search apps and settings, or type a sum", hint, size, false, Align::Left, dim);
        }
        // The end of it, if it is too long.
        let mut shown = state.query.as_str();
        while gfx.text_width(shown, size, false) > inner.w - 4.0 * s {
            let mut rest = shown.chars();
            rest.next();
            shown = rest.as_str();
        }
        c.text(shown, inner, size, false, Align::Left, text);
        let caret = inner.x + gfx.text_width(shown, size, false) + s;
        c.fill(Rect::new(caret.round(), field.cy() - 10.0 * s, (1.5 * s).round().max(1.0), 20.0 * s), 0.0, theme.accent);
        if !state.query.is_empty() {
            let r = px(State::cross());
            if state.hover == Some(Spot::Clear) {
                c.fill(r, 8.0 * s, faint);
            }
            c.symbol("\u{E711}", r, 11.0 * s, dim);
        }

        // What was found, or all apps.
        let view = px(Rect::new(0.0, TOP, WIDTH, state.room()));
        let marked = |spot: Spot, i: usize| {
            if state.chosen == Some(i) {
                Some(fade(theme.accent, 0.26))
            } else {
                (state.hover == Some(spot)).then_some(faint)
            }
        };
        if state.searching() {
            for (i, hit) in state.hits.iter().enumerate() {
                let r = State::row(i);
                if let Some(color) = marked(Spot::Row(i), i) {
                    c.fill(px(r), 10.0 * s, color);
                }
                let place = px(Rect::new(r.x + 10.0, r.y + 7.0, 30.0, 30.0));
                let (name, kind) = match hit {
                    Hit::App(e) => {
                        icon(&shelf.list[*e], place, 1.0);
                        (shelf.list[*e].name.as_str(), "App")
                    }
                    Hit::Page(p) => {
                        c.symbol("\u{E713}", place, 20.0 * s, theme.accent);
                        (p.name, "Windows settings")
                    }
                    Hit::Sum(v) => {
                        c.symbol("\u{E8EF}", place, 20.0 * s, theme.accent);
                        (v.as_str(), "Enter copies it")
                    }
                };
                let bold = matches!(hit, Hit::Sum(_));
                c.text(name, px(Rect::new(r.x + 52.0, r.y, r.w - 200.0, r.h)), 14.0 * s, bold, Align::Left, text);
                c.text(kind, px(Rect::new(r.right() - 142.0, r.y, 130.0, r.h)), 12.0 * s, false, Align::Right, dim);
            }
            if state.hits.is_empty() {
                c.text("Nothing found", px(Rect::new(0.0, TOP + 40.0, WIDTH, 40.0)), 14.0 * s, false, Align::Center, dim);
            }
        } else if state.cells.is_empty() {
            let words = if shelf.read.is_some() { "No apps found" } else { "Looking for your apps..." };
            c.text(words, px(Rect::new(0.0, TOP + 40.0, WIDTH, 40.0)), 14.0 * s, false, Align::Center, dim);
        } else {
            c.clip(view, || {
                let down = TOP - state.scroll.x;
                let headings = [("Favourites", state.tops > 0), ("All apps", true)];
                for ((name, there), y) in headings.into_iter().zip(state.headings) {
                    if there {
                        c.text(name, px(Rect::new(PAD + 8.0, y + down, 300.0, LABEL)), 12.5 * s, true, Align::Left, theme.accent);
                    }
                }
                for (i, cell) in state.cells.iter().enumerate() {
                    let r = Rect { y: cell.at.y + down, ..cell.at };
                    if r.bottom() < TOP || r.y > state.height - FOOT {
                        continue;
                    }
                    if let Some(color) = marked(Spot::Cell(i), i) {
                        c.fill(px(r.grow(-2.0)), 12.0 * s, color);
                    }
                    let entry = &shelf.list[cell.entry];
                    let carried = state.drag.is_some_and(|d| d.0 == cell.entry);
                    icon(entry, px(Rect::new(r.cx() - ICON / 2.0, r.y + 9.0, ICON, ICON)), if carried { 0.35 } else { 1.0 });
                    c.text(&entry.name, px(Rect::new(r.x + 5.0, r.y + 60.0, r.w - 10.0, 20.0)), 11.5 * s, false, Align::Center, text);
                }
            });
            if state.length > state.room() {
                let (room, whole) = (state.room() - 8.0, state.length);
                let high = (room * state.room() / whole).max(24.0);
                let y = (room - high) * (state.scroll.x / (whole - state.room())).clamp(0.0, 1.0);
                c.fill(px(Rect::new(WIDTH - 9.0, TOP + 4.0 + y, 4.0, high)), 2.0 * s, fade(theme.accent, 0.55));
            }
        }

        // The lowest row.
        let foot = state.height - FOOT;
        c.fill(px(Rect::new(PAD, foot, WIDTH - 2.0 * PAD, 0.0)).grow(line / 2.0), 0.0, fade(theme.accent, 0.20));
        let count = shelf.list.iter().filter(|e| !e.dull).count();
        let words = match state.hover {
            Some(Spot::Button(i)) => BUTTONS[i].2.to_string(),
            // Names can be cut off in the grid.
            Some(spot) if state.entry(spot).is_some() => state.entry(spot).map(|e| shelf.list[e].name.clone()).unwrap_or_default(),
            _ if count == 0 => String::new(),
            _ => format!("{count} apps"),
        };
        c.text(&words, px(Rect::new(PAD + 8.0, foot + 1.0, 380.0, FOOT)), 12.5 * s, false, Align::Left, dim);
        for (i, (_, symbol, _)) in BUTTONS.iter().enumerate() {
            let (r, on) = (px(state.button(i)), state.hover == Some(Spot::Button(i)));
            if on {
                c.fill(r, 10.0 * s, fade(theme.accent, 0.26));
            }
            c.symbol(symbol, r, 16.0 * s, if on { theme.accent } else { text });
        }

        if let Some((e, x, y)) = state.drag {
            icon(&shelf.list[e], px(Rect::new(x - ICON / 2.0, y - ICON / 2.0, ICON, ICON)), 0.95);
        }
    })?;
    Ok(missing)
}

/// What the panel is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Close,
    App(usize),
    Page(&'static str),
    Copy(String),
    Leave(Leave),
    /// The menu of an app, at this place on the screen.
    Menu(usize, i32, i32),
}

pub struct Launcher {
    pub window: HWND,
    pub state: State,
    surface: Surface,
    scene: Scene,
    s: f32,
    at: POINT,
    show: Spring,
    pub closing: bool,
    /// What was in front.
    before: HWND,
    dirty: bool,
    pressed: Option<(Option<Spot>, i32, i32)>,
    /// The first half of a character that comes in two.
    half: Option<u16>,
}

/// Where the panel goes, on the screen.
#[derive(Clone, Copy)]
pub struct Place {
    /// Middle of the dock and of the moon, and the top of the dock.
    pub x: i32,
    pub moon: i32,
    pub bottom: i32,
    pub work: RECT,
    pub s: f32,
}

impl Place {
    /// The window, and the height of the panel in units.
    pub fn window(&self) -> (RECT, f32) {
        let room = (self.bottom - self.work.top) as f32 / self.s - MARGIN - TAIL;
        let height = HEIGHT.min(room).max(260.0);
        let (w, h) = outside(height);
        let (w, h) = ((w * self.s).ceil() as i32, (h * self.s).ceil() as i32);
        let left = (self.x - w / 2).min(self.work.right - w).max(self.work.left);
        (RECT { left, right: left + w, top: self.bottom - h, bottom: self.bottom }, height)
    }

    fn tail(&self, left: i32) -> f32 {
        // Not where the corner is round.
        ((self.moon - left) as f32 / self.s - MARGIN).clamp(34.0, WIDTH - 34.0)
    }
}

impl Launcher {
    pub fn new(gfx: &Gfx, (class, instance): (PCWSTR, HINSTANCE), place: &Place, behind: Result<Backdrop>, theme: &Theme) -> Result<Self> {
        let (r, height) = place.window();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let scene = behind.and_then(|b| gfx.scene(&b.sharp, &b.soft)).or_else(|_| {
            let t = theme.tint;
            let plain = Image { width: 1, height: 1, pixels: [t[2], t[1], t[0], 1.0].map(|c| (c * 255.0) as u8).to_vec() };
            gfx.scene(&plain, &plain)
        })?;
        unsafe {
            let before = GetForegroundWindow();
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
            let window = CreateWindowExW(ex, class, w!("LwkDock launcher"), WS_POPUP, r.left, r.top, w, h, None, None, Some(instance), None)?;
            let surface = match Surface::window(gfx, window, w as u32, h as u32) {
                Ok(s) => s,
                Err(e) => {
                    let _ = DestroyWindow(window);
                    return Err(e);
                }
            };
            let mut show = Spring::new(0.0, 24.0, 0.9);
            show.to = 1.0;
            Ok(Self {
                window,
                state: State::new(height, place.tail(r.left)),
                surface,
                scene,
                s: place.s,
                at: POINT { x: r.left, y: r.top },
                show,
                closing: false,
                before,
                dirty: true,
                pressed: None,
                half: None,
            })
        }
    }

    /// The moon moved, as another app came into the dock.
    pub fn point_at(&mut self, place: &Place) {
        let tail = place.tail(self.at.x);
        if (tail - self.state.tail).abs() > 0.2 {
            self.state.tail = tail;
            self.dirty = true;
        }
    }

    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    pub fn busy(&self) -> bool {
        self.dirty || self.show.moving() || self.state.scroll.moving()
    }

    /// It has faded out and can go.
    pub fn gone(&self) -> bool {
        self.closing && !self.show.moving()
    }

    /// Fades out. `back`: brings back what was in front before.
    pub fn close(&mut self, back: bool) {
        if std::mem::replace(&mut self.closing, true) {
            return;
        }
        self.show.to = 0.0;
        if back {
            unsafe {
                let _ = SetForegroundWindow(self.before);
            }
        }
    }

    pub fn draw(&mut self, gfx: &Gfx, theme: (&Theme, f32), shelf: &Shelf, dt: f32) -> Result<Vec<String>> {
        let first = self.show.x == 0.0 && !self.closing;
        self.show.step(dt, 0.004);
        let mut missing = Vec::new();
        if self.dirty || self.state.scroll.moving() {
            self.dirty = false;
            self.state.scroll.step(dt, 0.2);
            missing = paint(gfx, &self.surface, self.s, &self.scene, theme, &self.state, shelf)?;
            self.surface.present()?;
        }
        // Grows out of the tip that points at the moon.
        let a = self.show.x;
        let from = ((self.state.tail + MARGIN) * self.s, self.surface.height as f32);
        self.surface.pose(gfx, 0.86 + 0.14 * a, from, a.clamp(0.0, 1.0))?;
        if first {
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOW);
                let _ = SetForegroundWindow(self.window);
            }
        }
        Ok(missing)
    }

    /// From the screen to units in the panel.
    fn inside(&self, x: i32, y: i32) -> (f32, f32) {
        ((x - self.at.x) as f32 / self.s - MARGIN, (y - self.at.y) as f32 / self.s - MARGIN)
    }

    /// The app that is being carried.
    pub fn carried(&self) -> Option<usize> {
        self.state.drag.map(|d| d.0)
    }

    /// Puts down what the cursor carries.
    pub fn let_go(&mut self) {
        (self.state.drag, self.pressed) = (None, None);
        self.dirty = true;
    }

    fn act(&self, spot: Spot) -> Act {
        match spot {
            Spot::Button(i) => Act::Leave(BUTTONS[i].0),
            Spot::Cell(i) => self.state.cells.get(i).map_or(Act::Nothing, |c| Act::App(c.entry)),
            Spot::Row(i) => match self.state.hits.get(i) {
                Some(Hit::App(e)) => Act::App(*e),
                Some(Hit::Page(p)) => Act::Page(p.open),
                Some(Hit::Sum(v)) => Act::Copy(v.clone()),
                None => Act::Nothing,
            },
            Spot::Clear => Act::Nothing,
        }
    }

    /// The mouse, at a place on the screen.
    pub fn mouse(&mut self, msg: u32, (px, py): (i32, i32), shelf: &Shelf) -> Act {
        let (x, y) = self.inside(px, py);
        let under = self.state.under(x, y);
        match msg {
            WM_MOUSEMOVE => {
                if self.state.hover != under {
                    self.state.hover = under;
                    self.dirty = true;
                }
                if let Some((Some(spot), fx, fy)) = self.pressed
                    && self.state.drag.is_none()
                    && ((px - fx).abs().max((py - fy).abs()) as f32) > 6.0 * self.s
                    && let Some(e) = self.state.entry(spot)
                {
                    self.state.drag = Some((e, x, y));
                }
                if let Some(d) = &mut self.state.drag {
                    (d.1, d.2) = (x, y);
                    self.dirty = true;
                }
            }
            WM_LBUTTONDOWN => self.pressed = Some((under, px, py)),
            WM_LBUTTONUP => {
                let (pressed, drag) = (self.pressed.take(), self.state.drag.take());
                self.dirty = true;
                if drag.is_some() {
                    return Act::Nothing;
                }
                if !Rect::new(0.0, 0.0, WIDTH, self.state.height).has(x, y) {
                    return Act::Close;
                }
                match under.filter(|_| pressed.is_some_and(|p| p.0 == under)) {
                    Some(Spot::Clear) => self.ask(String::new(), shelf),
                    Some(spot) => return self.act(spot),
                    None => {}
                }
            }
            WM_RBUTTONUP => {
                if let Some(e) = under.and_then(|u| self.state.entry(u)) {
                    return Act::Menu(e, px, py);
                }
            }
            WM_MOUSELEAVE => {
                self.dirty |= self.state.hover.is_some();
                self.state.hover = None;
            }
            _ => {}
        }
        Act::Nothing
    }

    pub fn wheel(&mut self, turned: f32) {
        if !self.state.searching() {
            self.state.scroll_to(self.state.scroll.to - turned * CELL.1);
            self.state.hover = None;
        }
    }

    pub fn ask(&mut self, query: String, shelf: &Shelf) {
        self.state.ask(query, shelf);
        self.dirty = true;
    }

    pub fn key(&mut self, key: VIRTUAL_KEY, shelf: &Shelf) -> Act {
        let page = self.state.room() - LABEL;
        match key {
            VK_ESCAPE if self.state.query.is_empty() => return Act::Close,
            VK_ESCAPE => self.ask(String::new(), shelf),
            VK_RETURN => {
                let Some(i) = self.state.chosen else { return Act::Nothing };
                return self.act(if self.state.searching() { Spot::Row(i) } else { Spot::Cell(i) });
            }
            VK_LEFT => self.state.step(-1, 0),
            VK_RIGHT => self.state.step(1, 0),
            VK_UP => self.state.step(0, -1),
            VK_DOWN => self.state.step(0, 1),
            VK_PRIOR => self.state.scroll_to(self.state.scroll.to - page),
            VK_NEXT => self.state.scroll_to(self.state.scroll.to + page),
            VK_HOME => self.state.scroll_to(0.0),
            VK_END => self.state.scroll_to(f32::MAX),
            _ => return Act::Nothing,
        }
        self.dirty = true;
        Act::Nothing
    }

    /// Something was typed. `paste` fetches text from the clipboard.
    pub fn typed(&mut self, unit: u16, shelf: &Shelf, paste: impl FnOnce() -> Option<String>) {
        let mut query = self.state.query.clone();
        match unit {
            0x08 => drop(query.pop()),
            // Ctrl and Backspace: the last word.
            0x7F => {
                let kept = query.trim_end();
                query.truncate(kept.rfind(' ').map_or(0, |i| i + 1));
            }
            // Ctrl and V.
            0x16 => query.extend(paste().iter().flat_map(|t| t.lines().next()).flat_map(str::chars).filter(|c| !c.is_control())),
            0..0x20 => return,
            _ => {
                let units = self.half.take().into_iter().chain([unit]);
                match String::from_utf16(&units.collect::<Vec<_>>()) {
                    Ok(t) => query += &t,
                    Err(_) => return self.half = Some(unit),
                }
            }
        }
        if let Some((end, _)) = query.char_indices().nth(120) {
            query.truncate(end);
        }
        if query != self.state.query {
            self.ask(query, shelf);
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tops: usize, all: usize) -> State {
        let mut s = State::new(HEIGHT, 50.0);
        let (tops, all): (Vec<usize>, Vec<usize>) = ((0..tops).collect(), (0..all).collect());
        (s.cells, s.headings, s.length) = grid(&tops, &all);
        s.tops = tops.len();
        s
    }

    #[test]
    fn apps_lie_next_to_each_other_and_can_be_pointed_at() {
        let s = state(6, 40);
        assert_eq!(s.cells.len(), 46);
        for (i, a) in s.cells.iter().enumerate() {
            assert!(a.at.x >= PAD - 0.01 && a.at.right() <= WIDTH - PAD + 0.01 && a.at.bottom() <= s.length + 0.01);
            assert!(s.cells[..i].iter().all(|b| b.at.right() <= a.at.x + 0.01 || b.at.bottom() <= a.at.y + 0.01), "{i}");
        }
        assert_eq!(s.under(PAD + 5.0, TOP + LABEL + 5.0), Some(Spot::Cell(0)));
        // Below the edge of what scrolls there are only the buttons.
        assert_eq!(s.under(PAD + 5.0, HEIGHT - FOOT + 5.0), None);
        assert_eq!(s.under(WIDTH - PAD - 5.0, HEIGHT - FOOT + 15.0), Some(Spot::Button(3)));
    }

    #[test]
    fn arrows_move_the_choice_and_scroll() {
        let mut s = state(3, 40);
        s.step(0, 1);
        assert_eq!(s.chosen, Some(0));
        s.step(1, 0);
        s.step(1, 0);
        s.step(0, 1);
        assert_eq!(s.chosen, Some(5));
        // Up again, into the shorter row.
        s.step(3, 0);
        s.step(0, -1);
        assert_eq!(s.chosen, Some(2));
        (0..20).for_each(|_| s.step(0, 1));
        let at = s.cells[s.chosen.unwrap()].at;
        assert_eq!(at.y, s.cells.last().unwrap().at.y);
        assert!(at.bottom() <= s.scroll.to + s.room() + 0.01);
        (0..60).for_each(|_| s.step(-1, 0));
        assert_eq!((s.chosen, s.scroll.to), (Some(0), 0.0));
    }

    #[test]
    fn nothing_to_choose_from() {
        let mut s = state(0, 0);
        s.step(0, 1);
        assert_eq!(s.chosen, None);
        s.query = "zzz".into();
        s.step(0, 1);
        assert_eq!(s.chosen, None);
        s.scroll_to(500.0);
        assert_eq!(s.scroll.to, 0.0);
    }

    #[test]
    fn it_stays_on_the_screen() {
        let work = RECT { left: 0, top: 28, right: 1366, bottom: 768 };
        let (r, h) = Place { x: 683, moon: 420, bottom: 718, work, s: 1.0 }.window();
        assert_eq!((r.bottom, h), (718, HEIGHT));
        let (r, h) = Place { x: 683, moon: 420, bottom: 500, work, s: 1.0 }.window();
        assert!(r.top >= 28 && h < HEIGHT);
        let (r, _) = Place { x: 100, moon: 20, bottom: 718, work, s: 1.0 }.window();
        assert_eq!(r.left, 0);
    }
}
