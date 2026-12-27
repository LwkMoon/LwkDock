//! What moves behind the glass: a live copy of a strip of the screen.
//!
//! The dock itself must not be in it, or the glass would show itself. So while
//! this runs, the window of the dock is left out of all pictures of the screen.
//! Copy and blur stay on the graphics card.

use crate::gfx::*;
use crate::picture::Image;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// The blurred copy is smaller by this much.
const SMALLER: u32 = 4;

pub struct Live {
    window: HWND,
    output: IDXGIOutputDuplication,
    /// The strip, from the corner of its screen.
    strip: RECT,
    sharp: Target,
    half_soft: Target,
    pub scene: Scene,
    soft: Target,
    /// The blurred copy as it was last time.
    before: Vec<u8>,
    first: bool,
}

impl Live {
    pub fn new(gfx: &Gfx, window: HWND, screen: RECT, strip: RECT) -> Result<Self> {
        unsafe {
            // Windows 10 from 2004 on. Older ones say no.
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)?;
        }
        let made = Self::start(gfx, window, screen, strip);
        if made.is_err() {
            show_in_pictures(window);
        }
        made
    }

    fn start(gfx: &Gfx, window: HWND, screen: RECT, strip: RECT) -> Result<Self> {
        unsafe {
            // From the next frame on the window is left out.
            let _ = DwmFlush();
            let adapter = gfx.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let mut found = None;
            for i in 0.. {
                let Ok(o) = adapter.EnumOutputs(i) else { break };
                let desc = o.GetDesc()?;
                let straight = matches!(desc.Rotation, DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED);
                if desc.DesktopCoordinates == screen && straight {
                    found = Some(o);
                    break;
                }
            }
            let output = found.ok_or(E_FAIL)?.cast::<IDXGIOutput1>()?.DuplicateOutput(&gfx.device)?;
            let (w, h) = ((strip.right - strip.left) as u32, (strip.bottom - strip.top) as u32);
            let sharp = gfx.target(w, h)?;
            let half_soft = gfx.target(w.div_ceil(SMALLER), h.div_ceil(SMALLER))?;
            let soft = gfx.target(w.div_ceil(SMALLER), h.div_ceil(SMALLER))?;
            let strip = RECT {
                left: strip.left - screen.left,
                top: strip.top - screen.top,
                right: strip.right - screen.left,
                bottom: strip.bottom - screen.top,
            };
            let scene = Scene::of(&sharp, &soft);
            Ok(Self { window, output, strip, sharp, half_soft, scene, soft, before: Vec::new(), first: true })
        }
    }

    /// There is a picture.
    pub fn ready(&self) -> bool {
        !self.first
    }

    /// Takes over what changed on the screen. Returns whether something did
    /// behind the glass, which lies at `glass` in the strip.
    pub fn update(&mut self, gfx: &Gfx, glass: Rect) -> Result<bool> {
        unsafe {
            let (mut info, mut picture) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            // The first picture can be waited for: there is always one.
            match self.output.AcquireNextFrame(if self.first { 100 } else { 0 }, &mut info, &mut picture) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                other => other?,
            }
            // Without a time only the cursor moved.
            let new = self.first || info.LastPresentTime != 0 && self.changed(&info);
            if new && let Some(p) = &picture {
                let from: ID3D11Texture2D = p.cast()?;
                let s = self.strip;
                let part =
                    D3D11_BOX { left: s.left as u32, top: s.top as u32, front: 0, right: s.right as u32, bottom: s.bottom as u32, back: 1 };
                gfx.context.CopySubresourceRegion(&self.sharp.texture, 0, 0, 0, 0, &from, 0, Some(&part));
                self.first = false;
            }
            drop(picture);
            self.output.ReleaseFrame()?;
            if new {
                gfx.soften(&self.sharp, &self.half_soft, false);
                gfx.soften(&self.half_soft, &self.soft, true);
                // Windows also reports each time the dock itself was drawn,
                // although it is not in the picture. Without this look, one
                // frame would ask for the next, for ever.
                let now = gfx.read(&self.soft.texture)?;
                let same = same_in(&now, &self.before, glass);
                self.before = now.pixels;
                return Ok(!same);
            }
            Ok(false)
        }
    }

    unsafe fn changed(&self, info: &DXGI_OUTDUPL_FRAME_INFO) -> bool {
        let size = size_of::<RECT>() as u32;
        let mut rects = vec![RECT::default(); (info.TotalMetadataBufferSize / size) as usize + 1];
        let mut used = 0;
        let s = self.strip;
        unsafe {
            if self.output.GetFrameDirtyRects(rects.len() as u32 * size, rects.as_mut_ptr(), &mut used).is_err() {
                return true;
            }
            let meets = |r: &RECT| r.left < s.right && r.right > s.left && r.top < s.bottom && r.bottom > s.top;
            if rects[..(used / size) as usize].iter().any(meets) {
                return true;
            }
            // Parts that were moved, as in scrolling.
            let mut moved = 0;
            let mut list =
                vec![DXGI_OUTDUPL_MOVE_RECT::default(); info.TotalMetadataBufferSize as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1];
            let room = (list.len() * size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32;
            self.output.GetFrameMoveRects(room, list.as_mut_ptr(), &mut moved).is_err()
                || list[..moved as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>()].iter().any(|m| meets(&m.DestinationRect))
        }
    }
}

/// Whether a blurred picture is as before in one part, given in full size.
fn same_in(now: &Image, before: &[u8], part: Rect) -> bool {
    let cells = |from: f32, to: f32, most: u32| {
        let end = ((to / SMALLER as f32).ceil().max(0.0) as usize).min(most as usize);
        ((from / SMALLER as f32).max(0.0) as usize).min(end)..end
    };
    let (rows, columns) = (cells(part.y, part.bottom(), now.height), cells(part.x, part.right(), now.width));
    before.len() == now.pixels.len()
        && rows.into_iter().all(|y| {
            let row = y * now.width as usize;
            let bytes = (row + columns.start) * 4..(row + columns.end) * 4;
            now.pixels[bytes.clone()] == before[bytes]
        })
}

fn show_in_pictures(window: HWND) {
    unsafe {
        let _ = SetWindowDisplayAffinity(window, WDA_NONE);
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        show_in_pictures(self.window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_behind_the_glass_counts() {
        let before = vec![0u8; 40 * 10 * 4];
        let glass = Rect::new(40.0, 20.0, 80.0, 40.0);
        let changed = |x: usize, y: usize| {
            let mut now = Image { width: 40, height: 10, pixels: before.clone() };
            now.pixels[(y * 40 + x) * 4] = 9;
            !same_in(&now, &before, glass)
        };
        assert!(changed(10, 5) && changed(29, 9));
        assert!(!changed(9, 5) && !changed(30, 9) && !changed(20, 4));
        // The first picture is always new.
        assert!(!same_in(&Image { width: 40, height: 10, pixels: before.clone() }, &[], glass));
    }
}
