//! The launcher: a panel of glass that grows out of the dock above the moon,
//! with a search field, all installed apps, folders and files, and the buttons
//! to leave.

use crate::files::{self, Item};
use crate::find::{self, Entry, Hit, Used};
use crate::gfx::*;
use crate::motion::Spring;
use crate::picture::{Backdrop, Image};
use crate::theme::{Theme, fade};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// In units of 1/96 inch, from the corner of the panel.
const WIDTH: f32 = 600.0;
pub const HEIGHT: f32 = 576.0;
const PAD: f32 = 18.0;
/// Around the panel, for its shadow.
const MARGIN: f32 = 22.0;
/// The tip that points at the moon.
const TAIL: f32 = 10.0;
const FIELD: Rect = Rect::new(PAD, 16.0, WIDTH - 2.0 * PAD, 40.0);
/// What was found begins here, and ends above the buttons.
const TOP: f32 = 66.0;
/// "Apps" and "Files".
const TABS: Rect = Rect::new(PAD, 65.0, 84.0, 27.0);
/// The pages begin here.
const PAGE: f32 = 100.0;
const FOOT: f32 = 46.0;
const COLUMNS: usize = 6;
const CELL: (f32, f32) = ((WIDTH - 2.0 * PAD) / COLUMNS as f32, 88.0);
pub const ICON: f32 = 48.0;
const LABEL: f32 = 28.0;
const ROW: f32 = 44.0;
/// On the page with files: right of the places, and the height of a line.
const SIDE: f32 = 160.0;
const LINE: f32 = 32.0;
const HEAD: f32 = 36.0;
/// So many apps and settings at most, to leave room for files.
const MOST_APPS: usize = 5;

/// How long the cursor can be somewhere else before the launcher goes away.
pub const PATIENCE: Duration = Duration::from_millis(1000);
/// The same when it opens and the cursor still has to come to it.
pub const FIRST_PATIENCE: Duration = Duration::from_millis(3000);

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
    pub places: Vec<files::Place>,
    /// What was opened lately, as of the last look.
    pub recent: Vec<Item>,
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
    /// The scroll bar.
    Bar,
    Tab(usize),
    Place(usize),
    /// A line on the page with files.
    File(usize),
    /// To the folder around this one.
    Up,
    /// Opens the folder in a window of its own.
    Window,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Page {
    #[default]
    Apps,
    Files,
}

/// What the cursor can carry.
#[derive(Clone, Debug, PartialEq)]
pub enum Load {
    App(usize),
    File(Item),
}

/// An icon that is still missing: what it is known by, and where it comes from.
pub type Missing = (String, String);

/// What the panel shows.
pub struct State {
    pub query: String,
    hits: Vec<Hit>,
    cells: Vec<Cell>,
    headings: [f32; 2],
    tops: usize,
    /// How many places there are.
    places: usize,
    apps_length: f32,
    height: f32,
    /// The entry that Enter opens.
    chosen: Option<usize>,
    pub hover: Option<Spot>,
    scroll: Spring,
    /// Where the moon is, in units.
    tail: f32,
    drag: Option<(Load, f32, f32)>,
    /// The scroll bar is held, this far below its upper end.
    grip: Option<f32>,
    pub page: Page,
    /// The folder on the page with files. None: what was opened lately.
    pub folder: Option<String>,
    items: Vec<Item>,
    /// The folder has been read.
    there: bool,
    /// Files for the query, or for the one before it.
    found: Vec<Item>,
    /// The index is still being asked.
    pub seeking: bool,
}

impl State {
    pub fn new(height: f32, tail: f32) -> Self {
        Self {
            query: String::new(),
            hits: Vec::new(),
            cells: Vec::new(),
            headings: [0.0; 2],
            tops: 0,
            places: 0,
            apps_length: 0.0,
            height,
            chosen: None,
            hover: None,
            scroll: Spring::new(0.0, 24.0, 1.0),
            tail,
            drag: None,
            grip: None,
            page: Page::Apps,
            folder: None,
            items: Vec::new(),
            there: false,
            found: Vec::new(),
            seeking: false,
        }
    }

