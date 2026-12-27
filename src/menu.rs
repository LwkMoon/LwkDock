//! The menu of an icon in the dock: a small panel of glass above it.

use crate::fan::short;
use crate::files::{self, Item};
use crate::gfx::*;
use crate::launch::{Missing, Shelf};
use crate::picture::Backdrop;
use crate::recent::Link;
use crate::sheet::Sheet;
use crate::theme::{Theme, fade};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// In units of 1/96 inch.
const ROW: f32 = 30.0;
const LINE: f32 = 9.0;
const PAD: f32 = 7.0;
const LETTERS: f32 = 13.0;
/// Before the words, and around them.
const SIGN: f32 = 34.0;
const SPARE: f32 = 14.0;
const NARROW: f32 = 170.0;
const WIDE: f32 = 290.0;
/// Around the panel, for its shadow, and the tip that points at the icon.
const MARGIN: f32 = 22.0;
const TAIL: f32 = 10.0;

/// What a click does.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Brings a window to the front.
    Show(isize),
    File(Item),
    /// A folder in the list of an app.
    Folder(Link),
    Private(Link),
    Open,
    Keep,
    CloseAll,
    EmptyBin,
    StartMenu,
    Taskbar,
    Settings,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub words: String,
    pub does: Do,
}

/// An entry with a symbol in front.
pub fn entry(words: &str, does: Do) -> Entry {
    Entry { words: words.into(), does }
}

impl Entry {
    fn symbol(&self) -> &'static str {
        match self.does {
            Do::Show(_) => "\u{E737}",
            Do::File(_) => "",
            Do::Folder(_) => "\u{E8B7}",
            Do::Private(_) => "\u{E727}",
            Do::Open => "\u{E8A7}",
            Do::Keep => "\u{E718}",
            Do::CloseAll => "\u{E711}",
            Do::EmptyBin => "\u{E74D}",
            Do::StartMenu => "\u{E782}",
            Do::Taskbar => "\u{E90E}",
            Do::Settings => "\u{E713}",
            Do::Quit => "\u{E7E8}",
        }
    }
}

/// Where the menu goes, on the screen.
#[derive(Clone, Copy)]
pub struct Place {
    /// Middle of the icon, and the top of the dock.
    pub x: i32,
    pub bottom: i32,
    pub work: RECT,
    pub s: f32,
}

pub struct State {
    rows: Vec<(Entry, Rect)>,
    lines: Vec<f32>,
    size: (f32, f32),
    tail: f32,
    pub marked: Option<usize>,
}

impl State {
    /// `groups` have a line between them.
    pub fn new(groups: Vec<Vec<Entry>>, place: &Place, wide: impl Fn(&str) -> f32) -> (Self, RECT) {
        let mut groups: Vec<Vec<Entry>> = groups.into_iter().filter(|g| !g.is_empty()).collect();
        let high = |g: &[Vec<Entry>]| 2.0 * PAD + g.iter().map(|g| g.len() as f32 * ROW).sum::<f32>() + g.len().saturating_sub(1) as f32 * LINE;
        let room = (place.bottom - place.work.top) as f32 / place.s - MARGIN - TAIL;
        // On a low screen the longest group gives something up.
        while high(&groups) > room
            && let Some(longest) = groups.iter_mut().filter(|g| g.len() > 1).max_by_key(|g| g.len())
        {
            longest.pop();
        }
        for e in groups.iter_mut().flatten() {
            e.words = short(&e.words, WIDE - SIGN - SPARE, &wide);
        }
        let words = groups.iter().flatten().map(|e| wide(&e.words)).fold(0.0, f32::max);
        let size = ((words + SIGN + SPARE + 2.0 * PAD).clamp(NARROW, WIDE + 2.0 * PAD).ceil(), high(&groups));
        let (mut rows, mut lines, mut y) = (Vec::new(), Vec::new(), PAD);
        for (i, g) in groups.into_iter().enumerate() {
            if i > 0 {
                lines.push(y + LINE / 2.0);
                y += LINE;
            }
            for e in g {
                rows.push((e, Rect::new(PAD, y, size.0 - 2.0 * PAD, ROW)));
                y += ROW;
            }
        }
        let px = |v: f32| (v * place.s).ceil() as i32;
        let (w, h) = (px(size.0 + 2.0 * MARGIN), px(size.1 + MARGIN + TAIL));
        let left = (place.x - w / 2).min(place.work.right - w).max(place.work.left);
        // Not where the corner is round.
        let tail = ((place.x - left) as f32 / place.s - MARGIN).clamp(30.0, size.0 - 30.0);
        let at = RECT { left, right: left + w, top: place.bottom - h, bottom: place.bottom };
        (Self { rows, lines, size, tail, marked: None }, at)
    }

