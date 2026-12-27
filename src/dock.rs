//! The dock itself: what is in it, where everything lies, and how it looks.
//! It knows nothing about windows on the screen, so it can also be drawn into
//! a picture.

use crate::apps::{self, Id, Win};
use crate::calls;
use crate::gfx::*;
use crate::motion::*;
use crate::settings::{Pin, Settings, Size};
use crate::theme::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Moon,
    App,
    /// The line between pinned apps and the others.
    Rule,
    /// The Recycle Bin.
    Bin,
}

pub struct Item {
    pub kind: Kind,
    pub pin: Pin,
    pub pinned: bool,
    pub windows: Vec<isize>,
    pub bitmap: Option<ID2D1Bitmap1>,
    /// Its icon is on the way, or there is none.
    pub asked: bool,
    pub grow: Spring,
    hop: Option<Hop>,
    /// How far it still is from its place, after it or a neighbour moved.
    shift: Spring,
    lift: Spring,
    /// The app wants to be looked at, with this many news.
    pub call: Spring,
    pub news: u32,
}

/// An icon that is carried by the cursor.
pub struct Drag {
    pub i: usize,
    x: f32,
    y: f32,
    /// Pulled off the dock: letting go here removes it.
    pub out: bool,
}

struct Hop {
    t: f32,
    /// Hops until the app has more windows than this.
    windows: usize,
}

/// Longest time an icon hops for an app that never shows a window.
const PATIENCE: f32 = 8.0;

impl Item {
    fn new(kind: Kind, pin: Pin, pinned: bool) -> Self {
        let mut grow = Spring::new(0.0, 17.0, 0.95);
        grow.to = 1.0;
        Self {
            kind,
            pin,
            pinned,
            windows: Vec::new(),
            bitmap: None,
            asked: false,
            grow,
            hop: None,
            shift: Spring::new(0.0, 22.0, 0.95),
            lift: Spring::new(0.0, 22.0, 0.95),
            call: Spring::new(0.0, 16.0, 1.0),
            news: 0,
        }
    }

    pub fn name(&self) -> &str {
        match self.kind {
            Kind::Moon => "Start",
            Kind::Bin => "Recycle Bin",
            _ => &self.pin.name,
        }
    }

    /// The name, and how many news there are.
    fn words(&self) -> String {
        match self.news {
            n if n == 0 || self.call.to == 0.0 => self.name().to_string(),
            calls::MANY.. => format!("{}  (99+)", self.name()),
            n => format!("{}  ({n})", self.name()),
        }
    }
}

/// Sizes in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub s: f32,
    pub icon: f32,
    pub gap: f32,
    pub pad: f32,
    pub under: f32,
    pub bar: f32,
    pub margin: f32,
    pub width: f32,
    pub height: f32,
}

impl Metrics {
    pub fn new(settings: &Settings, s: f32, width: f32) -> Self {
        let icon = settings.size.icon() * s;
        // Everything around the icons grows and shrinks with them.
        let (over, under, margin) = (icon * 0.17, icon * 0.26, 6.0 * s);
        let largest = Size::Large.icon() * s;
        // Room for the largest icon that can be chosen, and the name above it.
        // Always the same, so nothing has to be made anew while a slider moves.
        let height = margin + 2.26 * largest + 46.0 * s;
        Self { s, icon, gap: icon * 0.18, pad: icon * 0.17, under, bar: over + icon + under, margin, width, height: height.ceil() }
    }
}

const HOP_HEIGHT: f32 = 0.45;
/// How many icons to each side swell.
const REACH: f32 = 2.7;

pub struct Dock {
    pub items: Vec<Item>,
    pub m: Metrics,
    pub cursor: Spring,
    pub hover: Spring,
    /// 0 = up, 1 = away below the edge.
    pub slide: Spring,
    /// Shows which number opens which app.
    pub numbers: Spring,
    tip: Spring,
    tip_text: String,
    pub pressed: Option<usize>,
    pub drag: Option<Drag>,
    /// No names above icons, as something else is there.
    pub quiet: bool,
    /// Whether the Recycle Bin is in the dock, and has something in it.
    pub show_bin: bool,
    pub bin_full: bool,
    pub placed: Vec<Placed>,
    pub bar: Rect,
    /// How much larger icons get under the cursor.
    pub gain: f32,
    /// Size of an icon at rest, which can be less than asked for.
    icon: f32,
}

