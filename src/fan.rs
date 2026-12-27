//! What a folder in the dock shows after a click: its newest files, one above
//! the other in a slight bow, and a button that opens the folder itself.

use crate::files::{self, Item};
use crate::gfx::*;
use crate::launch::{Missing, Shelf};
use crate::motion::Spring;
use crate::sheet::Sheet;
use crate::theme::{AMBER, Theme, fade, rgb};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// So many files at most.
pub const MOST: usize = 6;

// In units of 1/96 inch.
const STEP: f32 = 50.0;
const ICON: f32 = 40.0;
/// From the dock to the middle of the lowest file.
const FIRST: f32 = 32.0;
/// How far the uppermost one leans to the side.
const BEND: f32 = 34.0;
/// The widest name, and its distance from the icon.
const WORDS: f32 = 250.0;
const GAP: f32 = 8.0;
const PILL: f32 = 26.0;
const LETTERS: f32 = 12.5;
/// Around everything.
const EDGE: f32 = 14.0;
/// The cursor may leave the files by this much.
const NEAR: f32 = 28.0;

/// The newest files of a folder, as the worker found them.
#[derive(Clone, Debug)]
pub struct News {
    pub folder: String,
    /// None: it cannot be read, or is gone.
    pub items: Option<Vec<Item>>,
    /// Of everything in there.
    pub count: usize,
}

/// Where the fan goes, on the screen.
#[derive(Clone, Copy)]
pub struct Place {
    /// Middle of the folder in the dock, and the top of the dock.
    pub x: i32,
    pub bottom: i32,
    pub work: RECT,
    pub s: f32,
}

impl Place {
    /// The largest number of files that fits.
    fn most(&self) -> usize {
        let room = (self.bottom - self.work.top) as f32 / self.s - FIRST - STEP / 2.0 - EDGE;
        ((room / STEP).max(1.0) as usize).min(MOST)
    }

    /// The window for so many rows above the lowest one. Also where the folder
    /// is in it, how far it leans, and whether the names are on the right.
    pub fn window(&self, rows: usize) -> (RECT, (f32, f32), f32, bool) {
        let (words, lean) = (WORDS + GAP + ICON / 2.0 + EDGE, BEND + ICON / 2.0 + EDGE);
        let left = (self.x - self.work.left) as f32 / self.s;
        let right = (self.work.right - self.x) as f32 / self.s;
        // The names are on the left, unless they only fit on the other side.
        let mirrored = left < words && right > left;
        let free = if mirrored { left } else { right };
        let bend = BEND.min(free - ICON / 2.0 - EDGE).max(0.0);
        let before = if mirrored { lean } else { words };
        let high = FIRST + rows as f32 * STEP + STEP / 2.0 + EDGE;
        let at = self.x - (before * self.s) as i32;
        let r = RECT {
            left: at,
            right: at + ((words + lean) * self.s).ceil() as i32,
            top: self.bottom - (high * self.s).ceil() as i32,
            bottom: self.bottom,
        };
        (r, (before, high), bend, mirrored)
    }
}

/// One row: its words, and how wide they are.
struct Row {
    words: String,
    wide: f32,
    /// More words, less bright.
    more: String,
}

pub struct State {
    items: Vec<Item>,
    /// The files, or a word about why there are none. The button is the last.
    rows: Vec<Row>,
    /// 0 = all in the folder, 1 = all in their places.
    out: Spring,
    marked: Option<usize>,
    base: (f32, f32),
    bend: f32,
    mirrored: bool,
}

impl State {
    pub fn new(gfx: &Gfx, place: &Place, news: &News) -> (Self, RECT) {
        let wide = |t: &str| gfx.text_width(t, LETTERS * place.s, true) / place.s;
        let mut items = news.items.clone().unwrap_or_default();
        items.truncate(place.most());
        let row = |words: String, more: String| {
            let both = wide(&words) + if more.is_empty() { 0.0 } else { 10.0 + wide(&more) };
            Row { wide: both + 22.0, words, more }
        };
        let mut rows: Vec<Row> = items.iter().map(|i| row(short(&i.name, WORDS - 22.0, wide), String::new())).collect();
        if items.is_empty() {
            let why = if news.items.is_some() { "Nothing in here" } else { "This folder cannot be read" };
            rows.push(row(why.into(), String::new()));
        }
        let (r, base, bend, mirrored) = place.window(rows.len());
        let rest = news.count.saturating_sub(items.len());
        rows.push(row("Open folder".into(), if rest > 0 { format!("{rest} more") } else { String::new() }));
        let mut out = Spring::new(0.0, 19.0, 0.86);
        out.to = 1.0;
        (Self { items, rows, out, marked: None, base, bend, mirrored }, r)
    }