    fn under(&self, x: f32, y: f32) -> Option<usize> {
        self.rows.iter().position(|r| r.1.has(x, y))
    }

    fn step(&mut self, up: bool) {
        let n = self.rows.len();
        // Round and round, like in every menu. The first is the one next to the dock.
        self.marked = (n > 0).then(|| match self.marked {
            Some(i) if up => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None if up => n - 1,
            None => 0,
        });
    }
}

/// Draws the menu. Returns the icons that are missing.
pub fn paint(gfx: &Gfx, to: &Surface, s: f32, scene: &Scene, (theme, glass): (&Theme, f32), state: &State, shelf: &Shelf) -> Result<Vec<Missing>> {
    let px = |r: Rect| Rect::new(((r.x + MARGIN) * s).round(), ((r.y + MARGIN) * s).round(), (r.w * s).round(), (r.h * s).round());
    let all = px(Rect::new(0.0, 0.0, state.size.0, state.size.1));
    to.clear(gfx, [0.0; 4]);
    // Words have to stay readable over anything.
    let strength = (theme.tint_range.0 + (theme.tint_range.1 - theme.tint_range.0) * glass).max(if theme.dark { 0.80 } else { 0.74 });
    let slab = Glass {
        view: [to.width as f32, to.height as f32],
        scale: s,
        radius: 14.0 * s,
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
        let line = s.round().max(1.0);
        for y in &state.lines {
            let r = px(Rect::new(PAD + 8.0, *y, state.size.0 - 2.0 * PAD - 16.0, 0.0));
            c.fill(Rect::new(r.x, r.y, r.w, line), 0.0, fade(theme.accent, 0.24));
        }
        for (i, (e, r)) in state.rows.iter().enumerate() {
            let on = state.marked == Some(i);
            if on {
                c.fill(px(*r), 8.0 * s, theme.accent);
            }
            let sign = Rect::new(r.x + 8.0, r.cy() - 9.0, 18.0, 18.0);
            if let Do::File(f) = &e.does {
                match shelf.icons.get(&f.icon()) {
                    Some(Some(b)) => c.image(b, px(sign), 1.0),
                    Some(None) => {}
                    None => missing.push((f.icon(), files::icon_source(f))),
                }
            } else {
                c.symbol(e.symbol(), px(sign), 13.0 * s, if on { theme.on_accent } else { theme.accent });
            }
            let words = Rect::new(r.x + SIGN, r.y - 0.5, r.w - SIGN - 4.0, r.h);
            c.text(&e.words, px(words), LETTERS * s, false, Align::Left, if on { theme.on_accent } else { theme.text });
        }
    })?;
    Ok(missing)
}

/// What the menu is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Close,
    Do(Do),
}

pub struct Menu {
    pub sheet: Sheet,
    /// The icon it belongs to, or none for the dock itself.
    pub of: Option<String>,
    state: State,
    pressed: bool,
}

impl Menu {
    pub fn new(
        gfx: &Gfx,
        class: (PCWSTR, HINSTANCE),
        place: &Place,
        (of, groups): (Option<String>, Vec<Vec<Entry>>),
        photo: impl FnOnce(RECT) -> Result<Backdrop>,
        theme: &Theme,
    ) -> Result<Self> {
        let (state, at) = State::new(groups, place, |t| gfx.text_width(t, LETTERS * place.s, false) / place.s);
        let sheet = Sheet::new(gfx, class, w!("LwkDock menu"), at, place.s, photo(at), theme)?;
        Ok(Self { sheet, of, state, pressed: false })
    }