impl Dock {
    pub fn new(m: Metrics) -> Self {
        Self {
            items: vec![Item::new(Kind::Moon, Pin::default(), true)],
            m,
            cursor: Spring::new(0.0, 60.0, 1.0),
            hover: Spring::new(0.0, 20.0, 1.0),
            slide: Spring::new(1.0, 15.0, 0.95),
            numbers: Spring::new(0.0, 24.0, 0.8),
            tip: Spring::new(0.0, 24.0, 1.0),
            tip_text: String::new(),
            pressed: None,
            drag: None,
            quiet: false,
            show_bin: false,
            bin_full: false,
            placed: Vec::new(),
            bar: Rect::default(),
            gain: 0.0,
            icon: m.icon,
        }
    }

    /// Brings the items in line with the pinned and the open apps. Returns those
    /// that still need an icon.
    pub fn sync(&mut self, pins: &[Pin], open: &[Win]) -> Vec<Pin> {
        let mut want: Vec<(Kind, Pin, bool, Vec<isize>)> = vec![(Kind::Moon, Pin::default(), true, vec![])];
        want.extend(pins.iter().map(|p| (Kind::App, p.clone(), true, vec![])));
        let first_open = want.len();
        for w in open {
            match want.iter_mut().find(|(k, p, ..)| *k == Kind::App && (apps::belongs(p, &w.id) || same_app(p, &w.id))) {
                Some((.., list)) => list.push(w.hwnd),
                None => want.push((Kind::App, apps::from_window(&w.id), false, vec![w.hwnd])),
            }
        }
        // `open` is sorted by last use, which changes all the time. New apps go
        // to the end, the others keep their place.
        let place = |p: &Pin| self.items.iter().position(|i| i.pin.path == p.path).unwrap_or(usize::MAX);
        want[first_open..].sort_by_key(|(_, p, ..)| place(p));
        if self.show_bin {
            want.push((Kind::Bin, Pin::default(), false, vec![]));
        }
        if want.len() > first_open {
            want.insert(first_open, (Kind::Rule, Pin::default(), false, vec![]));
        }

        let first_time = self.items.len() <= 1;
        let pressed = self.pressed.take().and_then(|i| self.items.get(i)).map(|i| (i.kind, i.pin.path.clone()));
        let mut old: Vec<Option<Item>> = std::mem::take(&mut self.items).into_iter().map(Some).collect();
        let mut missing = Vec::new();
        for (kind, pin, pinned, windows) in want {
            let known = old.iter_mut().find(|o| o.as_ref().is_some_and(|i| i.kind == kind && i.pin.path == pin.path));
            let mut item = known.and_then(Option::take).unwrap_or_else(|| Item::new(kind, pin.clone(), pinned));
            if kind == Kind::App && !std::mem::replace(&mut item.asked, true) {
                missing.push(pin.clone());
            }
            let name = if pin.name.is_empty() { std::mem::take(&mut item.pin.name) } else { pin.name.clone() };
            item.pin = Pin { name, ..pin };
            (item.pinned, item.windows) = (pinned, windows);
            item.grow.to = 1.0;
            if first_time {
                item.grow.jump(1.0);
            }
            self.items.push(item);
        }
        // What is gone shrinks away where it was.
        for (at, item) in old.into_iter().enumerate() {
            if let Some(mut item) = item {
                item.windows.clear();
                item.hop = None;
                item.grow.to = 0.0;
                self.items.insert(at.min(self.items.len()), item);
            }
        }
        // The mouse button can be down right now.
        self.pressed = pressed.and_then(|(kind, path)| self.items.iter().position(|i| i.kind == kind && i.pin.path == path));
        missing
    }

    pub fn start_hop(&mut self, i: usize) {
        self.items[i].hop = Some(Hop { t: 0.0, windows: self.items[i].windows.len() });
    }

