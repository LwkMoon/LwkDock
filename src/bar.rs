//! The menu bar at the top of the screen: the app in front on the left, and
//! network, volume, battery and time on the right.

use crate::gfx::*;
use crate::status::{Network, Status};
use crate::theme::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Moon,
    /// The arrow that opens the control centre.
    Center,
    Network,
    Sound,
    Battery,
    Clock,
}

/// What the bar shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub app: String,
    pub title: String,
    pub status: Status,
    /// None without speakers.
    pub volume: Option<f32>,
    pub clock: String,
    /// The control centre is open.
    pub open: bool,
}

// Symbols of Segoe MDL2 Assets, which is in Windows 10 and 11.
const UP: &str = "\u{E70E}";
const DOWN: &str = "\u{E70D}";
const CABLE: &str = "\u{E839}";
const OFFLINE: &str = "\u{EB55}";
const MUTE: &str = "\u{E74F}";

fn wifi(signal: u32) -> &'static str {
    match signal {
        0..=25 => "\u{E872}",
        26..=50 => "\u{E873}",
        51..=75 => "\u{E874}",
        _ => "\u{E701}",
    }
}

pub fn speaker(level: f32) -> &'static str {
    match (level * 100.0).round() as u32 {
        0 => MUTE,
        1..=33 => "\u{E993}",
        34..=66 => "\u{E994}",
        _ => "\u{E995}",
    }
}

/// The battery symbols run from empty to full in ten steps, with full apart.
fn battery(percent: u8, charging: bool) -> String {
    let step = (percent as u32 + 5) / 10;
    let c = match (charging, step.min(10)) {
        (false, 10) => 0xE83F,
        (false, n) => 0xE850 + n,
        (true, 10) => 0xEA93,
        (true, n) => 0xE85A + n,
    };
    char::from_u32(c).map(String::from).unwrap_or_default()
}

/// Where everything lies, from the right end on.
fn lay_out(shown: &Shown, width: f32, height: f32, s: f32, text: impl Fn(&str, f32, bool) -> f32) -> Vec<(Spot, Rect)> {
    let mut list = vec![(Spot::Moon, Rect::new(6.0 * s, 0.0, 30.0 * s, height))];
    let mut x = width - 8.0 * s;
    let mut add = |spot, w: f32| {
        x -= w.round();
        list.push((spot, Rect::new(x, 0.0, w.round(), height)));
    };
    add(Spot::Clock, text(&shown.clock, 12.5 * s, true) + 16.0 * s);
    if let Some((percent, _)) = shown.status.battery {
        add(Spot::Battery, text(&format!("{percent}%"), 12.0 * s, false) + 38.0 * s);
    }
    if shown.volume.is_some() {
        add(Spot::Sound, 30.0 * s);
    }
    add(Spot::Network, 30.0 * s);
    add(Spot::Center, 26.0 * s);
    list
}

pub struct Bar {
    pub window: HWND,
    surface: Option<Surface>,
    pub at: RECT,
    s: f32,
    spots: Vec<(Spot, Rect)>,
    pub hover: Option<Spot>,
    pub shown: Shown,
    pub dirty: bool,
    wanted: bool,
    visible: bool,
}

