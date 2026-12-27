//! The control centre: hangs down from the arrow in the menu bar, with the
//! switches of the PC, two sliders, and the icons that Windows hides.

use crate::gfx::*;
use crate::picture::{Backdrop, Image};
use crate::sheet::Sheet;
use crate::system::{self, Order};
use crate::theme::*;
use crate::tray::{self, Click};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// All in units, from the corner of the panel.
const WIDTH: f32 = 344.0;
const PAD: f32 = 14.0;
const GAP: f32 = 10.0;
const HALF: f32 = (WIDTH - 2.0 * PAD - GAP) / 2.0;
/// The two large tiles, the four small ones, a slider, and the lowest row.
const BIG: f32 = 112.0;
const SMALL: f32 = 60.0;
const SLIDER: f32 = 38.0;
const FOOT: f32 = 46.0;
/// The icons of other apps.
const HEAD: f32 = 26.0;
const COLUMNS: usize = 8;
const CELL: f32 = (WIDTH - 2.0 * PAD) / COLUMNS as f32;
const MOST_ROWS: usize = 4;
/// Around the panel, for its shadow, and above it for the tip.
const MARGIN: f32 = 22.0;
const ABOVE: f32 = 13.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// The round switch, and the words next to it.
    Wifi,
    WifiPage,
    Bluetooth,
    BluetoothPage,
    Back,
    Play,
    Next,
    Dark,
    Awake,
    Night,
    Shot,
    Bright,
    /// The speaker on the slider, and the slider.
    Mute,
    Sound,
    Tray(usize),
    Settings,
    Lock,
}

/// An icon of another app.
#[derive(Clone)]
pub struct Tile {
    pub name: String,
    pub bitmap: Option<ID2D1Bitmap1>,
    /// Its width in pixels.
    pub wide: f32,
}

/// What the panel shows.
#[derive(Clone, Default)]
pub struct Shown {
    pub system: system::State,
    /// None without speakers.
    pub volume: Option<f32>,
    pub battery: Option<(u8, bool)>,
    /// The PC is kept from going to sleep.
    pub awake: bool,
    pub tray: Vec<Tile>,
}

#[derive(Default)]
pub struct State {
    pub shown: Shown,
    hover: Option<Spot>,
    /// The slider that is held.
    grip: Option<Spot>,
    /// Where the arrow is that it hangs from.
    pub tail: f32,
}

/// Everything that can be clicked, and the height of the panel.
fn lay_out(shown: &Shown) -> (Vec<(Spot, Rect)>, f32) {
    let mut list = Vec::new();
    let right = PAD + HALF + GAP;
    let mut y = PAD;
    for (i, [switch, page]) in [[Spot::Wifi, Spot::WifiPage], [Spot::Bluetooth, Spot::BluetoothPage]].into_iter().enumerate() {
        let top = y + 12.0 + i as f32 * 47.0;
        list.push((switch, Rect::new(PAD + 11.0, top + 2.0, 37.0, 37.0)));
        list.push((page, Rect::new(PAD + 52.0, top, HALF - 58.0, 41.0)));
    }
    for (i, spot) in [Spot::Back, Spot::Play, Spot::Next].into_iter().enumerate() {
        list.push((spot, Rect::new(right + HALF / 2.0 - 57.0 + i as f32 * 40.0, y + BIG - 45.0, 34.0, 34.0)));
    }
    y += BIG + GAP;
    let wide = (WIDTH - 2.0 * PAD - 3.0 * GAP) / 4.0;
    for (i, spot) in [Spot::Dark, Spot::Awake, Spot::Night, Spot::Shot].into_iter().enumerate() {
        list.push((spot, Rect::new(PAD + i as f32 * (wide + GAP), y, wide, SMALL)));
    }
    y += SMALL + GAP;
    let slider = |y| Rect::new(PAD, y, WIDTH - 2.0 * PAD, SLIDER);
    if shown.system.brightness.is_some() {
        list.push((Spot::Bright, slider(y)));
        y += SLIDER + GAP;
    }
    if shown.volume.is_some() {
        // First, as it lies on the slider.
        list.push((Spot::Mute, Rect { w: 38.0, ..slider(y) }));
        list.push((Spot::Sound, slider(y)));
        y += SLIDER + GAP;
    }
    let n = shown.tray.len().min(COLUMNS * MOST_ROWS);
    if n > 0 {
        for i in 0..n {
            let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
            list.push((Spot::Tray(i), Rect::new(PAD + column * CELL, y + HEAD + row * CELL, CELL, CELL)));
        }
        y += HEAD + n.div_ceil(COLUMNS) as f32 * CELL;
    }
    for (i, spot) in [Spot::Lock, Spot::Settings].into_iter().enumerate() {
        list.push((spot, Rect::new(WIDTH - PAD - 34.0 - i as f32 * 38.0, y + 6.0, 34.0, 34.0)));
    }
    (list, y + FOOT)
}