    /// Shows which apps want something. Returns whether that is new.
    pub fn heed(&mut self, calls: &calls::Calls) -> bool {
        let mut new = false;
        for i in &mut self.items {
            let call = calls.of(&i.windows);
            let to = call.is_some() as i32 as f32;
            new |= i.call.to != to || call.is_some_and(|n| n != i.news);
            i.call.to = to;
            // The number stays while the dot goes away.
            i.news = call.unwrap_or(i.news);
        }
        new
    }

    pub fn moving(&self) -> bool {
        [&self.cursor, &self.hover, &self.slide, &self.tip, &self.numbers].iter().any(|s| s.moving())
            || self.items.iter().any(|i| i.grow.moving() || i.hop.is_some() || i.shift.moving() || i.lift.moving() || i.call.moving())
    }

    pub fn step(&mut self, dt: f32) {
        self.cursor.step(dt, 0.2);
        self.hover.step(dt, 0.002);
        self.slide.step(dt, 0.002);
        self.tip.step(dt, 0.01);
        self.numbers.step(dt, 0.01);
        for i in &mut self.items {
            i.grow.step(dt, 0.002);
            i.shift.step(dt, 0.2);
            i.lift.step(dt, 0.2);
            i.call.step(dt, 0.01);
            if let Some(h) = &mut i.hop {
                let before = (h.t / HOP) as u32;
                h.t += dt;
                // Only stops when it is back on the ground.
                let done = i.windows.len() > h.windows || h.t > PATIENCE;
                if done && (h.t / HOP) as u32 != before {
                    i.hop = None;
                }
            }
        }
        // Not while the mouse holds one: the others would change their number.
        if self.pressed.is_none() && self.drag.is_none() {
            self.items.retain(|i| i.grow.to > 0.0 || i.grow.moving());
        }
        self.layout();
        // The name belongs to the icon under the cursor.
        if let Some(d) = &self.drag {
            if d.out {
                self.tip_text = "Remove from dock".into();
            }
            self.tip.to = d.out as i32 as f32;
            return;
        }
        match self.pointed().filter(|_| self.hover.to > 0.0 && !self.quiet) {
            Some(i) if !self.items[i].name().is_empty() => {
                self.tip_text = self.items[i].words();
                self.tip.to = 1.0;
            }
            _ => self.tip.to = 0.0,
        }
    }

    pub fn layout(&mut self) {
        let m = &self.m;
        let slots = |icon: f32| -> Vec<Slot> {
            let one = |i: &Item| Slot {
                width: if i.kind == Kind::Rule { 3.0 * m.s } else { icon },
                grow: i.grow.x.max(0.0),
                swells: i.kind != Kind::Rule,
            };
            self.items.iter().map(one).collect()
        };
        // With very many apps everything gets smaller, so that the row still fits
        // when it swells. A wave adds about `REACH` icons times its gain.
        let total: f32 = slots(m.icon).iter().map(|s| (s.width + m.gap) * s.grow).sum();
        let most = total + REACH * m.icon * self.gain;
        let k = ((m.width - 2.0 * (m.pad + 6.0 * m.s)) / most).min(1.0);
        let (icon, gap) = (m.icon * k, m.gap * k);
        let wave = Wave { cursor: self.cursor.x, amount: self.hover.x.max(0.0), gain: self.gain, reach: REACH * (icon + gap) };
        self.placed = row(&slots(icon), gap, m.width / 2.0, &wave);
        self.icon = icon;
        let (l, r) = match (self.placed.first(), self.placed.last()) {
            (Some(a), Some(b)) => (a.x, b.x + b.w),
            _ => (m.width / 2.0, m.width / 2.0),
        };
        let down = self.slide.x * (m.bar + m.margin + 4.0 * m.s);
        self.bar = Rect::new(l - m.pad, m.height - m.margin - m.bar + down, r - l + 2.0 * m.pad, m.bar);
    }

    /// The middle of icon `i` once nothing swells any more.
    pub fn rest(&mut self, i: usize) -> f32 {
        let hover = std::mem::replace(&mut self.hover.x, 0.0);
        self.layout();
        let x = self.placed[i].x + self.placed[i].w / 2.0;
        self.hover.x = hover;
        self.layout();
        x
    }