    /// Where the part begins that scrolls.
    fn top(&self) -> f32 {
        match self.page {
            _ if self.searching() => TOP,
            Page::Apps => PAGE,
            Page::Files => PAGE + HEAD,
        }
    }

    fn room(&self) -> f32 {
        self.height - FOOT - self.top()
    }

    /// Of all that scrolls.
    fn length(&self) -> f32 {
        match self.page {
            _ if self.searching() => 0.0,
            Page::Apps => self.apps_length,
            Page::Files => self.items.len() as f32 * LINE,
        }
    }

    pub fn turn_to(&mut self, page: Page) {
        self.page = page;
        (self.hover, self.chosen) = (None, None);
        self.scroll.jump(0.0);
    }

    /// Another folder. It is still being read, but what was in the first one
    /// the last time is known.
    pub fn go(&mut self, folder: Option<String>, shelf: &Shelf) {
        self.turn_to(Page::Files);
        self.items = if folder.is_none() { shelf.recent.clone() } else { Vec::new() };
        (self.folder, self.there) = (folder, false);
    }

    /// A folder has been read.
    pub fn fill_folder(&mut self, folder: &Option<String>, items: &[Item]) {
        if *folder == self.folder {
            (self.items, self.there) = (items.to_vec(), true);
        }
    }

    /// The index has answered.
    pub fn take_found(&mut self, query: &str, found: &[Item], shelf: &Shelf) {
        if query == self.query {
            (self.found, self.seeking) = (found.to_vec(), false);
            let chosen = self.chosen;
            self.look(shelf);
            self.chosen = chosen.or(self.chosen);
        }
    }

    fn above(&self) -> Option<String> {
        let up = std::path::Path::new(self.folder.as_ref()?).parent()?;
        Some(up.to_string_lossy().into_owned())
    }

    /// For a new list of apps. `names` are the apps in the dock.
    pub fn fill(&mut self, shelf: &Shelf, names: &[String]) {
        let tops = find::favourites(&shelf.list, &shelf.used, names, COLUMNS);
        let all: Vec<usize> = (0..shelf.list.len()).filter(|i| !shelf.list[*i].dull).collect();
        (self.cells, self.headings, self.apps_length) = grid(&tops, &all);
        self.tops = tops.len();
        self.places = shelf.places.len();
        (self.hover, self.drag, self.chosen) = (None, None, None);
        self.look(shelf);
        self.scroll_to(self.scroll.to);
    }

    fn look(&mut self, shelf: &Shelf) {
        let rows = ((self.height - FOOT - TOP) / ROW) as usize;
        self.hits = find::search(&shelf.list, &shelf.used, &self.query, MOST_APPS.min(rows));
        // Those of the query before still show if they fit, until there are new
        // ones.
        let query = self.query.to_lowercase();
        let fits = |i: &&Item| query.split_whitespace().all(|w| i.name.to_lowercase().contains(w)) || !self.seeking;
        let files = self.found.iter().filter(fits).take(rows - self.hits.len()).cloned().map(Hit::File);
        self.hits.extend(files);
        self.chosen = (!self.hits.is_empty()).then_some(0);
    }