impl State {
    pub fn new(shown: Shown, tail: f32) -> Self {
        Self { shown, tail, ..Default::default() }
    }

    fn under(&self, x: f32, y: f32) -> Option<Spot> {
        lay_out(&self.shown).0.into_iter().find(|s| s.1.has(x, y)).map(|s| s.0)
    }

    /// The value of the slider under `x`.
    fn value(x: f32) -> f32 {
        ((x - PAD) / (WIDTH - 2.0 * PAD)).clamp(0.0, 1.0)
    }

    /// News, but not about what the user holds right now.
    pub fn take(&mut self, system: system::State) -> bool {
        let brightness = if self.grip == Some(Spot::Bright) { self.shown.system.brightness } else { system.brightness };
        let new = system::State { brightness, ..system };
        std::mem::replace(&mut self.shown.system, new.clone()) != new
    }

    /// Moves a slider.
    fn slide(&mut self, spot: Spot, value: f32) -> Act {
        if spot == Spot::Bright {
            let b = (value * 100.0).round().clamp(5.0, 100.0) as u8;
            let old = self.shown.system.brightness.replace(b);
            return if old == Some(b) { Act::Nothing } else { Act::Order(Order::Brightness(b)) };
        }
        self.shown.volume = Some(value);
        Act::Volume(value)
    }

    /// What a click does. Switches turn over at once, as the PC takes a moment.
    fn click(&mut self, spot: Spot) -> Act {
        let now = &mut self.shown.system;
        let flip = |on: &mut Option<bool>, order: fn(bool) -> Order, page| match on {
            Some(on) => {
                *on = !*on;
                Act::Order(order(*on))
            }
            None => Act::Open(page),
        };
        match spot {
            Spot::Wifi => flip(&mut now.wifi, Order::Wifi, WIFI),
            Spot::WifiPage => Act::Open(WIFI),
            Spot::Bluetooth => flip(&mut now.bluetooth, Order::Bluetooth, BLUETOOTH),
            Spot::BluetoothPage => Act::Open(BLUETOOTH),
            Spot::Back | Spot::Play | Spot::Next => {
                let Some(p) = &mut now.playing else { return Act::Nothing };
                Act::Order(match spot {
                    Spot::Back => Order::Back,
                    Spot::Next => Order::Next,
                    _ => {
                        p.on = !p.on;
                        Order::PlayPause
                    }
                })
            }
            Spot::Dark => {
                now.dark = !now.dark;
                Act::Order(Order::Dark(now.dark))
            }
            Spot::Awake => Act::Awake,
            // Windows has no way in for other apps.
            Spot::Night => Act::Open("ms-settings:nightlight"),
            Spot::Shot => Act::Shot,
            Spot::Mute => Act::Mute,
            Spot::Bright | Spot::Sound => Act::Nothing,
            Spot::Tray(i) => Act::Tray(i, Click::Left),
            Spot::Settings => Act::Open("ms-settings:"),
            Spot::Lock => Act::Lock,
        }
    }