    /// The apps that a number opens, in the order they have in the dock.
    pub fn numbered(&self) -> impl Iterator<Item = usize> {
        let app = |i: &usize| self.items[*i].kind == Kind::App && self.items[*i].grow.to > 0.0;
        (0..self.items.len()).filter(app).take(10)
    }

    pub fn pointed(&self) -> Option<usize> {
        let x = self.cursor.to;
        let i = self.placed.iter().position(|p| x >= p.x && x < p.x + p.w)?;
        (self.items.get(i)?.kind != Kind::Rule).then_some(i)
    }

    pub fn grab(&mut self, i: usize) {
        self.pressed = None;
        self.drag = Some(Drag { i, x: self.cursor.to, y: self.bar.cy(), out: false });
    }

    /// Carries the icon to a place, and makes room for it there.
    pub fn drag_to(&mut self, x: f32, y: f32) {
        let Some(d) = &mut self.drag else { return };
        (d.x, d.y) = (x, y);
        let (from, pinned) = (d.i, self.items[d.i].pinned);
        d.out = pinned && y < self.bar.y - self.m.icon * 0.9;
        self.items[from].grow.to = if d.out { 0.0 } else { 1.0 };
        if d.out {
            return;
        }
        // Pinned apps stay on their side of the line. The others can cross it,
        // which pins them. The moon and the bin keep their places.
        let apps = |i: &Item| if pinned { i.kind == Kind::App && i.pinned } else { matches!(i.kind, Kind::App | Kind::Rule) };
        let last = self.items.iter().rposition(apps).unwrap_or(from);
        let middle = |i: usize| self.placed[i].x + self.placed[i].w / 2.0;
        let mut to = from;
        while to < last && x > middle(to + 1) {
            to += 1;
        }
        while to > 1 && x < middle(to - 1) {
            to -= 1;
        }
        if to == from {
            return;
        }
        let mut before: Vec<f32> = (0..self.items.len()).map(middle).collect();
        let (old, item) = (before.remove(from), self.items.remove(from));
        before.insert(to, old);
        self.items.insert(to, item);
        self.drag.as_mut().unwrap().i = to;
        self.layout();
        for (i, old) in before.into_iter().enumerate() {
            self.items[i].shift.x += old - (self.placed[i].x + self.placed[i].w / 2.0);
        }
    }

    /// Lets go of the icon. Returns the apps that are pinned from now on.
    pub fn release(&mut self) -> Option<Vec<Pin>> {
        let at = self.dragged()?;
        let d = self.drag.take()?;
        if !d.out {
            // It glides from the cursor to its place.
            let place = self.spot(d.i);
            let item = &mut self.items[d.i];
            item.shift.x += at.cx() - place.cx();
            item.lift.x = place.cy() - at.cy();
        }
        let line = self.items.iter().position(|i| i.kind == Kind::Rule).unwrap_or(self.items.len());
        let kept = self.items[..line].iter().filter(|i| i.kind == Kind::App && i.grow.to > 0.0);
        Some(kept.map(|i| i.pin.clone()).collect())
    }

    /// Where the icon is that the cursor carries.
    fn dragged(&self) -> Option<Rect> {
        let d = self.drag.as_ref()?;
        let size = self.icon * (1.0 + 0.7 * self.gain);
        let (top, bottom) = (size / 2.0, self.bar.bottom() - self.m.under - size / 2.0);
        Some(Rect::new(d.x - size / 2.0, d.y.clamp(top, bottom.max(top)) - size / 2.0, size, size))
    }

    /// Where icon `i` is drawn.
    pub fn spot(&self, i: usize) -> Rect {
        let (p, item) = (&self.placed[i], &self.items[i]);
        let size = self.icon * p.scale * item.grow.x.clamp(0.0, 1.0);
        let up = item.hop.as_ref().map_or(0.0, |h| hop(h.t) * self.m.icon * HOP_HEIGHT);
        let x = p.x + (p.w - size) / 2.0 + item.shift.x;
        let r = Rect::new(x, self.bar.bottom() - self.m.under - size - up - item.lift.x, size, size);
        // At rest on whole pixels, which keeps icons sharp.
        if self.moving() { r } else { Rect::new(r.x.round(), r.y.round(), r.w.round(), r.h.round()) }
    }

