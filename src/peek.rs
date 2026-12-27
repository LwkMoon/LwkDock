//! The windows of an app as small live pictures, above its icon.
//!
//! Windows itself draws the pictures, so they cost next to nothing. This only
//! draws what is around them, and leaves holes in the right places.

use crate::apps;
use crate::gfx::*;
use crate::motion::Spring;
use crate::theme::{Theme, fade};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Largest picture, in units of 1/96 inch.
const PICTURE: (f32, f32) = (188.0, 112.0);
const TITLE: f32 = 24.0;
const EDGE: f32 = 8.0;

/// One window: all of it, and its picture. In pixels of the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub all: Rect,
    pub picture: Rect,
}

impl Card {
    fn cross(&self, s: f32) -> Rect {
        Rect::new(self.all.right() - 22.0 * s, self.all.y + 3.0 * s, 18.0 * s, 18.0 * s)
    }
}

/// Lays windows of these sizes next to each other, no wider than `most`.
/// Returns the cards, and the width and height of the panel.
pub fn lay_out(sizes: &[(f32, f32)], most: f32, s: f32) -> (Vec<Card>, f32, f32) {
    let shape = |k: f32| -> Vec<(f32, f32)> {
        let one = |&(w, h): &(f32, f32)| {
            let fit = (PICTURE.0 * k * s / w.max(1.0)).min(PICTURE.1 * k * s / h.max(1.0)).min(1.0);
            ((w * fit).round(), (h * fit).round())
        };
        sizes.iter().map(one).collect()
    };
    let wide = |(w, _): &(f32, f32), k: f32| (w.max(96.0 * k * s) + 2.0 * EDGE * s).round();
    let total = |k: f32| shape(k).iter().map(|p| wide(p, k)).sum::<f32>() + 2.0 * EDGE * s;
    let mut k = 1.0;
    while total(k) > most && k > 0.2 {
        k -= 0.05;
    }
    let high = (PICTURE.1 * k * s).round();
    let (mut x, top) = ((EDGE * s).round(), (EDGE * s).round());
    let mut cards = Vec::new();
    for p in shape(k) {
        let all = Rect::new(x, top, wide(&p, k), (TITLE * s).round() + high + (EDGE * s).round());
        let at = (all.cx() - p.0 / 2.0, top + (TITLE * s).round() + (high - p.1) / 2.0);
        cards.push(Card { all, picture: Rect::new(at.0.round(), at.1.round(), p.0, p.1) });
        x += all.w;
    }
    (cards, x + (EDGE * s).round(), top * 2.0 + (TITLE * s).round() + high + (EDGE * s).round())
}

struct Shown {
    window: isize,
    title: String,
    card: Card,
    /// 0: a minimised window that has no picture.
    thumbnail: isize,
}

pub struct Peek {
    pub window: HWND,
    /// The app, by the path of its icon.
    pub of: String,
    surface: Surface,
    list: Vec<Shown>,
    icon: Option<ID2D1Bitmap1>,
    hover: Option<(usize, bool)>,
    show: Spring,
    s: f32,
    at: POINT,
    pub dirty: bool,
}

/// What a click in the panel is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Show(isize),
    Close(isize),
}

pub struct Place {
    /// Middle of the icon, and the top of the dock.
    pub x: i32,
    pub bottom: i32,
    pub work: RECT,
    pub s: f32,
}