    /// The lowest row says what the cursor is on.
    fn words(&self) -> String {
        let shown = &self.shown;
        match self.hover {
            Some(Spot::Tray(i)) => shown.tray.get(i).map(|t| t.name.clone()).unwrap_or_default(),
            Some(Spot::Wifi | Spot::Bluetooth) => "Switch it on or off".into(),
            Some(Spot::WifiPage) => "Choose a network".into(),
            Some(Spot::BluetoothPage) => "Choose a device".into(),
            Some(Spot::Awake) => "No sleep while this is on".into(),
            Some(Spot::Night) => "Opens its page in the settings".into(),
            Some(Spot::Shot) => "Pick a part of the screen".into(),
            Some(Spot::Mute) => "Sound on or off".into(),
            Some(Spot::Bright) => format!("Brightness {}%", shown.system.brightness.unwrap_or(0)),
            Some(Spot::Sound) => format!("Sound {:.0}%", shown.volume.unwrap_or(0.0) * 100.0),
            Some(Spot::Settings) => "Windows settings".into(),
            Some(Spot::Lock) => "Lock".into(),
            _ => match shown.battery {
                Some((p, true)) => format!("Battery {p}%, charging"),
                Some((p, false)) => format!("Battery {p}%"),
                None => String::new(),
            },
        }
    }
}

const WIFI: &str = "ms-settings:network-wifi";
const BLUETOOTH: &str = "ms-settings:bluetooth";

/// Size of the picture in units, with room for all that can come.
pub fn outside() -> (f32, f32) {
    let most = PAD + BIG + SMALL + 2.0 * SLIDER + 4.0 * GAP + HEAD + MOST_ROWS as f32 * CELL + FOOT;
    (WIDTH + 2.0 * MARGIN, ABOVE + most + MARGIN)
}