    pub fn draw(&self, gfx: &Gfx, to: &Surface, scene: &Scene, theme: &Theme, settings: &Settings) -> Result<()> {
        let (m, s) = (&self.m, self.m.s);
        to.clear(gfx, [0.0; 4]);
        if self.slide.x > 0.995 {
            return Ok(());
        }
        let strength = theme.tint_range.0 + (theme.tint_range.1 - theme.tint_range.0) * settings.glass;
        let glass = Glass {
            view: [to.width as f32, to.height as f32],
            scale: s,
            radius: m.bar * 0.32,
            slab: [self.bar.cx(), self.bar.cy(), self.bar.w / 2.0, self.bar.h / 2.0],
            tint: fade(theme.tint, strength),
            rim: theme.rim,
            halo: theme.halo,
            cursor: [self.cursor.x, self.bar.cy(), theme.glow * self.hover.x.clamp(0.0, 1.0), 0.0],
            opacity: 1.0,
            shadow: theme.shadow,
            bend: 26.0,
            tail: 0.0,
        };
        to.glass(gfx, &glass, scene);
        to.draw(gfx, |c| {
            for (i, item) in self.items.iter().enumerate() {
                if self.drag.as_ref().is_some_and(|d| d.i == i) {
                    continue;
                }
                let r = self.spot(i);
                let shown = item.grow.x.clamp(0.0, 1.0);
                if item.kind == Kind::Rule {
                    let h = self.icon * 0.72 * shown;
                    let line = Rect::new((r.cx() - s / 2.0).round(), self.bar.cy() - h / 2.0, s.round().max(1.0), h);
                    c.fill(line, 0.0, theme.rule);
                    continue;
                }
                let opacity = shown * if self.pressed == Some(i) { 0.65 } else { 1.0 };
                self.icon(c, item, r, opacity, theme, settings.tiles);
                let (x, y) = (r.cx(), self.bar.bottom() - m.under * 0.5);
                if !item.windows.is_empty() {
                    c.dot(x, y, (m.icon * 0.045).max(1.5 * s), fade(theme.dot, shown * (1.0 - item.call.x.clamp(0.0, 1.0))));
                }
                if item.call.x > 0.01 {
                    self.light(c, x, y - m.icon * 0.02, item);
                }
            }
            let a = self.numbers.x.max(0.0);
            for (n, i) in self.numbered().enumerate().filter(|_| a > 0.01) {
                // On the upper left corner of the icon.
                let (r, size) = (self.spot(i), (self.icon * 0.27).max(8.0 * s) * a);
                let (x, y) = (r.x + r.w * 0.10, r.y + r.w * 0.08);
                c.dot(x, y, size + s, fade(theme.label, a.min(1.0)));
                c.dot(x, y, size, fade(theme.accent, a.min(1.0)));
                let digit = Rect::new(x - size, y - size, 2.0 * size, 2.0 * size - 0.5 * s);
                c.text(&((n + 1) % 10).to_string(), digit, size * 1.35, true, Align::Center, fade(theme.on_accent, a.min(1.0)));
            }
            if let (Some(d), Some(r)) = (&self.drag, self.dragged()) {
                self.icon(c, &self.items[d.i], r, if d.out { 0.55 } else { 0.95 }, theme, settings.tiles);
            }
            if (settings.labels || self.drag.is_some()) && self.tip.x > 0.01 {
                self.label(c, theme);
            }
        })
    }