impl Peek {
    pub fn new(
        gfx: &Gfx,
        (class, instance): (PCWSTR, HINSTANCE),
        of: &str,
        windows: &[isize],
        icon: Option<ID2D1Bitmap1>,
        place: &Place,
        fade_in: bool,
    ) -> Result<Self> {
        let s = place.s;
        unsafe {
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
            let window = CreateWindowExW(ex, class, w!("LwkDock"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
            let mut list = Vec::new();
            let mut sizes = Vec::new();
            for &w in windows.iter().take(8) {
                let source = apps::hwnd(w);
                let mut thumbnail = DwmRegisterThumbnail(window, source).unwrap_or(0);
                let mut size = DwmQueryThumbnailSourceSize(thumbnail).unwrap_or_default();
                // Of some minimised windows only the title bar is left.
                if IsIconic(source).as_bool() && size.cy < 60 {
                    let _ = DwmUnregisterThumbnail(thumbnail);
                    (thumbnail, size) = (0, SIZE { cx: 1600, cy: 1000 });
                }
                let mut buf = [0u16; 120];
                let n = GetWindowTextW(source, &mut buf).max(0) as usize;
                sizes.push((size.cx.max(1) as f32, size.cy.max(1) as f32));
                let card = Card { all: Rect::default(), picture: Rect::default() };
                list.push(Shown { window: w, title: String::from_utf16_lossy(&buf[..n]), card, thumbnail });
            }
            let most = (place.work.right - place.work.left) as f32 - 16.0 * s;
            let (cards, width, height) = lay_out(&sizes, most, s);
            list.iter_mut().zip(cards).for_each(|(l, c)| l.card = c);
            let surface = match Surface::window(gfx, window, width as u32, height as u32) {
                Ok(s) => s,
                Err(e) => {
                    let _ = DestroyWindow(window);
                    return Err(e);
                }
            };
            let (l, r) = (place.work.left + (8.0 * s) as i32, place.work.right - (8.0 * s) as i32 - width as i32);
            let at = POINT { x: (place.x - width as i32 / 2).min(r).max(l), y: place.bottom - height as i32 };
            SetWindowPos(window, Some(HWND_TOPMOST), at.x, at.y, width as i32, height as i32, SWP_NOACTIVATE)?;
            let mut show = Spring::new(if fade_in { 0.0 } else { 1.0 }, 22.0, 1.0);
            show.to = 1.0;
            Ok(Self { window, of: of.into(), surface, list, icon, hover: None, show, s, at, dirty: true })
        }
    }

    pub fn busy(&self) -> bool {
        self.dirty || self.show.moving()
    }

    pub fn windows(&self) -> Vec<isize> {
        self.list.iter().map(|l| l.window).collect()
    }

    fn under(&self, x: i32, y: i32) -> Option<(usize, bool)> {
        let (x, y) = ((x - self.at.x) as f32, (y - self.at.y) as f32);
        let i = self.list.iter().position(|l| l.card.all.has(x, y))?;
        Some((i, self.list[i].card.cross(self.s).has(x, y)))
    }

    /// The cursor is there, on the screen. None: it left.
    pub fn point(&mut self, at: Option<(i32, i32)>) {
        let hover = at.and_then(|(x, y)| self.under(x, y));
        self.dirty |= hover != self.hover;
        self.hover = hover;
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (i, cross) = self.under(x, y)?;
        let w = self.list[i].window;
        Some(if cross { Hit::Close(w) } else { Hit::Show(w) })
    }

    pub fn draw(&mut self, gfx: &Gfx, theme: &Theme, dt: f32) -> Result<()> {
        self.dirty = false;
        self.show.step(dt, 0.01);
        let (a, s) = (self.show.x.clamp(0.0, 1.0), self.s);
        let panel = Rect::new(0.0, 0.0, self.surface.width as f32, self.surface.height as f32);
        self.surface.clear(gfx, [0.0; 4]);
        self.surface.draw(gfx, |c| {
            c.fill(panel, 13.0 * s, fade(theme.label, a));
            c.outline(panel, 13.0 * s, s.max(1.0), fade(theme.rim, 0.55 * a));
            for (i, l) in self.list.iter().enumerate() {
                let hover = self.hover.filter(|h| h.0 == i);
                if hover.is_some() {
                    c.fill(l.card.all, 8.0 * s, fade(theme.accent, 0.20 * a));
                }
                let room = if hover.is_some() { 30.0 } else { 12.0 } * s;
                let title = Rect::new(l.card.all.x + EDGE * s, l.card.all.y, l.card.all.w - EDGE * s - room, TITLE * s);
                c.text(&l.title, title, 11.5 * s, false, Align::Left, fade(theme.label_text, a));
                if let Some((_, on)) = hover {
                    let x = l.card.cross(s);
                    if on {
                        c.fill(x, 5.0 * s, fade(theme.accent, 0.85 * a));
                    }
                    let ink = if on { theme.on_accent } else { theme.label_text };
                    c.text("\u{2715}", x, 10.0 * s, true, Align::Center, fade(ink, a));
                }
                if l.thumbnail != 0 {
                    c.hole(l.card.picture);
                } else {
                    let p = l.card.picture;
                    c.fill(p, 6.0 * s, fade(theme.label_text, 0.06 * a));
                    if let Some(icon) = &self.icon {
                        let size = (40.0 * s).min(p.h * 0.6);
                        c.image(icon, Rect::new(p.cx() - size / 2.0, p.cy() - size / 2.0, size, size), 0.9 * a);
                    }
                }
            }
        })?;
        self.surface.present()?;
        for l in self.list.iter().filter(|l| l.thumbnail != 0) {
            let p = l.card.picture;
            let to = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: p.x as i32, top: p.y as i32, right: p.right() as i32, bottom: p.bottom() as i32 },
                opacity: (a * 255.0) as u8,
                fVisible: true.into(),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(l.thumbnail, &to);
            }
        }
        unsafe {
            if !IsWindowVisible(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}

impl Drop for Peek {
    fn drop(&mut self) {
        unsafe {
            for l in self.list.iter().filter(|l| l.thumbnail != 0) {
                let _ = DwmUnregisterThumbnail(l.thumbnail);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape_and_lie_in_their_card() {
        let (cards, w, h) = lay_out(&[(1366.0, 728.0), (400.0, 900.0), (90.0, 40.0)], 1350.0, 1.25);
        for (c, (a, b)) in cards.iter().zip([(1366.0, 728.0), (400.0, 900.0), (90.0, 40.0f32)]) {
            assert!((c.picture.w / c.picture.h - a / b).abs() < 0.05, "{c:?}");
            assert!(c.picture.x >= c.all.x && c.picture.right() <= c.all.right() && c.picture.bottom() <= c.all.bottom());
        }
        assert!(cards[0].all.right() <= cards[1].all.x + 0.01);
        assert!(cards[2].all.right() <= w && cards[2].all.bottom() <= h);
    }

    #[test]
    fn many_windows_get_smaller_to_fit() {
        let (cards, w, _) = lay_out(&[(1366.0, 728.0); 8], 1350.0, 1.0);
        assert!(w <= 1350.0 && cards.len() == 8, "{w}");
    }
}