    pub fn draw(&mut self, gfx: &Gfx, theme: (&Theme, f32), shelf: &Shelf, dt: f32) -> Result<Vec<Missing>> {
        let (sheet, mut missing) = (&mut self.sheet, Vec::new());
        if std::mem::take(&mut sheet.dirty) {
            missing = paint(gfx, &sheet.surface, sheet.s, &sheet.scene, theme, &self.state, shelf)?;
            sheet.surface.present()?;
        }
        let from = ((self.state.tail + MARGIN) * sheet.s, sheet.surface.height as f32);
        sheet.grow(gfx, from, dt)?;
        Ok(missing)
    }

    fn inside(&self, x: i32, y: i32) -> (f32, f32) {
        let (at, s) = (self.sheet.at, self.sheet.s);
        ((x - at.left) as f32 / s - MARGIN, (y - at.top) as f32 / s - MARGIN)
    }

    /// The mouse, at a place on the screen.
    pub fn mouse(&mut self, msg: u32, (px, py): (i32, i32)) -> Act {
        let (x, y) = self.inside(px, py);
        let under = self.state.under(x, y).filter(|_| msg != WM_MOUSELEAVE);
        if self.state.marked != under {
            self.state.marked = under;
            self.sheet.dirty = true;
        }
        match msg {
            WM_LBUTTONDOWN => self.pressed = true,
            // Menus take both buttons.
            WM_LBUTTONUP | WM_RBUTTONUP if std::mem::take(&mut self.pressed) || msg == WM_RBUTTONUP => {
                if !Rect::new(0.0, 0.0, self.state.size.0, self.state.size.1).has(x, y) {
                    return Act::Close;
                }
                return self.chosen();
            }
            _ => {}
        }
        Act::Nothing
    }

    fn chosen(&self) -> Act {
        self.state.marked.map_or(Act::Nothing, |i| Act::Do(self.state.rows[i].0.does.clone()))
    }

    pub fn key(&mut self, key: VIRTUAL_KEY) -> Act {
        match key {
            VK_ESCAPE => return Act::Close,
            VK_RETURN => return self.chosen(),
            VK_UP | VK_DOWN => {
                self.state.step(key == VK_UP);
                self.sheet.dirty = true;
            }
            _ => {}
        }
        Act::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT { left: 0, top: 34, right: 1366, bottom: 768 };

    fn state(sizes: &[usize], x: i32, bottom: i32) -> (State, RECT) {
        let groups = sizes.iter().map(|n| (0..*n).map(|i| entry(&format!("Window {i}"), Do::Show(i as isize))).collect()).collect();
        State::new(groups, &Place { x, bottom, work: WORK, s: 1.0 }, |t| t.chars().count() as f32 * 7.0)
    }

    #[test]
    fn it_stays_on_the_screen() {
        for x in [5, 683, 1360] {
            let (s, r) = state(&[5, 5, 2, 1], x, 714);
            assert!(r.left >= 0 && r.right <= 1366 && r.top >= 34 && r.bottom == 714);
            assert_eq!(s.rows.len(), 13);
            assert!(s.tail >= 30.0 && s.tail <= s.size.0 - 30.0);
        }
        // Each group keeps something on a low screen.
        let (s, r) = state(&[5, 5, 2, 1], 683, 330);
        assert!(r.top >= 34 && s.rows.len() < 13 && s.lines.len() == 3);
    }

    #[test]
    fn rows_follow_each_other() {
        let (s, _) = state(&[2, 0, 1], 683, 714);
        assert_eq!((s.rows.len(), s.lines.len()), (3, 1));
        for (i, (_, r)) in s.rows.iter().enumerate() {
            assert_eq!(s.under(r.cx(), r.cy()), Some(i));
        }
        assert_eq!(s.under(50.0, s.lines[0]), None);
        assert_eq!(s.size.1, s.rows[2].1.bottom() + PAD);
    }

    #[test]
    fn arrow_keys_go_round() {
        let (mut s, _) = state(&[2, 1], 683, 714);
        let mut go = |up| {
            s.step(up);
            s.marked
        };
        assert_eq!([true, true, false, false, false].map(&mut go), [Some(2), Some(1), Some(2), Some(0), Some(1)]);
    }
}