    fn button(&self) -> usize {
        self.rows.len() - 1
    }

    /// Whether something happens when it is clicked.
    fn opens(&self, i: usize) -> bool {
        i < self.items.len() || i == self.button()
    }

    /// The middle of icon `i`, for how far they are out.
    fn middle(&self, i: usize, out: f32) -> (f32, f32) {
        let far = i as f32 / MOST as f32;
        let lean = self.bend * far * far * if self.mirrored { -1.0 } else { 1.0 };
        const INSIDE: f32 = 20.0;
        (self.base.0 + lean * out, self.base.1 + INSIDE - (INSIDE + FIRST + i as f32 * STEP) * out)
    }

    fn pill(&self, i: usize, out: f32) -> Rect {
        let ((x, y), w) = (self.middle(i, out), self.rows[i].wide);
        let left = match self.mirrored {
            // Words without an icon.
            _ if !self.opens(i) => x - w / 2.0,
            true => x + ICON / 2.0 + GAP,
            false => x - ICON / 2.0 - GAP - w,
        };
        Rect::new(left, y - PILL / 2.0, w, PILL)
    }

    /// All of row `i`, once it is in its place.
    fn row(&self, i: usize) -> Rect {
        let (pill, (x, y)) = (self.pill(i, 1.0), self.middle(i, 1.0));
        let (l, r) = (pill.x.min(x - ICON / 2.0), pill.right().max(x + ICON / 2.0));
        Rect::new(l, y - STEP / 2.0, r - l, STEP)
    }

    fn under(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.rows.len()).find(|i| self.opens(*i) && self.row(*i).has(x, y))
    }

    fn near(&self, x: f32, y: f32) -> bool {
        (0..self.rows.len()).any(|i| self.row(i).grow(NEAR).has(x, y))
    }

    /// The next one up or down, for the arrow keys.
    fn step(&mut self, up: bool) {
        let mut all = (0..self.rows.len()).filter(|i| self.opens(*i));
        self.marked = match self.marked {
            None => all.next(),
            Some(m) if up => all.find(|i| *i > m).or(Some(m)),
            Some(m) => all.rfind(|i| *i < m).or(Some(m)),
        };
    }

    /// Shows everything at rest, for a picture.
    pub fn settle(&mut self, marked: Option<usize>) {
        self.out.jump(1.0);
        self.marked = marked;
    }

    fn act(&self, i: usize) -> Act {
        match self.items.get(i) {
            Some(f) => Act::File(f.clone()),
            None if i == self.button() => Act::Folder,
            None => Act::Nothing,
        }
    }
}

/// Leaves something out in the middle of a long name, so that its end stays.
pub fn short(name: &str, most: f32, wide: impl Fn(&str) -> f32) -> String {
    if wide(name) <= most {
        return name.into();
    }
    let all: Vec<char> = name.chars().collect();
    let end: String = all[all.len().saturating_sub(9)..].iter().collect();
    let make = |n: usize| format!("{}\u{2026}{end}", all[..n].iter().collect::<String>().trim_end());
    // The largest number of letters at the beginning that still fits.
    let (mut low, mut high) = (1, all.len().saturating_sub(9).max(2));
    while low + 1 < high {
        let middle = (low + high) / 2;
        if wide(&make(middle)) <= most { low = middle } else { high = middle }
    }
    make(low)
}