    fn icon(&self, c: &Canvas, item: &Item, r: Rect, opacity: f32, theme: &Theme, tiles: bool) {
        let radius = r.w * 0.235;
        if matches!(item.kind, Kind::Moon | Kind::Bin) {
            // On a tile of night sky.
            let line = (r.w * 0.022).max(1.0);
            c.fill_gradient(r.grow(-r.w * 0.04), radius, fade(rgb(0x2A241B), opacity), fade(rgb(0x0C0A08), opacity));
            c.outline(r.grow(-r.w * 0.04), radius, line, fade(AMBER, 0.45 * opacity));
            if item.kind == Kind::Bin {
                return bin(c, r, self.bin_full, opacity);
            }
            c.moon(r.cx() - r.w * 0.02, r.cy() + r.w * 0.01, r.w * 0.27, fade(CREAM, opacity), fade(GOLD, opacity));
            c.dot(r.cx() + r.w * 0.20, r.cy() - r.w * 0.17, r.w * 0.026, fade(CREAM, opacity));
            return;
        }
        let Some(bitmap) = &item.bitmap else { return };
        if tiles {
            let tile = r.grow(-r.w * 0.04);
            c.fill(tile, radius, fade(theme.tile, opacity));
            if theme.dark {
                c.outline(tile, radius, (r.w * 0.02).max(1.0), fade(AMBER, 0.22 * opacity));
            }
            c.image(bitmap, r.grow(-r.w * 0.17), opacity);
        } else {
            c.image(bitmap, r, opacity);
        }
    }

    /// The dot of an open app becomes a line that glows. Gold in every theme.
    fn light(&self, c: &Canvas, x: f32, y: f32, item: &Item) {
        let a = item.call.x.clamp(0.0, 1.0) * item.grow.x.clamp(0.0, 1.0);
        let (w, h) = (self.icon * (0.10 + 0.30 * a), (self.icon * 0.08).max(2.0 * self.m.s));
        let line = Rect::new(x - w / 2.0, y - h / 2.0, w, h);
        for ring in 1..=12 {
            // Fades out to the edge.
            let r = line.grow(ring as f32 * self.icon * 0.0135);
            c.fill(r, r.h / 2.0, fade(GOLD, 0.075 * a * (1.0 - ring as f32 / 13.0)));
        }
        c.fill(line, h / 2.0, fade(GOLD, a));
    }

    fn label(&self, c: &Canvas, theme: &Theme) {
        let (place, s) = (self.dragged().or_else(|| self.pointed().map(|i| self.spot(i))), self.m.s);
        let (Some(icon), a) = (place, self.tip.x.clamp(0.0, 1.0)) else { return };
        let size = 12.5 * s;
        let w = (c.gfx.text_width(&self.tip_text, size, true) + 22.0 * s).min(280.0 * s).ceil();
        let h = 26.0 * s;
        let x = (icon.cx() - w / 2.0).clamp(4.0 * s, (self.m.width - w - 4.0 * s).max(4.0 * s)).round();
        let r = Rect::new(x, (icon.y - h - 9.0 * s + (1.0 - a) * 4.0 * s).max(0.0).round(), w, h);
        c.fill(r, 9.0 * s, fade(theme.label, a));
        c.outline(r, 9.0 * s, s.max(1.0), fade(theme.rim, 0.45 * a));
        let inner = Rect::new(r.x + 10.0 * s, r.y - 0.5 * s, r.w - 20.0 * s, r.h);
        c.text(&self.tip_text, inner, size, true, Align::Center, fade(theme.label_text, a));
    }
}

/// The Recycle Bin in gold: a can with a lid, or with paper in it.
fn bin(c: &Canvas, r: Rect, full: bool, opacity: f32) {
    let w = r.w;
    let at = |x: f32, y: f32, wide: f32, high: f32| Rect::new(r.cx() + x * w, r.cy() + y * w, wide * w, high * w);
    let (cream, gold, dark) = (fade(CREAM, opacity), fade(GOLD, opacity), fade(rgb(0x1A140B), 0.55 * opacity));
    if full {
        c.dot(r.cx() - 0.075 * w, r.cy() - 0.13 * w, 0.085 * w, fade(rgb(0xFFF6E6), opacity));
        c.dot(r.cx() + 0.085 * w, r.cy() - 0.15 * w, 0.075 * w, cream);
        c.dot(r.cx() + 0.01 * w, r.cy() - 0.21 * w, 0.07 * w, fade(rgb(0xFFF1D8), opacity));
    } else {
        c.fill(at(-0.06, -0.245, 0.12, 0.05), 0.02 * w, gold);
        c.fill(at(-0.21, -0.205, 0.42, 0.055), 0.025 * w, cream);
    }
    c.fill_gradient(at(-0.165, -0.115, 0.33, 0.355), 0.05 * w, cream, gold);
    for x in [-0.085, 0.0, 0.085] {
        c.fill(at(x - 0.012, -0.05, 0.024, 0.22), 0.012 * w, dark);
    }
}

