//! What the launcher and the control centre share: a window of glass that grows
//! out of a tip, takes the keyboard, and fades away again.

use crate::gfx::*;
use crate::motion::Spring;
use crate::picture::{Backdrop, Image};
use crate::theme::Theme;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

pub struct Sheet {
    pub window: HWND,
    pub surface: Surface,
    pub scene: Scene,
    pub s: f32,
    pub at: RECT,
    show: Spring,
    pub closing: bool,
    /// What was in front.
    before: HWND,
    pub dirty: bool,
    /// When it goes, unless the cursor comes back.
    pub until: Option<Instant>,
}

impl Sheet {
    pub fn new(
        gfx: &Gfx,
        (class, instance): (PCWSTR, HINSTANCE),
        name: PCWSTR,
        at: RECT,
        s: f32,
        behind: Result<Backdrop>,
        theme: &Theme,
    ) -> Result<Self> {
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        let scene = behind.and_then(|b| gfx.scene(&b.sharp, &b.soft)).or_else(|_| {
            let t = theme.tint;
            let plain = Image { width: 1, height: 1, pixels: [t[2], t[1], t[0], 1.0].map(|c| (c * 255.0) as u8).to_vec() };
            gfx.scene(&plain, &plain)
        })?;
        unsafe {
            let before = GetForegroundWindow();
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
            let window = CreateWindowExW(ex, class, name, WS_POPUP, at.left, at.top, w, h, None, None, Some(instance), None)?;
            let surface = match Surface::window(gfx, window, w as u32, h as u32) {
                Ok(s) => s,
                Err(e) => {
                    let _ = DestroyWindow(window);
                    return Err(e);
                }
            };
            let mut show = Spring::new(0.0, 24.0, 0.9);
            show.to = 1.0;
            Ok(Self { window, surface, scene, s, at, show, closing: false, before, dirty: true, until: None })
        }
    }

    pub fn busy(&self) -> bool {
        self.dirty || self.show.moving()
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

    /// Lets it grow out of a point, after it was drawn.
    pub fn grow(&mut self, gfx: &Gfx, from: (f32, f32), dt: f32) -> Result<()> {
        let first = self.show.x == 0.0 && !self.closing;
        self.show.step(dt, 0.004);
        let a = self.show.x;
        self.surface.pose(gfx, 0.86 + 0.14 * a, from, a.clamp(0.0, 1.0))?;
        if first {
            unsafe {
                let _ = ShowWindow(self.window, SW_SHOW);
                crate::winkey::have_a_word();
                let _ = SetForegroundWindow(self.window);
            }
        }
        Ok(())
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}