/// Draws all of it. Returns the icons that are missing.
pub fn paint(gfx: &Gfx, to: &Surface, s: f32, theme: &Theme, state: &State, shelf: &Shelf) -> Result<Vec<Missing>> {
    let px = |r: Rect| Rect::new((r.x * s).round(), (r.y * s).round(), (r.w * s).round(), (r.h * s).round());
    let line = s.round().max(1.0);
    let out = state.out.x;
    // Names come last, when there is room for them.
    let clear = ((out - 0.45) / 0.45).clamp(0.0, 1.0);
    let (mut missing, mut looks) = (Vec::new(), Vec::new());
    to.clear(gfx, [0.0; 4]);
    to.draw(gfx, |c| {
        // From above, so the newest one is on top while they are together.
        for (i, row) in state.rows.iter().enumerate().rev() {
            let ((x, y), on) = (state.middle(i, out), state.marked == Some(i));
            let size = ICON * (0.55 + 0.45 * out.clamp(0.0, 1.0)) * if on { 1.12 } else { 1.0 };
            let place = Rect::new(x - size / 2.0, y - size / 2.0, size, size);
            if let Some(f) = state.items.get(i) {
                let kind = f.icon();
                if !shelf.icons.contains_key(&kind) {
                    missing.push((kind.clone(), files::icon_source(f)));
                }
                // The picture itself, if it is one.
                let look = f.look();
                if let Some(l) = look.as_ref().filter(|l| !shelf.icons.contains_key(*l)) {
                    looks.push((l.clone(), f.path.clone()));
                }
                let known = |k: &String| shelf.icons.get(k).and_then(Option::as_ref);
                match look.as_ref().and_then(known).or_else(|| known(&kind)) {
                    Some(b) => {
                        // Photos are not square.
                        let real = unsafe { b.GetSize() };
                        let k = size / real.width.max(real.height).max(1.0);
                        let (w, h) = (real.width * k, real.height * k);
                        c.image(b, px(Rect::new(x - w / 2.0, y - h / 2.0, w, h)), 1.0);
                    }
                    None => c.fill(px(place.grow(-3.0)), 8.0 * s, fade(theme.label, 0.6)),
                }
            } else if i == state.button() {
                // Like the moon and the Recycle Bin, on a tile of night sky.
                let r = px(place.grow(-1.0));
                c.fill_gradient(r, r.w * 0.235, rgb(0x2A241B), rgb(0x0C0A08));
                c.outline(r, r.w * 0.235, line, fade(AMBER, 0.45));
                c.symbol("\u{E838}", r, 17.0 * s, AMBER);
            }
            if clear <= 0.0 {
                continue;
            }
            let r = px(state.pill(i, out));
            let (back, ink) = if on { (theme.accent, theme.on_accent) } else { (theme.label, theme.label_text) };
            c.fill(r, 9.0 * s, fade(back, clear));
            c.outline(r, 9.0 * s, line, fade(theme.rim, 0.45 * clear));
            let inner = Rect::new(r.x + 10.0 * s, r.y - 0.5 * s, r.w - 20.0 * s, r.h);
            c.text(&row.words, inner, LETTERS * s, true, Align::Left, fade(ink, clear));
            if !row.more.is_empty() {
                c.text(&row.more, inner, LETTERS * s, true, Align::Right, fade(ink, 0.62 * clear));
            }
        }
    })?;
    // Pictures take longer than icons.
    missing.append(&mut looks);
    Ok(missing)
}

/// What the fan is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Close,
    File(Item),
    /// Opens the folder itself.
    Folder,
    /// The file is dragged out.
    Carry(Item),
}

pub struct Fan {
    pub sheet: Sheet,
    pub folder: String,
    state: State,
    pressed: Option<(Option<usize>, i32, i32)>,
}

impl Fan {
    pub fn new(gfx: &Gfx, class: (PCWSTR, HINSTANCE), place: &Place, news: News, theme: &Theme) -> Result<Self> {
        let (state, r) = State::new(gfx, place, &news);
        // There is no glass in it that would need to know what is behind.
        let sheet = Sheet::new(gfx, class, w!("LwkDock folder"), r, place.s, Err(E_NOTIMPL.into()), theme)?;
        Ok(Self { sheet, folder: news.folder, state, pressed: None })
    }

    pub fn busy(&self) -> bool {
        self.sheet.busy() || self.state.out.moving()
    }

    pub fn draw(&mut self, gfx: &Gfx, theme: &Theme, shelf: &Shelf, dt: f32) -> Result<Vec<Missing>> {
        let mut missing = Vec::new();
        let (sheet, state) = (&mut self.sheet, &mut self.state);
        if sheet.closing {
            state.out.to = 0.0;
        }
        if sheet.dirty || state.out.moving() {
            sheet.dirty = false;
            state.out.step(dt, 0.001);
            missing = paint(gfx, &sheet.surface, sheet.s, theme, state, shelf)?;
            sheet.surface.present()?;
        }
        sheet.grow(gfx, (state.base.0 * sheet.s, sheet.surface.height as f32), dt)?;
        Ok(missing)
    }

    fn inside(&self, x: i32, y: i32) -> (f32, f32) {
        let (at, s) = (self.sheet.at, self.sheet.s);
        ((x - at.left) as f32 / s, (y - at.top) as f32 / s)
    }

    /// Whether a place on the screen is on the files, or close to them.
    pub fn near(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.inside(x, y);
        self.state.near(x, y)
    }

    fn mark(&mut self, i: Option<usize>) {
        self.sheet.dirty |= self.state.marked != i;
        self.state.marked = i;
    }