impl Bar {
    /// `message` comes when Windows moves the bar.
    pub fn new(class: PCWSTR, instance: HINSTANCE, message: u32) -> Result<Self> {
        unsafe {
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
            let window = CreateWindowExW(ex, class, w!("LwkDock"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
            let mut data = data(window);
            data.uCallbackMessage = message;
            SHAppBarMessage(ABM_NEW, &mut data);
            Ok(Self {
                window,
                surface: None,
                at: RECT::default(),
                s: 1.0,
                spots: Vec::new(),
                hover: None,
                shown: Shown::default(),
                dirty: true,
                wanted: false,
                visible: false,
            })
        }
    }

    /// Takes its place at the top of a screen. Maximised windows start below it.
    /// Returns the strip it lies on, if that changed.
    pub fn place(&mut self, gfx: &Gfx, screen: RECT, s: f32) -> Result<Option<RECT>> {
        // With LwkNotch as high as it wants to be alone, so that windows below
        // the bar never send it away.
        let notch = unsafe { FindWindowW(w!("LwkNotchWindow"), None) }.ok();
        let height = (if notch.is_some() { 34.0 } else { 28.0 } * s).round() as i32;
        let mut data = data(self.window);
        data.uEdge = ABE_TOP;
        data.rc = RECT { bottom: screen.top + height, ..screen };
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            data.rc.bottom = data.rc.top + height;
            // Windows moves everything else about when this is called.
            if data.rc != self.at {
                SHAppBarMessage(ABM_SETPOS, &mut data);
            }
            let (r, w) = (data.rc, data.rc.right - data.rc.left);
            // Just below the notch, which hangs over the middle of the bar.
            SetWindowPos(self.window, Some(notch.unwrap_or(HWND_TOPMOST)), r.left, r.top, w, height, SWP_NOACTIVATE)?;
            self.dirty = true;
            if r == self.at && self.surface.is_some() && s == self.s {
                return Ok(None);
            }
            (self.at, self.s) = (r, s);
            self.surface = None;
            self.surface = Some(Surface::window(gfx, self.window, w as u32, height as u32)?);
        }
        Ok(Some(self.at))
    }

    /// After the graphics card was lost.
    pub fn forget_surface(&mut self) {
        self.surface = None;
    }

    /// Not before there is something to see on it.
    pub fn show(&mut self, on: bool) {
        self.wanted = on;
        let on = on && !self.spots.is_empty();
        if std::mem::replace(&mut self.visible, on) != on {
            unsafe {
                let _ = ShowWindow(self.window, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    pub fn set(&mut self, shown: Shown) {
        if shown != self.shown {
            self.shown = shown;
            self.dirty = true;
        }
    }

    pub fn under(&self, x: i32, y: i32) -> Option<Spot> {
        let (x, y) = ((x - self.at.left) as f32, (y - self.at.top) as f32);
        self.spots.iter().find(|s| s.1.has(x, y)).map(|s| s.0)
    }

    /// The middle of the arrow, and the lower edge of the bar.
    pub fn arrow(&self) -> Option<(i32, i32)> {
        let at = self.spots.iter().find(|s| s.0 == Spot::Center)?.1;
        Some((self.at.left + at.cx() as i32, self.at.bottom))
    }

    pub fn point(&mut self, at: Option<(i32, i32)>) {
        let hover = at.and_then(|(x, y)| self.under(x, y));
        self.dirty |= hover != self.hover;
        self.hover = hover;
    }

    pub fn draw(&mut self, gfx: &Gfx, scene: &Scene, bright: bool, theme: &Theme, glass: f32) -> Result<()> {
        self.dirty = false;
        let Some(surface) = &self.surface else { return Ok(()) };
        let (w, h) = (surface.width as f32, surface.height as f32);
        let before = self.arrow();
        self.spots = lay_out(&self.shown, w, h, self.s, |t, size, bold| gfx.text_width(t, size, bold));
        if self.arrow() != before {
            log!("arrow at {:?}", self.arrow());
        }
        paint(gfx, surface, self.s, &self.shown, &self.spots, self.hover, scene, bright, theme, glass)?;
        surface.present()?;
        self.show(self.wanted);
        Ok(())
    }
}

fn data(window: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: window, ..Default::default() }
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.surface = None;
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut data(self.window));
            let _ = DestroyWindow(self.window);
        }
    }
}

/// For pictures.
pub fn sample(gfx: &Gfx, to: &Surface, s: f32, shown: &Shown, behind: (&Scene, bool), theme: &Theme, glass: f32) -> Result<()> {
    let spots = lay_out(shown, to.width as f32, to.height as f32, s, |t, size, bold| gfx.text_width(t, size, bold));
    paint(gfx, to, s, shown, &spots, None, behind.0, behind.1, theme, glass)
}

#[allow(clippy::too_many_arguments)]
fn paint(
    gfx: &Gfx,
    to: &Surface,
    s: f32,
    shown: &Shown,
    spots: &[(Spot, Rect)],
    hover: Option<Spot>,
    scene: &Scene,
    bright: bool,
    theme: &Theme,
    glass: f32,
) -> Result<()> {
    let (w, h) = (to.width as f32, to.height as f32);
    to.clear(gfx, [0.0; 4]);
    let strength = theme.tint_range.0 + (theme.tint_range.1 - theme.tint_range.0) * glass;
    // A slab that is larger than the bar on three sides, so only its lower rim
    // is seen.
    let over = 40.0 * s;
    let slab = [w / 2.0, (h - over) / 2.0, w / 2.0 + over, (h + over) / 2.0];
    let glass = Glass {
        view: [w, h],
        scale: s,
        radius: 4.0 * s,
        slab,
        tint: fade(theme.tint, strength),
        rim: fade(theme.rim, 0.5),
        opacity: 1.0,
        bend: 10.0,
        ..Default::default()
    };
    to.glass(gfx, &glass, scene);
    // Clear glass takes the colour of the wallpaper, so the ink has to follow.
    let ink = if theme.dark || !bright { if theme.dark { CREAM } else { [1.0; 4] } } else { rgb(0x1D1D1F) };
    let dim = fade(ink, 0.62);
    to.draw(gfx, |c| {
        for (spot, r) in spots {
            if hover == Some(*spot) {
                c.fill(r.grow(-3.0 * s), 6.0 * s, fade(ink, 0.14));
            }
            let symbol = |t: &str, r: Rect| c.symbol(t, r, 14.0 * s, ink);
            match spot {
                Spot::Moon => c.moon(r.cx(), r.cy(), 7.0 * s, if theme.dark { CREAM } else { AMBER }, GOLD),
                Spot::Center => c.symbol(if shown.open { UP } else { DOWN }, *r, 10.0 * s, ink),
                Spot::Network => match shown.status.network {
                    Network::Off => symbol(OFFLINE, *r),
                    Network::Cable => symbol(CABLE, *r),
                    Network::Wifi(signal) => {
                        c.symbol("\u{E701}", *r, 14.0 * s, fade(ink, 0.3));
                        symbol(wifi(signal), *r);
                    }
                },
                Spot::Sound => symbol(speaker(shown.volume.unwrap_or(0.0)), *r),
                Spot::Battery => {
                    let Some((percent, charging)) = shown.status.battery else { continue };
                    let low = percent <= 20 && !charging;
                    let color = if low { rgb(0xFF6B57) } else { ink };
                    c.symbol(&battery(percent, charging), Rect::new(r.x + 6.0 * s, r.y, 20.0 * s, r.h), 16.0 * s, color);
                    let text = Rect::new(r.x + 30.0 * s, r.y, r.w - 32.0 * s, r.h);
                    c.text(&format!("{percent}%"), text, 12.0 * s, false, Align::Left, color);
                }
                Spot::Clock => c.text(&shown.clock, *r, 12.5 * s, true, Align::Center, ink),
            }
        }
        // The middle stays free: that is where LwkNotch hangs.
        let end = w / 2.0 - 130.0 * s;
        let app = Rect::new(42.0 * s, 0.0, (end - 42.0 * s).max(0.0), h);
        c.text(&shown.app, app, 13.0 * s, true, Align::Left, ink);
        let used = gfx.text_width(&shown.app, 13.0 * s, true) + 14.0 * s;
        if app.w - used > 60.0 * s && shown.title != shown.app {
            c.text(&shown.title, Rect::new(app.x + used, 0.0, app.w - used, h), 12.5 * s, false, Align::Left, dim);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_overlaps_and_the_middle_stays_free() {
        let shown = Shown {
            status: Status { network: Network::Cable, battery: Some((100, true)) },
            volume: Some(0.5),
            clock: "Wed 30 Sept   10:04 pm".into(),
            ..Default::default()
        };
        let spots = lay_out(&shown, 1366.0, 34.0, 1.0, |t, size, _| t.len() as f32 * size * 0.6);
        assert_eq!(spots.len(), 6);
        for (i, a) in spots.iter().enumerate() {
            assert!(a.1.x >= 0.0 && a.1.right() <= 1366.0);
            assert!(a.0 == Spot::Moon || a.1.x > 683.0 + 130.0, "{a:?}");
            for b in &spots[i + 1..] {
                assert!(a.1.right() <= b.1.x || b.1.right() <= a.1.x, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn every_battery_level_has_its_symbol() {
        assert_eq!(battery(0, false), "\u{E850}");
        assert_eq!(battery(94, false), "\u{E859}");
        assert_eq!(battery(100, false), "\u{E83F}");
        assert_eq!(battery(96, true), "\u{EA93}");
        assert_eq!(battery(50, true), "\u{E85F}");
    }
}