pub fn paint(gfx: &Gfx, to: &Surface, s: f32, scene: &Scene, (theme, glass): (&Theme, f32), state: &State) -> Result<()> {
    let px = |r: Rect| Rect::new(((r.x + MARGIN) * s).round(), ((r.y + ABOVE) * s).round(), (r.w * s).round(), (r.h * s).round());
    let shown = &state.shown;
    let (spots, height) = lay_out(shown);
    let all = px(Rect::new(0.0, 0.0, WIDTH, height));
    to.clear(gfx, [0.0; 4]);
    // As much colour as in the launcher.
    let strength = (theme.tint_range.0 + (theme.tint_range.1 - theme.tint_range.0) * glass).max(if theme.dark { 0.80 } else { 0.74 });
    let slab = Glass {
        view: [to.width as f32, to.height as f32],
        scale: s,
        radius: 22.0 * s,
        slab: [all.cx(), all.cy(), all.w / 2.0, all.h / 2.0],
        tint: fade(theme.tint, strength),
        rim: theme.rim,
        halo: theme.halo,
        opacity: 1.0,
        shadow: theme.shadow,
        bend: 26.0,
        // Upwards.
        tail: -(state.tail + MARGIN) * s,
        ..Default::default()
    };
    to.glass(gfx, &slab, scene);
    to.draw(gfx, |c| {
        let (text, dim) = (theme.text, if theme.dark { theme.dim } else { fade(theme.text, 0.72) });
        let (tile, edge) = (fade(theme.text, 0.07), fade(theme.accent, 0.16));
        let line = s.round().max(1.0);
        let card = |r: Rect| {
            c.fill(px(r), 16.0 * s, tile);
            c.outline(px(r), 16.0 * s, line, edge);
        };
        card(Rect::new(PAD, PAD, HALF, BIG));
        let media = Rect::new(PAD + HALF + GAP, PAD, HALF, BIG);
        card(media);
        let (title, artist) = match &shown.system.playing {
            Some(p) => (p.title.as_str(), p.artist.as_str()),
            None => ("Nothing playing", ""),
        };
        let part = |y: f32, h: f32| px(Rect::new(media.x + 12.0, media.y + y, media.w - 24.0, h));
        let there = shown.system.playing.is_some();
        c.text(title, part(12.0, 20.0), 13.0 * s, there, Align::Center, if there { text } else { dim });
        c.text(artist, part(32.0, 18.0), 11.5 * s, false, Align::Center, dim);

        // A slider of which the left part is filled.
        let slider = |r: Rect, value: f32, symbol: &str, hover: bool| {
            let r = px(r);
            c.fill(r, 13.0 * s, fade(theme.text, if hover { 0.13 } else { 0.09 }));
            c.clip(Rect { w: (r.w * value).round(), ..r }, || c.fill(r, 13.0 * s, theme.accent));
            let on = value * r.w > 26.0 * s;
            c.symbol(symbol, Rect { w: 38.0 * s, ..r }, 16.0 * s, if on { theme.on_accent } else { text });
            c.outline(r, 13.0 * s, line, edge);
        };
        for (spot, r) in &spots {
            let (r, hover) = (*r, state.hover == Some(*spot));
            let switch = |on: Option<bool>, symbol| {
                let q = px(r);
                let lit = on == Some(true);
                c.fill(q, q.w / 2.0, if lit { theme.accent } else { fade(theme.text, if hover { 0.18 } else { 0.11 }) });
                let ink = if lit { theme.on_accent } else { fade(text, if on.is_some() { 0.9 } else { 0.3 }) };
                c.symbol(symbol, q, 16.0 * s, ink);
            };
            let name = |name, on: Option<bool>| {
                if hover {
                    c.fill(px(r), 9.0 * s, tile);
                }
                let words = match on {
                    Some(true) => "On",
                    Some(false) => "Off",
                    None => "Not there",
                };
                c.text(name, px(Rect::new(r.x + 6.0, r.y + 3.0, r.w - 8.0, 19.0)), 13.0 * s, true, Align::Left, text);
                c.text(words, px(Rect::new(r.x + 6.0, r.y + 20.0, r.w - 8.0, 17.0)), 11.5 * s, false, Align::Left, dim);
            };
            let small = |on: bool, symbol, name| {
                let q = px(r);
                c.fill(q, 14.0 * s, if on { theme.accent } else { fade(theme.text, if hover { 0.14 } else { 0.07 }) });
                c.outline(q, 14.0 * s, line, edge);
                let ink = if on { theme.on_accent } else { text };
                c.symbol(symbol, px(Rect::new(r.x, r.y + 7.0, r.w, 28.0)), 17.0 * s, ink);
                c.text(name, px(Rect::new(r.x, r.y + 36.0, r.w, 17.0)), 10.5 * s, on, Align::Center, ink);
            };
            let button = |symbol, size: f32, on: bool| {
                if hover && on {
                    c.fill(px(r), 10.0 * s, fade(theme.accent, 0.26));
                }
                c.symbol(symbol, px(r), size * s, if on { text } else { fade(text, 0.25) });
            };
            match spot {
                Spot::Wifi => switch(shown.system.wifi, "\u{E701}"),
                Spot::WifiPage => name("Wi-Fi", shown.system.wifi),
                Spot::Bluetooth => switch(shown.system.bluetooth, "\u{E702}"),
                Spot::BluetoothPage => name("Bluetooth", shown.system.bluetooth),
                Spot::Back => button("\u{E892}", 15.0, there),
                Spot::Play => button(if shown.system.playing.as_ref().is_some_and(|p| p.on) { "\u{E769}" } else { "\u{E768}" }, 19.0, there),
                Spot::Next => button("\u{E893}", 15.0, there),
                Spot::Dark => small(shown.system.dark, "\u{E708}", "Dark mode"),
                Spot::Awake => small(shown.awake, "\u{EC32}", "Keep awake"),
                Spot::Night => small(false, "\u{F08C}", "Night light"),
                Spot::Shot => small(false, "\u{E7A8}", "Screenshot"),
                Spot::Bright => slider(r, shown.system.brightness.unwrap_or(0) as f32 / 100.0, "\u{E706}", hover),
                Spot::Sound => {
                    let v = shown.volume.unwrap_or(0.0);
                    let over = hover || state.hover == Some(Spot::Mute);
                    slider(r, v, crate::bar::speaker(v), over);
                }
                // Lies on the slider.
                Spot::Mute => {}
                Spot::Tray(i) => {
                    if hover {
                        c.fill(px(r.grow(-2.0)), 9.0 * s, fade(theme.accent, 0.26));
                    }
                    let t = &shown.tray[*i];
                    let q = px(r);
                    // In its own size where that fits, so it stays sharp.
                    let size = if (15.0 * s..=24.0 * s).contains(&t.wide) { t.wide } else { (18.0 * s).round() };
                    let at = Rect::new((q.cx() - size / 2.0).round(), (q.cy() - size / 2.0).round(), size, size);
                    match &t.bitmap {
                        Some(b) => c.image(b, at, 1.0),
                        None => c.fill(at, 4.0 * s, fade(theme.text, 0.2)),
                    }
                }
                Spot::Settings => button("\u{E713}", 16.0, true),
                Spot::Lock => button("\u{E72E}", 16.0, true),
            }
        }
        if let Some((_, first)) = spots.iter().find(|p| p.0 == Spot::Tray(0)) {
            let head = Rect::new(PAD + 6.0, first.y - HEAD, 240.0, HEAD);
            c.text("Running in the background", px(head), 11.5 * s, true, Align::Left, theme.accent);
        }
        let foot = Rect::new(PAD + 6.0, height - FOOT + 6.0, WIDTH - 2.0 * PAD - 90.0, 34.0);
        c.text(&state.words(), px(foot), 12.5 * s, false, Align::Left, dim);
    })
}