    /// The mouse, at a place on the screen.
    pub fn mouse(&mut self, msg: u32, (px, py): (i32, i32)) -> Act {
        let (x, y) = self.inside(px, py);
        let under = self.state.under(x, y);
        match msg {
            WM_MOUSEMOVE => {
                self.mark(under);
                if let Some((Some(i), fx, fy)) = self.pressed
                    && ((px - fx).abs().max((py - fy).abs()) as f32) > 6.0 * self.sheet.s
                    && let Some(f) = self.state.items.get(i)
                {
                    self.pressed = None;
                    return Act::Carry(f.clone());
                }
            }
            WM_LBUTTONDOWN => self.pressed = Some((under, px, py)),
            WM_LBUTTONUP => {
                return match (self.pressed.take(), under) {
                    (Some((Some(a), ..)), Some(b)) if a == b => self.state.act(a),
                    // Next to it, where nothing is.
                    (Some((None, ..)), None) => Act::Close,
                    _ => Act::Nothing,
                };
            }
            WM_MOUSELEAVE => self.mark(None),
            _ => {}
        }
        Act::Nothing
    }

    pub fn key(&mut self, key: VIRTUAL_KEY) -> Act {
        match key {
            VK_ESCAPE => return Act::Close,
            VK_RETURN => return self.state.marked.map_or(Act::Nothing, |i| self.state.act(i)),
            VK_UP | VK_DOWN => {
                self.state.step(key == VK_UP);
                self.sheet.dirty = true;
            }
            _ => {}
        }
        Act::Nothing
    }

    pub fn let_go(&mut self) {
        self.pressed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT { left: 0, top: 34, right: 1366, bottom: 768 };

    fn place(x: i32) -> Place {
        Place { x, bottom: 714, work: WORK, s: 1.0 }
    }

    fn state(x: i32, files: usize) -> State {
        let (_, base, bend, mirrored) = place(x).window(files.max(1));
        let item = |i: usize| Item { name: format!("{i}.txt"), path: String::new(), folder: false, size: 0, when: None };
        let row = |_| Row { words: String::new(), wide: 90.0, more: String::new() };
        State { items: (0..files).map(item).collect(), rows: (0..=files.max(1)).map(row).collect(), out: Spring::new(1.0, 1.0, 1.0), marked: None, base, bend, mirrored }
    }

    #[test]
    fn everything_stays_on_the_screen() {
        for x in [40, 300, 683, 1100, 1330] {
            for files in [1, 4, place(x).most()] {
                let ((r, ..), st) = (place(x).window(files), state(x, files));
                assert!(r.top >= WORK.top && r.bottom == 714, "{files} files at {x}");
                for i in 0..=files {
                    let (row, icon) = (st.row(i), st.middle(i, 1.0).0);
                    assert!(row.x >= 0.0 && row.y >= 0.0 && row.right() <= (r.right - r.left) as f32, "in the window");
                    assert!(r.left as f32 + icon > 10.0 && r.left as f32 + icon < 1356.0, "icon {i} at {x}");
                    assert!(r.left as f32 + row.x >= 0.0 && r.left as f32 + row.right() <= 1366.0, "names at {x}");
                }
            }
        }
        assert_eq!(place(683).most(), 6);
        assert_eq!(Place { bottom: 300, ..place(683) }.most(), 3);
        assert_eq!(Place { bottom: 60, ..place(683) }.most(), 1);
    }

    #[test]
    fn rows_are_found_where_they_are() {
        let st = state(683, 5);
        for i in 0..6 {
            let (x, y) = st.middle(i, 1.0);
            assert_eq!(st.under(x, y), Some(i));
            assert_eq!(st.under(x - 60.0, y), Some(i), "on its name");
        }
        let (x, y) = st.middle(0, 1.0);
        assert_eq!(st.under(x + 45.0, y), None);
        assert!(st.near(x + 45.0, y) && !st.near(x + 80.0, y));
    }

    #[test]
    fn an_empty_folder_only_has_the_button() {
        let mut st = state(683, 0);
        let (x, y) = st.middle(0, 1.0);
        assert_eq!((st.under(x, y), st.act(0)), (None, Act::Nothing));
        st.step(true);
        assert_eq!((st.marked, st.act(1)), (Some(1), Act::Folder));
    }

    #[test]
    fn arrow_keys_stop_at_the_ends() {
        let mut st = state(683, 2);
        let mut go = |up| {
            st.step(up);
            st.marked
        };
        assert_eq!([true, true, true, true].map(&mut go), [Some(0), Some(1), Some(2), Some(2)]);
        assert_eq!([false, false, false].map(&mut go), [Some(1), Some(0), Some(0)]);
    }

    #[test]
    fn long_names_keep_their_end() {
        let wide = |t: &str| t.chars().count() as f32;
        assert_eq!(short("moon.png", 20.0, wide), "moon.png");
        let s = short("Screenshot of the moon over the sea 2026.png", 20.0, wide);
        assert!(s.starts_with("Screensho") && s.ends_with("2026.png") && s.chars().count() <= 20, "{s}");
    }
}