    pub fn ask(&mut self, query: String, shelf: &Shelf) {
        self.query = query;
        self.seeking = self.query.trim().chars().count() > 1;
        if !self.seeking {
            self.found.clear();
        }
        self.hover = None;
        self.scroll.jump(0.0);
        self.look(shelf);
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn scroll_to(&mut self, y: f32) {
        self.scroll.to = y.min(self.length() - self.room()).max(0.0);
    }

    /// The scroll bar, if there is more than fits.
    fn thumb(&self) -> Option<Rect> {
        let (room, most) = (self.room() - 8.0, self.length() - self.room());
        if most <= 0.0 {
            return None;
        }
        let high = (room * self.room() / self.length()).max(36.0);
        let y = self.top() + 4.0 + (room - high) * (self.scroll.x / most).clamp(0.0, 1.0);
        Some(Rect::new(WIDTH - 11.0, y, 6.0, high))
    }

    /// Takes hold of the scroll bar. Next to it, it jumps to the cursor.
    fn take_bar(&mut self, y: f32) {
        if let Some(t) = self.thumb() {
            self.grip = Some(if y >= t.y && y < t.bottom() { y - t.y } else { t.h / 2.0 });
            self.pull_bar(y);
        }
    }

    fn pull_bar(&mut self, y: f32) {
        let (Some(grip), Some(t)) = (self.grip, self.thumb()) else { return };
        let way = (y - grip - self.top() - 4.0) / (self.room() - 8.0 - t.h);
        self.scroll_to(way * (self.length() - self.room()));
        self.scroll.jump(self.scroll.to);
    }

    fn row(i: usize) -> Rect {
        Rect::new(PAD, TOP + i as f32 * ROW, WIDTH - 2.0 * PAD, ROW)
    }

    fn button(&self, i: usize) -> Rect {
        let from_right = (BUTTONS.len() - i) as f32;
        Rect::new(WIDTH - PAD + 4.0 - from_right * 38.0, self.height - FOOT + 6.0, 34.0, 34.0)
    }

    fn tab(i: usize) -> Rect {
        Rect { x: TABS.x + i as f32 * (TABS.w + 6.0), ..TABS }
    }

    fn place(i: usize) -> Rect {
        Rect::new(PAD, PAGE + 2.0 + i as f32 * 33.0, SIDE - PAD - 10.0, 31.0)
    }

    /// Line `i` of the files, where it is now.
    fn line(&self, i: usize) -> Rect {
        Rect::new(SIDE, self.top() + i as f32 * LINE - self.scroll.x, WIDTH - PAD - 2.0 - SIDE, LINE)
    }

    fn up() -> Rect {
        Rect::new(SIDE, PAGE + 2.0, 30.0, 30.0)
    }

    fn window() -> Rect {
        Rect::new(WIDTH - PAD - 32.0, PAGE + 2.0, 30.0, 30.0)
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
        if !self.searching() {
            if let Some(i) = (0..2).find(|i| Self::tab(*i).has(x, y)) {
                return Some(Spot::Tab(i));
            }
            if self.page == Page::Files {
                if Self::up().has(x, y) && self.above().is_some() {
                    return Some(Spot::Up);
                }
                if Self::window().has(x, y) && self.folder.is_some() {
                    return Some(Spot::Window);
                }
                if x < SIDE && y < self.height - FOOT {
                    return (0..self.places).find(|i| Self::place(*i).has(x, y)).map(Spot::Place);
                }
            }
        }
        if y < self.top() || y >= self.height - FOOT {
            return None;
        }
        if (WIDTH - PAD..WIDTH).contains(&x) && self.thumb().is_some() {
            return Some(Spot::Bar);
        }
        if self.searching() {
            return (0..self.hits.len()).find(|i| Self::row(*i).has(x, y)).map(Spot::Row);
        }
        if self.page == Page::Files {
            let i = ((y - self.top() + self.scroll.x) / LINE) as usize;
            return (i < self.items.len() && x < WIDTH - PAD).then_some(Spot::File(i));
        }
        self.cells.iter().position(|c| c.at.has(x, y - self.top() + self.scroll.x)).map(Spot::Cell)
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

    /// The file or folder at a place.
    fn item(&self, spot: Spot) -> Option<&Item> {
        match spot {
            Spot::File(i) => self.items.get(i),
            Spot::Row(i) => match self.hits.get(i) {
                Some(Hit::File(f)) => Some(f),
                _ => None,
            },
            _ => None,
        }
    }

    fn load(&self, spot: Spot) -> Option<Load> {
        self.entry(spot).map(Load::App).or_else(|| self.item(spot).cloned().map(Load::File))
    }

    /// Moves the choice: `x` places on, or `y` rows down.
    fn step(&mut self, x: i32, y: i32) {
        if self.searching() {
            let last = self.hits.len().saturating_sub(1) as i32;
            self.chosen = (!self.hits.is_empty()).then(|| (self.chosen.unwrap_or(0) as i32 + x + y).clamp(0, last) as usize);
            return;
        }
        if self.page == Page::Files {
            let last = self.items.len().saturating_sub(1) as i32;
            let first = (self.scroll.to / LINE).ceil() as i32;
            let next = self.chosen.map_or(first, |i| i as i32 + y).clamp(0, last);
            self.chosen = (!self.items.is_empty()).then_some(next as usize);
            let top = next as f32 * LINE;
            if top < self.scroll.to {
                self.scroll_to(top);
            } else if top + LINE > self.scroll.to + self.room() {
                self.scroll_to(top + LINE - self.room());
            }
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
pub fn paint(gfx: &Gfx, to: &Surface, s: f32, scene: &Scene, (theme, glass): (&Theme, f32), state: &State, shelf: &Shelf) -> Result<Vec<Missing>> {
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
        let mut picture = |(key, from): Missing, r: Rect, opacity: f32| match shelf.icons.get(&key) {
            Some(Some(b)) => c.image(b, r, opacity),
            Some(None) => c.fill(r.grow(-r.w * 0.08), r.w * 0.2, fade(faint, opacity)),
            None => {
                missing.push((key, from));
                c.fill(r.grow(-r.w * 0.08), r.w * 0.2, fade(faint, opacity));
            }
        };
        let of_app = |e: &Entry| (e.id.clone(), e.path());
        let of_file = |i: &Item| (i.icon(), files::icon_source(i));

        // The search field.
        let field = px(FIELD);
        c.fill(field, 11.0 * s, fade(theme.page, if theme.dark { 0.75 } else { 0.70 }));
        c.outline(field, 11.0 * s, line, fade(theme.accent, 0.9));
        c.symbol("\u{E721}", px(Rect::new(FIELD.x + 4.0, FIELD.y, 36.0, FIELD.h)), 15.0 * s, theme.accent);
        let inner = px(Rect::new(FIELD.x + 42.0, FIELD.y - 0.5, FIELD.w - 84.0, FIELD.h));
        let size = 15.0 * s;
        if state.query.is_empty() {
            let hint = Rect::new(inner.x + 6.0 * s, inner.y, inner.w - 6.0 * s, inner.h);
            c.text("Search apps, files and settings", hint, size, false, Align::Left, dim);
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
        let top = state.top();
        let view = px(Rect::new(0.0, top, WIDTH, state.room()));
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
                        picture(of_app(&shelf.list[*e]), place, 1.0);
                        (shelf.list[*e].name.as_str(), "App".to_string())
                    }
                    Hit::Page(p) => {
                        c.symbol("\u{E713}", place, 20.0 * s, theme.accent);
                        (p.name, "Windows settings".into())
                    }
                    Hit::Sum(v) => {
                        c.symbol("\u{E8EF}", place, 20.0 * s, theme.accent);
                        (v.as_str(), "Enter copies it".into())
                    }
                    Hit::File(f) => {
                        picture(of_file(f), place, 1.0);
                        (f.name.as_str(), format!("in {}", f.parent()))
                    }
                };
                let bold = matches!(hit, Hit::Sum(_));
                c.text(name, px(Rect::new(r.x + 52.0, r.y, r.w - 200.0, r.h)), 14.0 * s, bold, Align::Left, text);
                c.text(&kind, px(Rect::new(r.right() - 142.0, r.y, 130.0, r.h)), 12.0 * s, false, Align::Right, dim);
            }
            if state.hits.is_empty() {
                let words = if state.seeking { "Looking..." } else { "Nothing found" };
                c.text(words, px(Rect::new(0.0, TOP + 40.0, WIDTH, 40.0)), 14.0 * s, false, Align::Center, dim);
            }
        } else if state.page == Page::Files {
            for (i, p) in shelf.places.iter().enumerate() {
                let r = State::place(i);
                if r.bottom() > state.height - FOOT {
                    break;
                }
                let here = p.path == state.folder;
                if here || state.hover == Some(Spot::Place(i)) {
                    c.fill(px(r), 8.0 * s, if here { fade(theme.accent, 0.26) } else { faint });
                }
                c.symbol(p.symbol, px(Rect::new(r.x + 4.0, r.y, 28.0, r.h)), 14.0 * s, theme.accent);
                c.text(p.name, px(Rect::new(r.x + 36.0, r.y, r.w - 38.0, r.h)), 12.5 * s, false, Align::Left, text);
            }
            let button = |spot, r: Rect, symbol, on: bool| {
                if on && state.hover == Some(spot) {
                    c.fill(px(r), 8.0 * s, faint);
                }
                c.symbol(symbol, px(r), 13.0 * s, if on { text } else { fade(text, 0.25) });
            };
            button(Spot::Up, State::up(), "\u{E74A}", state.above().is_some());
            button(Spot::Window, State::window(), "\u{E8A7}", state.folder.is_some());
            let known = shelf.places.iter().find(|p| p.path == state.folder).map(|p| p.name.to_string());
            let path = state.folder.as_deref().map(std::path::Path::new);
            let name = known.or_else(|| Some(path?.file_name().map_or(path?.as_os_str(), |n| n).to_string_lossy().into_owned()));
            let head = px(Rect::new(SIDE + 36.0, PAGE + 2.0, WIDTH - SIDE - 110.0, 30.0));
            c.text(&name.unwrap_or_default(), head, 14.0 * s, true, Align::Left, text);
            if state.items.is_empty() {
                let words = if state.there { "Nothing in here" } else { "Opening..." };
                c.text(words, px(Rect::new(SIDE, top + 30.0, WIDTH - SIDE - PAD, 40.0)), 13.0 * s, false, Align::Center, dim);
            }
            c.clip(view, || {
                for (i, f) in state.items.iter().enumerate() {
                    let r = state.line(i);
                    if r.bottom() < top || r.y > state.height - FOOT {
                        continue;
                    }
                    if let Some(color) = marked(Spot::File(i), i) {
                        c.fill(px(r), 7.0 * s, color);
                    }
                    picture(of_file(f), px(Rect::new(r.x + 6.0, r.y + 5.0, 22.0, 22.0)), 1.0);
                    c.text(&f.name, px(Rect::new(r.x + 38.0, r.y, r.w - 150.0, r.h)), 12.5 * s, false, Align::Left, text);
                    let when = f.when.map(files::ago).unwrap_or_default();
                    c.text(&when, px(Rect::new(r.right() - 108.0, r.y, 100.0, r.h)), 11.5 * s, false, Align::Right, dim);
                }
            });
        } else if state.cells.is_empty() {
            let words = if shelf.read.is_some() { "No apps found" } else { "Looking for your apps..." };
            c.text(words, px(Rect::new(0.0, top + 40.0, WIDTH, 40.0)), 14.0 * s, false, Align::Center, dim);
        } else {
            c.clip(view, || {
                let down = top - state.scroll.x;
                let headings = [("Favourites", state.tops > 0), ("All apps", true)];
                for ((name, there), y) in headings.into_iter().zip(state.headings) {
                    if there {
                        c.text(name, px(Rect::new(PAD + 8.0, y + down, 300.0, LABEL)), 12.5 * s, true, Align::Left, theme.accent);
                    }
                }
                for (i, cell) in state.cells.iter().enumerate() {
                    let r = Rect { y: cell.at.y + down, ..cell.at };
                    if r.bottom() < top || r.y > state.height - FOOT {
                        continue;
                    }
                    if let Some(color) = marked(Spot::Cell(i), i) {
                        c.fill(px(r.grow(-2.0)), 12.0 * s, color);
                    }
                    let entry = &shelf.list[cell.entry];
                    let carried = state.drag.as_ref().is_some_and(|d| d.0 == Load::App(cell.entry));
                    picture(of_app(entry), px(Rect::new(r.cx() - ICON / 2.0, r.y + 9.0, ICON, ICON)), if carried { 0.35 } else { 1.0 });
                    c.text(&entry.name, px(Rect::new(r.x + 5.0, r.y + 60.0, r.w - 10.0, 20.0)), 11.5 * s, false, Align::Center, text);
                }
            });
        }
        if let Some(t) = state.thumb() {
            // Wider under the cursor, which shows that it can be held.
            let on = state.grip.is_some() || state.hover == Some(Spot::Bar);
            let t = px(if on { Rect::new(t.x - 1.5, t.y, t.w + 3.0, t.h) } else { t });
            c.fill(t, t.w / 2.0, fade(theme.accent, if on { 0.95 } else { 0.55 }));
        }
        if !state.searching() {
            for (i, name) in ["Apps", "Files"].into_iter().enumerate() {
                let (r, on) = (px(State::tab(i)), (state.page == Page::Files) == (i == 1));
                let color = if on { theme.accent } else { fade(text, if state.hover == Some(Spot::Tab(i)) { 0.16 } else { 0.08 }) };
                c.fill(r, 9.0 * s, color);
                c.text(name, r, 12.5 * s, on, Align::Center, if on { theme.on_accent } else { text });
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
            Some(spot) if state.item(spot).is_some() => {
                let f = state.item(spot).unwrap();
                if f.folder || f.size == 0 { f.name.clone() } else { format!("{}   {}", f.name, files::size(f.size)) }
            }
            Some(Spot::Up) => "To the folder around it".into(),
            Some(Spot::Window) => "Open it in a window".into(),
            _ if state.searching() && state.seeking => "Looking for files...".into(),
            _ if state.page == Page::Files && !state.searching() => match state.items.len() {
                0 => String::new(),
                1 => "1 item".into(),
                n => format!("{n} items"),
            },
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

        if let Some((load, x, y)) = &state.drag {
            let from = match load {
                Load::App(e) => of_app(&shelf.list[*e]),
                Load::File(f) => of_file(f),
            };
            picture(from, px(Rect::new(x - ICON / 2.0, y - ICON / 2.0, ICON, ICON)), 0.95);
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
    File(Item),
    /// Shows a folder in the launcher.
    Go(Option<String>),
    /// Opens a folder in a window.
    Window(String),
    FileMenu(Item, i32, i32),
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
    /// When it goes, unless the cursor comes back.
    pub until: Option<Instant>,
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
                until: None,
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

    pub fn draw(&mut self, gfx: &Gfx, theme: (&Theme, f32), shelf: &Shelf, dt: f32) -> Result<Vec<Missing>> {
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

    /// What is being carried, and whether it has left the panel.
    pub fn carried(&self) -> Option<(Load, bool)> {
        let (load, x, y) = self.state.drag.as_ref()?;
        Some((load.clone(), !Rect::new(0.0, 0.0, WIDTH, self.state.height).has(*x, *y)))
    }

    /// Puts down what the cursor carries.
    pub fn let_go(&mut self) {
        (self.state.drag, self.state.grip, self.pressed) = (None, None, None);
        self.dirty = true;
    }

    /// Changes to the other page. The first time there is no folder yet.
    fn turn(&mut self, page: Page) -> Act {
        self.dirty = true;
        self.state.turn_to(page);
        if page == Page::Files && !self.state.there { Act::Go(self.state.folder.clone()) } else { Act::Nothing }
    }

    fn act(&self, spot: Spot, shelf: &Shelf) -> Act {
        match spot {
            Spot::Button(i) => Act::Leave(BUTTONS[i].0),
            Spot::Cell(i) => self.state.cells.get(i).map_or(Act::Nothing, |c| Act::App(c.entry)),
            Spot::Row(i) => match self.state.hits.get(i) {
                Some(Hit::App(e)) => Act::App(*e),
                Some(Hit::Page(p)) => Act::Page(p.open),
                Some(Hit::Sum(v)) => Act::Copy(v.clone()),
                Some(Hit::File(f)) => Act::File(f.clone()),
                None => Act::Nothing,
            },
            Spot::File(i) => match self.state.items.get(i) {
                Some(f) if f.folder => Act::Go(Some(f.path.clone())),
                Some(f) => Act::File(f.clone()),
                None => Act::Nothing,
            },
            Spot::Place(i) => shelf.places.get(i).map_or(Act::Nothing, |p| Act::Go(p.path.clone())),
            Spot::Up => self.state.above().map_or(Act::Nothing, |p| Act::Go(Some(p))),
            Spot::Window => self.state.folder.clone().map_or(Act::Nothing, Act::Window),
            Spot::Clear | Spot::Bar | Spot::Tab(_) => Act::Nothing,
        }
    }

    /// The mouse, at a place on the screen.
    pub fn mouse(&mut self, msg: u32, (px, py): (i32, i32), shelf: &Shelf) -> Act {
        let (x, y) = self.inside(px, py);
        let under = self.state.under(x, y);
        match msg {
            WM_MOUSEMOVE if self.state.grip.is_some() => {
                self.state.pull_bar(y);
                self.dirty = true;
            }
            WM_MOUSEMOVE => {
                if self.state.hover != under {
                    self.state.hover = under;
                    self.dirty = true;
                }
                if let Some((Some(spot), fx, fy)) = self.pressed
                    && self.state.drag.is_none()
                    && ((px - fx).abs().max((py - fy).abs()) as f32) > 6.0 * self.s
                    && let Some(load) = self.state.load(spot)
                {
                    self.state.drag = Some((load, x, y));
                }
                if let Some(d) = &mut self.state.drag {
                    (d.1, d.2) = (x, y);
                    self.dirty = true;
                }
            }
            WM_LBUTTONDOWN if under == Some(Spot::Bar) => {
                self.state.take_bar(y);
                self.dirty = true;
            }
            WM_LBUTTONDOWN => self.pressed = Some((under, px, py)),
            WM_LBUTTONUP if self.state.grip.take().is_some() => self.dirty = true,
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
                    Some(Spot::Tab(i)) => return self.turn(if i == 0 { Page::Apps } else { Page::Files }),
                    Some(spot) => return self.act(spot, shelf),
                    None => {}
                }
            }
            WM_RBUTTONUP => {
                if let Some(e) = under.and_then(|u| self.state.entry(u)) {
                    return Act::Menu(e, px, py);
                }
                if let Some(f) = under.and_then(|u| self.state.item(u)) {
                    return Act::FileMenu(f.clone(), px, py);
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
            self.state.scroll_to(self.state.scroll.to - turned * if self.state.page == Page::Apps { CELL.1 } else { 3.0 * LINE });
            self.state.hover = None;
        }
    }

    pub fn ask(&mut self, query: String, shelf: &Shelf) {
        self.state.ask(query, shelf);
        self.dirty = true;
    }

    pub fn key(&mut self, key: VIRTUAL_KEY, shelf: &Shelf) -> Act {
        let page = self.state.room() - LABEL;
        let files = self.state.page == Page::Files && !self.state.searching();
        match key {
            VK_ESCAPE if self.state.query.is_empty() => return Act::Close,
            VK_ESCAPE => self.ask(String::new(), shelf),
            VK_RETURN => {
                let Some(i) = self.state.chosen else { return Act::Nothing };
                let spot = if files { Spot::File(i) } else { Spot::Cell(i) };
                return self.act(if self.state.searching() { Spot::Row(i) } else { spot }, shelf);
            }
            VK_TAB if !self.state.searching() => return self.turn(if files { Page::Apps } else { Page::Files }),
            VK_LEFT if files => return self.act(Spot::Up, shelf),
            VK_RIGHT if files => {
                let into = self.state.chosen.and_then(|i| self.state.items.get(i)).filter(|f| f.folder);
                return into.map_or(Act::Nothing, |f| Act::Go(Some(f.path.clone())));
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
        (s.cells, s.headings, s.apps_length) = grid(&tops, &all);
        s.tops = tops.len();
        s
    }

    #[test]
    fn apps_lie_next_to_each_other_and_can_be_pointed_at() {
        let s = state(6, 40);
        assert_eq!(s.cells.len(), 46);
        for (i, a) in s.cells.iter().enumerate() {
            assert!(a.at.x >= PAD - 0.01 && a.at.right() <= WIDTH - PAD + 0.01 && a.at.bottom() <= s.length() + 0.01);
            assert!(s.cells[..i].iter().all(|b| b.at.right() <= a.at.x + 0.01 || b.at.bottom() <= a.at.y + 0.01), "{i}");
        }
        assert_eq!(s.under(PAD + 5.0, PAGE + LABEL + 5.0), Some(Spot::Cell(0)));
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
    fn the_scroll_bar_can_be_held() {
        let mut s = state(6, 170);
        let most = s.length() - s.room();
        let t = s.thumb().unwrap();
        assert_eq!(s.under(t.cx(), t.cy()), Some(Spot::Bar));
        // Holding it changes nothing until it is moved.
        s.take_bar(t.y + 10.0);
        assert_eq!(s.scroll.x, 0.0);
        s.pull_bar(5000.0);
        assert!((s.scroll.x - most).abs() < 0.01 && s.thumb().unwrap().bottom() <= HEIGHT - FOOT);
        s.pull_bar(-5000.0);
        assert_eq!(s.scroll.x, 0.0);
        // A click further down brings it there.
        s.grip = None;
        s.take_bar(300.0);
        assert!((s.thumb().unwrap().cy() - 300.0).abs() < 0.5);
        // Nothing to scroll, no bar.
        assert_eq!(state(3, 4).thumb(), None);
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
    fn files_can_be_pointed_at_and_chosen() {
        let mut s = State::new(HEIGHT, 50.0);
        s.places = 3;
        s.go(Some(r"C:\Users\me".into()), &Shelf::default());
        assert_eq!(s.above().as_deref(), Some(r"C:\Users"));
        let item = |i| Item { name: format!("{i}.txt"), path: format!("C:\\{i}.txt"), folder: false, size: 0, when: None };
        let items: Vec<Item> = (0..50).map(item).collect();
        s.fill_folder(&None, &items);
        assert!(s.items.is_empty(), "that was for another folder");
        s.fill_folder(&Some(r"C:\Users\me".into()), &items);
        assert_eq!(s.under(SIDE + 50.0, PAGE + HEAD + LINE * 2.5), Some(Spot::File(2)));
        assert_eq!(s.under(PAD + 5.0, PAGE + 40.0), Some(Spot::Place(1)));
        assert_eq!(s.under(SIDE + 5.0, PAGE + 10.0), Some(Spot::Up));
        assert_eq!(s.under(PAD + 5.0, PAGE + 250.0), None);
        (0..80).for_each(|_| s.step(0, 1));
        assert_eq!(s.chosen, Some(49));
        assert!((s.scroll.to - (s.length() - s.room())).abs() < 0.01);
        s.go(Some("C:\\".into()), &Shelf::default());
        assert_eq!(s.above(), None);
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