/// What the panel is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Close,
    Order(Order),
    Volume(f32),
    Mute,
    Awake,
    Open(&'static str),
    Shot,
    Lock,
    Tray(usize, Click),
}

pub struct Center {
    pub sheet: Sheet,
    pub state: State,
    pressed: Option<(Option<Spot>, i32)>,
    /// The icon that was clicked last, for a second click.
    clicked: Option<(usize, Instant)>,
}

/// The window, on the screen: below the bar, under the arrow at `x`.
pub fn place(x: i32, top: i32, screen: RECT, s: f32) -> RECT {
    let (w, h) = outside();
    let (w, h) = ((w * s).ceil() as i32, (h * s).ceil() as i32);
    let left = (x - w / 2).min(screen.right - w).max(screen.left);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Icons of other apps, ready to be drawn.
pub fn tiles(icons: &[tray::Icon], bitmap: impl Fn(&Image) -> Option<ID2D1Bitmap1>) -> Vec<Tile> {
    let tile = |i: &tray::Icon| Tile {
        name: i.name.clone(),
        bitmap: i.image.as_ref().and_then(&bitmap),
        wide: i.image.as_ref().map_or(0.0, |p| p.width as f32),
    };
    icons.iter().map(tile).collect()
}

impl Center {
    pub fn new(
        gfx: &Gfx,
        class: (PCWSTR, HINSTANCE),
        (x, at): (i32, RECT),
        s: f32,
        behind: Result<Backdrop>,
        theme: &Theme,
        shown: Shown,
    ) -> Result<Self> {
        let sheet = Sheet::new(gfx, class, w!("LwkDock control centre"), at, s, behind, theme)?;
        // Not where the corner is round.
        let tail = ((x - at.left) as f32 / s - MARGIN).clamp(36.0, WIDTH - 36.0);
        Ok(Self { sheet, state: State::new(shown, tail), pressed: None, clicked: None })
    }

    pub fn draw(&mut self, gfx: &Gfx, theme: (&Theme, f32), dt: f32) -> Result<()> {
        let sheet = &mut self.sheet;
        if std::mem::take(&mut sheet.dirty) {
            paint(gfx, &sheet.surface, sheet.s, &sheet.scene, theme, &self.state)?;
            sheet.surface.present()?;
        }
        let from = ((self.state.tail + MARGIN) * sheet.s, 0.0);
        sheet.grow(gfx, from, dt)
    }

    fn inside(&self, x: i32, y: i32) -> (f32, f32) {
        let (at, s) = (self.sheet.at, self.sheet.s);
        ((x - at.left) as f32 / s - MARGIN, (y - at.top) as f32 / s - ABOVE)
    }

    /// Whether a place on the screen is on the panel itself.
    pub fn has(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.inside(x, y);
        Rect::new(0.0, 0.0, WIDTH, lay_out(&self.state.shown).1).has(x, y)
    }

    /// Whether a slider is held.
    pub fn held(&self) -> bool {
        self.state.grip.is_some()
    }

    pub fn let_go(&mut self) {
        (self.state.grip, self.pressed) = (None, None);
        self.sheet.dirty = true;
    }

    /// The mouse, at a place on the screen.
    pub fn mouse(&mut self, msg: u32, (px, py): (i32, i32)) -> Act {
        let (x, y) = self.inside(px, py);
        let under = self.state.under(x, y);
        match msg {
            WM_MOUSEMOVE => {
                if let Some(spot) = self.state.grip {
                    self.sheet.dirty = true;
                    return self.state.slide(spot, State::value(x));
                }
                // From the speaker on, the slider can be pulled too.
                if let Some((Some(Spot::Mute), from)) = self.pressed
                    && (px - from).abs() as f32 > 4.0 * self.sheet.s
                {
                    self.state.grip = Some(Spot::Sound);
                }
                self.sheet.dirty |= self.state.hover != under;
                self.state.hover = under;
            }
            WM_LBUTTONDOWN => {
                self.pressed = Some((under, px));
                self.sheet.dirty = true;
                if let Some(spot @ (Spot::Bright | Spot::Sound)) = under {
                    self.state.grip = Some(spot);
                    return self.state.slide(spot, State::value(x));
                }
            }
            WM_LBUTTONUP => {
                self.sheet.dirty = true;
                let pressed = self.pressed.take();
                if self.state.grip.take().is_some() {
                    return Act::Nothing;
                }
                if !self.has(px, py) {
                    return Act::Close;
                }
                let Some(spot) = under.filter(|_| pressed.is_some_and(|p| p.0 == under)) else { return Act::Nothing };
                if let Spot::Tray(i) = spot {
                    let quick = |t: Instant| t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128;
                    if self.clicked.take().is_some_and(|c| c.0 == i && quick(c.1)) {
                        return Act::Tray(i, Click::Double);
                    }
                    self.clicked = Some((i, Instant::now()));
                }
                return self.state.click(spot);
            }
            WM_RBUTTONUP => {
                if let Some(Spot::Tray(i)) = under {
                    return Act::Tray(i, Click::Right);
                }
            }
            WM_MOUSELEAVE => {
                self.sheet.dirty |= self.state.hover.is_some();
                self.state.hover = None;
            }
            _ => {}
        }
        Act::Nothing
    }

    pub fn wheel(&mut self, turned: f32) -> Act {
        self.sheet.dirty = true;
        let shown = &self.state.shown;
        match self.state.hover {
            Some(Spot::Bright) => {
                let now = shown.system.brightness.unwrap_or(0) as f32 / 100.0;
                self.state.slide(Spot::Bright, now + turned * 0.05)
            }
            Some(Spot::Sound | Spot::Mute) => {
                let now = shown.volume.unwrap_or(0.0);
                self.state.slide(Spot::Sound, (now + turned * 0.04).clamp(0.0, 1.0))
            }
            _ => Act::Nothing,
        }
    }
}

const WM_MOUSELEAVE: u32 = windows::Win32::UI::Controls::WM_MOUSELEAVE;

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(icons: usize) -> Shown {
        let system = system::State { wifi: Some(true), brightness: Some(40), ..Default::default() };
        let tile = |i| Tile { name: format!("App {i}"), bitmap: None, wide: 16.0 };
        Shown { system, volume: Some(0.5), tray: (0..icons).map(tile).collect(), ..Default::default() }
    }

    #[test]
    fn nothing_overlaps_and_all_fits() {
        for icons in [0, 1, 8, 9, 32, 50] {
            let (spots, height) = lay_out(&shown(icons));
            assert!(ABOVE + height + MARGIN <= outside().1 + 0.01, "{icons} icons");
            for (i, a) in spots.iter().enumerate() {
                assert!(a.1.x >= PAD && a.1.right() <= WIDTH - PAD + 0.01 && a.1.y >= PAD && a.1.bottom() < height, "{a:?}");
                for b in &spots[i + 1..] {
                    let apart = a.1.right() <= b.1.x + 0.01 || b.1.right() <= a.1.x + 0.01 || a.1.bottom() <= b.1.y + 0.01 || b.1.bottom() <= a.1.y + 0.01;
                    assert!(apart || a.0 == Spot::Mute, "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn what_is_missing_takes_no_room() {
        let all = lay_out(&shown(3)).1;
        let mut less = shown(3);
        (less.volume, less.system.brightness) = (None, None);
        assert!((all - lay_out(&less).1 - 2.0 * (SLIDER + GAP)).abs() < 0.01);
        assert!(!lay_out(&less).0.iter().any(|s| matches!(s.0, Spot::Bright | Spot::Sound | Spot::Mute)));
    }

    #[test]
    fn switches_turn_over_at_once() {
        let mut s = State::new(shown(2), 100.0);
        assert_eq!(s.click(Spot::Wifi), Act::Order(Order::Wifi(false)));
        assert_eq!(s.shown.system.wifi, Some(false));
        assert_eq!(s.click(Spot::Bluetooth), Act::Open(BLUETOOTH), "there is none");
        assert_eq!(s.click(Spot::Play), Act::Nothing, "nothing plays");
        assert_eq!(s.click(Spot::Tray(1)), Act::Tray(1, Click::Left));
    }

    #[test]
    fn a_held_slider_is_not_pulled_back() {
        let mut s = State::new(shown(0), 100.0);
        s.grip = Some(Spot::Bright);
        assert_eq!(s.slide(Spot::Bright, 0.7), Act::Order(Order::Brightness(70)));
        assert_eq!(s.slide(Spot::Bright, 0.701), Act::Nothing);
        assert_eq!(s.slide(Spot::Bright, 0.0), Act::Order(Order::Brightness(5)), "never black");
        s.take(system::State { brightness: Some(40), ..Default::default() });
        assert_eq!(s.shown.system.brightness, Some(5));
        s.grip = None;
        s.take(system::State { brightness: Some(40), ..Default::default() });
        assert_eq!(s.shown.system.brightness, Some(40));
        assert_eq!((State::value(0.0), State::value(WIDTH / 2.0), State::value(WIDTH)), (0.0, 0.5, 1.0));
    }

    #[test]
    fn it_hangs_below_the_arrow() {
        let screen = RECT { left: 0, top: 0, right: 1366, bottom: 768 };
        let r = place(1200, 34, screen, 1.0);
        assert!(r.right == 1366 && r.top == 34 && r.bottom <= 768, "{r:?}");
        assert!(place(700, 34, screen, 1.0).left < 700);
    }
}