/// For apps that are open but not pinned: the same app, not just the same program.
fn same_app(p: &Pin, id: &Id) -> bool {
    p.path == apps::from_window(id).path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(name: &str) -> Pin {
        Pin { name: name.into(), path: format!("{name}.lnk"), exe: format!("C:\\{name}.exe"), app_id: String::new() }
    }
    fn win(hwnd: isize, name: &str) -> Win {
        let id = Id { exe: format!("C:\\{name}.exe"), app_id: String::new() };
        Win { hwnd, id }
    }
    fn dock() -> Dock {
        Dock::new(Metrics::new(&Settings::default(), 1.0, 1366.0))
    }
    fn names(d: &Dock) -> Vec<String> {
        let show = |i: &Item| match i.kind {
            Kind::Rule => "|".to_string(),
            Kind::Moon => "moon".to_string(),
            Kind::Bin => "bin".to_string(),
            Kind::App => i.pin.path.trim_start_matches("C:\\").split('.').next().unwrap().to_string(),
        };
        d.items.iter().filter(|i| i.grow.to > 0.0).map(show).collect()
    }

    #[test]
    fn open_apps_join_their_pin_or_go_to_the_end() {
        let mut d = dock();
        d.sync(&[pin("a"), pin("b")], &[win(1, "b"), win(2, "x"), win(3, "b")]);
        assert_eq!(names(&d), ["moon", "a", "b", "|", "x"]);
        assert_eq!(d.items[2].windows, [1, 3]);
    }

    #[test]
    fn a_calling_app_gets_a_dot() {
        let (mut d, mut c) = (dock(), calls::Calls::default());
        d.sync(&[pin("a"), pin("b")], &[win(1, "b")]);
        assert!(!d.heed(&c));
        c.look(&[(1, 5)], 0);
        assert!(d.heed(&c) && !d.heed(&c));
        assert_eq!((d.items[1].call.to, d.items[2].call.to), (0.0, 1.0));
        assert_eq!((d.items[1].words(), d.items[2].words()), ("a".into(), "b  (5)".into()));
        c.look(&[(1, 6)], 0);
        assert!(d.heed(&c));
        c.look(&[(1, 6)], 1);
        assert!(d.heed(&c));
        assert_eq!((d.items[2].call.to, d.items[2].words()), (0.0, "b".into()));
    }

    #[test]
    fn numbers_go_from_left_to_right() {
        let mut d = dock();
        d.show_bin = true;
        d.sync(&[pin("a"), pin("b")], &[win(1, "x")]);
        let found: Vec<_> = d.numbered().map(|i| d.items[i].pin.exe.clone()).collect();
        assert_eq!(found, [r"C:\a.exe", r"C:\b.exe", r"C:\x.exe"]);
        let many: Vec<Pin> = (0..14).map(|i| pin(&i.to_string())).collect();
        d.sync(&many, &[]);
        assert_eq!(d.numbered().count(), 10);
    }

    #[test]
    fn order_stays_when_another_window_comes_to_the_front() {
        let mut d = dock();
        d.sync(&[], &[win(1, "x"), win(2, "y")]);
        d.sync(&[], &[win(2, "y"), win(1, "x"), win(3, "z")]);
        assert_eq!(names(&d), ["moon", "|", "x", "y", "z"]);
    }

    #[test]
    fn closed_apps_shrink_away() {
        let mut d = dock();
        d.sync(&[pin("a")], &[win(1, "x")]);
        d.sync(&[pin("a")], &[]);
        assert_eq!(names(&d), ["moon", "a"]);
        assert_eq!(d.items.len(), 4);
        (0..120).for_each(|_| d.step(1.0 / 60.0));
        assert_eq!(d.items.len(), 2);
        assert!(!d.moving() || d.slide.moving());
    }

    #[test]
    fn icons_are_asked_for_once() {
        let mut d = dock();
        assert_eq!(d.sync(&[pin("a")], &[win(1, "x")]).len(), 2);
        assert_eq!(d.sync(&[pin("a")], &[win(1, "x"), win(2, "y")]).len(), 1);
        assert!(d.sync(&[pin("a")], &[win(1, "x")]).is_empty());
    }

    #[test]
    fn a_press_survives_a_change_in_the_row() {
        let mut d = dock();
        d.sync(&[pin("a"), pin("b")], &[]);
        d.pressed = Some(2);
        d.sync(&[pin("b")], &[win(1, "x")]);
        assert_eq!(d.items[d.pressed.unwrap()].pin.path, "b.lnk");
    }

    #[test]
    fn many_apps_still_fit_on_the_screen() {
        let mut d = dock();
        let pins: Vec<Pin> = (0..60).map(|i| pin(&format!("p{i}"))).collect();
        d.gain = 1.0;
        d.sync(&pins, &[]);
        d.hover.jump(1.0);
        for x in [20.0, 683.0, 1340.0] {
            d.cursor.jump(x);
            d.layout();
            assert!(d.bar.x >= 0.0 && d.bar.right() <= 1366.0, "{:?}", d.bar);
        }
    }

    fn drag(d: &mut Dock, i: usize, to: usize) {
        d.layout();
        let x = d.placed[to].x + d.placed[to].w / 2.0;
        d.cursor.jump(x);
        d.grab(i);
        let over = if to > i { 1.0 } else { -1.0 };
        d.drag_to(x + over, d.bar.cy());
    }

    #[test]
    fn dragging_changes_the_order() {
        let mut d = dock();
        d.show_bin = true;
        d.sync(&[pin("a"), pin("b"), pin("c")], &[win(1, "x")]);
        assert_eq!(names(&d), ["moon", "a", "b", "c", "|", "x", "bin"]);
        drag(&mut d, 1, 3);
        assert_eq!(names(&d), ["moon", "b", "c", "a", "|", "x", "bin"]);
        let pins = d.release().unwrap();
        assert_eq!(pins, [pin("b"), pin("c"), pin("a")]);
        d.sync(&pins, &[win(1, "x")]);
        assert_eq!(names(&d), ["moon", "b", "c", "a", "|", "x", "bin"]);
    }

    #[test]
    fn pinned_apps_stay_between_the_moon_and_the_line() {
        let mut d = dock();
        d.show_bin = true;
        d.sync(&[pin("a"), pin("b")], &[win(1, "x")]);
        drag(&mut d, 1, 6 - 1);
        assert_eq!(names(&d), ["moon", "b", "a", "|", "x", "bin"]);
        d.release();
        drag(&mut d, 2, 0);
        assert_eq!(names(&d), ["moon", "a", "b", "|", "x", "bin"]);
    }

    #[test]
    fn an_open_app_is_pinned_by_dragging_it_over_the_line() {
        let mut d = dock();
        d.sync(&[pin("a"), pin("b")], &[win(1, "x")]);
        drag(&mut d, 4, 2);
        let pins = d.release().unwrap();
        assert_eq!(pins.iter().map(|p| p.exe.as_str()).collect::<Vec<_>>(), ["C:\\a.exe", "C:\\x.exe", "C:\\b.exe"]);
    }

    #[test]
    fn pulling_an_icon_off_removes_it() {
        let mut d = dock();
        d.sync(&[pin("a"), pin("b")], &[]);
        d.layout();
        d.grab(1);
        d.drag_to(600.0, d.bar.y - 60.0);
        assert!(d.drag.as_ref().unwrap().out);
        // Thought better of it, then did it anyway.
        d.drag_to(600.0, d.bar.cy());
        assert!(!d.drag.as_ref().unwrap().out);
        d.drag_to(600.0, d.bar.y - 60.0);
        assert_eq!(d.release().unwrap(), [pin("b")]);
    }

    #[test]
    fn hops_until_the_window_is_there() {
        let mut d = dock();
        d.sync(&[pin("a")], &[]);
        d.start_hop(1);
        (0..60).for_each(|_| d.step(1.0 / 60.0));
        assert!(d.items[1].hop.is_some());
        d.sync(&[pin("a")], &[win(1, "a")]);
        (0..40).for_each(|_| d.step(1.0 / 60.0));
        assert!(d.items[1].hop.is_none());
    }
}
