//! Pictures: the wallpaper as it lies on the screen, photos of the screen, the
//! icons of apps, and saving to a file.

use crate::apps::take;
use std::ffi::c_void;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::*;

/// Blue, green, red, alpha; colours are premultiplied.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A part of the screen, and the same blurred (and smaller).
pub struct Backdrop {
    pub sharp: Image,
    pub soft: Image,
}

pub fn wide(r: &RECT) -> i32 {
    r.right - r.left
}
pub fn high(r: &RECT) -> i32 {
    r.bottom - r.top
}

/// Whether dark letters are easier to read on it than white ones.
pub fn bright(img: &Image) -> bool {
    let light = |p: &[u8; 4]| p[0] as u64 * 7 + p[1] as u64 * 72 + p[2] as u64 * 21;
    let all = img.pixels.as_chunks::<4>().0;
    all.iter().map(light).sum::<u64>() / (all.len() as u64).max(1) > 155 * 100
}

/// The part `strip` of the wallpaper on the screen `monitor`.
pub fn wallpaper(monitor: RECT, strip: RECT) -> Backdrop {
    let mut sharp = Image { width: wide(&strip) as u32, height: high(&strip) as u32, pixels: Vec::new() };
    let mut back = COLORREF(0);
    let mut found = None;
    unsafe {
        if let Ok(desktop) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) {
            back = desktop.GetBackgroundColor().unwrap_or_default();
            let fit = desktop.GetPosition().unwrap_or(DWPOS_FILL);
            // Each screen can have its own picture.
            let mut path = String::new();
            for i in 0..desktop.GetMonitorDevicePathCount().unwrap_or(0) {
                let Ok(id) = desktop.GetMonitorDevicePathAt(i) else { continue };
                if desktop.GetMonitorRECT(PCWSTR(id.0)).is_ok_and(|r| r == monitor) {
                    path = desktop.GetWallpaper(PCWSTR(id.0)).map(take).unwrap_or_default();
                }
                take(id);
            }
            if path.is_empty() {
                path = desktop.GetWallpaper(None).map(take).unwrap_or_default();
            }
            if !path.is_empty() {
                found = Some((path, fit));
            }
        }
    }
    let c = back.0;
    sharp.pixels = [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255].repeat((sharp.width * sharp.height) as usize);
    if let Some((path, fit)) = found
        && let Err(e) = lay(&path, fit, monitor, strip, &mut sharp)
    {
        log!("wallpaper {path}: {e}");
    }
    backdrop(sharp)
}

/// Where a picture of `size` ends up on a screen of `screen`.
fn placed(fit: DESKTOP_WALLPAPER_POSITION, size: (f64, f64), screen: (f64, f64)) -> (i32, i32, i32, i32) {
    let (sx, sy) = (screen.0 / size.0, screen.1 / size.1);
    let (kx, ky) = match fit {
        DWPOS_STRETCH => (sx, sy),
        DWPOS_FIT => (sx.min(sy), sx.min(sy)),
        DWPOS_CENTER => (1.0, 1.0),
        _ => (sx.max(sy), sx.max(sy)),
    };
    let (w, h) = ((size.0 * kx).round(), (size.1 * ky).round());
    (((screen.0 - w) / 2.0).round() as i32, ((screen.1 - h) / 2.0).round() as i32, w as i32, h as i32)
}

fn lay(path: &str, fit: DESKTOP_WALLPAPER_POSITION, monitor: RECT, strip: RECT, out: &mut Image) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let (x, y, w, h) = placed(fit, (w as f64, h as f64), (wide(&monitor) as f64, high(&monitor) as f64));
        let small = wic.CreateBitmapScaler()?;
        small.Initialize(&frame, w as u32, h as u32, WICBitmapInterpolationModeFant)?;
        let plain = wic.CreateFormatConverter()?;
        plain.Initialize(&small, &GUID_WICPixelFormat32bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

        // Only the rows and columns that are on the strip.
        let (x, y) = (x + monitor.left - strip.left, y + monitor.top - strip.top);
        let (l, t) = (x.max(0), y.max(0));
        let (r, b) = ((x + w).min(out.width as i32), (y + h).min(out.height as i32));
        if r <= l || b <= t {
            return Ok(());
        }
        let stride = (r - l) as usize * 4;
        let mut part = vec![0u8; stride * (b - t) as usize];
        plain.CopyPixels(&WICRect { X: l - x, Y: t - y, Width: r - l, Height: b - t }, stride as u32, &mut part)?;
        for (row, line) in part.chunks_exact(stride).enumerate() {
            let at = ((t as usize + row) * out.width as usize + l as usize) * 4;
            out.pixels[at..at + stride].copy_from_slice(line);
        }
        out.pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        Ok(())
    }
}

/// A photo of the screen.
pub fn photo(area: RECT) -> Result<Backdrop> {
    let (w, h) = (wide(&area), high(&area));
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO { bmiHeader: header(w, h), ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let made = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let result = made.and_then(|bitmap| {
            let old = SelectObject(dc, bitmap.into());
            let copied = BitBlt(dc, 0, 0, w, h, Some(screen), area.left, area.top, SRCCOPY);
            let _ = GdiFlush();
            let mut pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            copied.map(|_| Image { width: w as u32, height: h as u32, pixels })
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result.map(backdrop)
    }
}

fn header(w: i32, h: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    }
}

/// The blurred copy has a quarter of the width and height. Stretched again it
/// looks the same, and takes a sixteenth of the work.
fn backdrop(sharp: Image) -> Backdrop {
    const SMALLER: usize = 4;
    let (w, h) = (sharp.width as usize, sharp.height as usize);
    let (sw, sh) = (w.div_ceil(SMALLER), h.div_ceil(SMALLER));
    let mut soft = vec![0u8; sw * sh * 4];
    for y in 0..sh {
        for x in 0..sw {
            let (mut sum, mut n) = ([0u32; 4], 0);
            for yy in y * SMALLER..((y + 1) * SMALLER).min(h) {
                for xx in x * SMALLER..((x + 1) * SMALLER).min(w) {
                    let p = &sharp.pixels[(yy * w + xx) * 4..][..4];
                    (0..4).for_each(|c| sum[c] += p[c] as u32);
                    n += 1;
                }
            }
            (0..4).for_each(|c| soft[(y * sw + x) * 4 + c] = (sum[c] / n) as u8);
        }
    }
    // Three simple averages in a row are close to a Gaussian blur.
    let mut line = vec![[0u8; 4]; sw.max(sh)];
    for _ in 0..3 {
        (0..sh).for_each(|y| average(&mut soft, y * sw, 1, sw, 3, &mut line));
        (0..sw).for_each(|x| average(&mut soft, x, sw, sh, 3, &mut line));
    }
    Backdrop { sharp, soft: Image { width: sw as u32, height: sh as u32, pixels: soft } }
}

/// Replaces each pixel of a row or column by the average around it.
fn average(px: &mut [u8], start: usize, step: usize, n: usize, r: usize, line: &mut [[u8; 4]]) {
    for (i, p) in line[..n].iter_mut().enumerate() {
        p.copy_from_slice(&px[(start + i * step) * 4..][..4]);
    }
    let at = |i: isize| line[i.clamp(0, n as isize - 1) as usize];
    let count = 2 * r as u32 + 1;
    let mut sum = [0u32; 4];
    (-(r as isize)..=r as isize).for_each(|i| (0..4).for_each(|c| sum[c] += at(i)[c] as u32));
    for i in 0..n {
        (0..4).for_each(|c| px[(start + i * step) * 4 + c] = ((sum[c] + count / 2) / count) as u8);
        let (new, old) = (at((i + r + 1) as isize), at(i as isize - r as isize));
        (0..4).for_each(|c| sum[c] = sum[c] + new[c] as u32 - old[c] as u32);
    }
}

/// The icon of a file, a shortcut, or an app ("shell:AppsFolder\...").
pub fn icon(path: &str, size: i32) -> Option<Image> {
    let big = shell_icon(path, size)?;
    // Old programs only have small icons, which come back in the middle of an
    // empty square. Then the small one alone looks better.
    if used(&big) < 0.6
        && let Some(small) = shell_icon(path, 48)
        && used(&small) > used(&big) + 0.1
    {
        return Some(small);
    }
    Some(big)
}

/// A small picture of what is in a file, with the shape that it has.
pub fn look(path: &str, size: i32) -> Option<Image> {
    shell_image(path, size, SIIGBF_THUMBNAILONLY)
}

/// Rounds the corners of an icon that is a plain square, like those of many
/// Store apps.
pub fn round(img: &mut Image) {
    let (w, h) = (img.width as usize, img.height as usize);
    let solid = |x: usize, y: usize| img.pixels[(y * w + x) * 4 + 3] > 250;
    if w < 8 || h < 8 || ![(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)].iter().all(|c| solid(c.0, c.1)) {
        return;
    }
    let r = w.min(h) as f32 * 0.22;
    for (i, p) in img.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let far = |v: f32, size: f32| (r - v).max(v - (size - r)).max(0.0);
        let out = far(x, w as f32).hypot(far(y, h as f32)) - r;
        let keep = (0.5 - out).clamp(0.0, 1.0);
        p.iter_mut().for_each(|c| *c = (*c as f32 * keep).round() as u8);
    }
}

/// How much of the width or height is not empty.
fn used(img: &Image) -> f32 {
    let (w, h) = (img.width as usize, img.height as usize);
    let (mut l, mut r, mut t, mut b) = (w, 0, h, 0);
    for (i, p) in img.pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[3] > 16 {
            (l, r, t, b) = (l.min(i % w), r.max(i % w + 1), t.min(i / w), b.max(i / w + 1));
        }
    }
    (r.saturating_sub(l) as f32 / w as f32).max(b.saturating_sub(t) as f32 / h as f32)
}

fn shell_icon(path: &str, size: i32) -> Option<Image> {
    shell_image(path, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
}

fn shell_image(path: &str, size: i32, how: SIIGBF) -> Option<Image> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, how).ok()?;
        let mut info = BITMAP::default();
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as _));
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        let mut head = BITMAPINFO { bmiHeader: header(w, h), ..Default::default() };
        let mut pixels = vec![0u8; (w.max(0) * h * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(pixels.as_mut_ptr() as _), &mut head, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bitmap.into());
        if lines == 0 || pixels.is_empty() {
            return None;
        }
        // Without any alpha it is an old, opaque picture.
        let opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
        for p in pixels.as_chunks_mut::<4>().0 {
            if opaque {
                p[3] = 255;
            }
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
        }
        Some(Image { width: w as u32, height: h as u32, pixels })
    }
}

/// Lays `top` over `under` at a place.
pub fn over(under: &mut Image, top: &Image, x: usize, y: usize) {
    for row in 0..(top.height as usize).min((under.height as usize).saturating_sub(y)) {
        for col in 0..(top.width as usize).min((under.width as usize).saturating_sub(x)) {
            let t = &top.pixels[(row * top.width as usize + col) * 4..][..4];
            let u = &mut under.pixels[((row + y) * under.width as usize + col + x) * 4..][..4];
            (0..4).for_each(|c| u[c] = (t[c] as u32 + u[c] as u32 * (255 - t[3] as u32) / 255).min(255) as u8);
        }
    }
}

pub fn save_png(img: &Image, path: &str) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let file = wic.CreateStream()?;
        file.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let png = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        png.Initialize(&file, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        png.CreateNewFrame(&mut frame, &mut options)?;
        let frame: IWICBitmapFrameEncode = frame.ok_or(E_FAIL)?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(img.width, img.height)?;
        let mut format = GUID_WICPixelFormat32bppPBGRA;
        frame.SetPixelFormat(&mut format)?;
        let source = wic.CreateBitmapFromMemory(img.width, img.height, &GUID_WICPixelFormat32bppPBGRA, img.width * 4, &img.pixels)?;
        frame.WriteSource(&WICConvertBitmapSource(&format, &source)?, std::ptr::null())?;
        frame.Commit()?;
        png.Commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_square_icons_get_round_corners() {
        let at = |i: &Image, x: usize, y: usize| i.pixels[(y * 48 + x) * 4 + 3];
        let mut square = Image { width: 48, height: 48, pixels: vec![255; 48 * 48 * 4] };
        round(&mut square);
        assert_eq!((at(&square, 0, 0), at(&square, 47, 47), at(&square, 24, 0), at(&square, 24, 24)), (0, 0, 255, 255));
        let mut other = Image { width: 48, height: 48, pixels: vec![255; 48 * 48 * 4] };
        other.pixels[(48 + 1) * 4 + 3] = 0;
        let before = other.pixels.clone();
        round(&mut other);
        assert_eq!(other.pixels, before);
    }

    #[test]
    fn wallpaper_fits_like_windows_does_it() {
        let screen = (1366.0, 768.0);
        assert_eq!(placed(DWPOS_FILL, (3840.0, 2160.0), screen), (0, 0, 1366, 768));
        assert_eq!(placed(DWPOS_FILL, (1000.0, 1000.0), screen), (0, -299, 1366, 1366));
        assert_eq!(placed(DWPOS_FIT, (1000.0, 1000.0), screen), (299, 0, 768, 768));
        assert_eq!(placed(DWPOS_CENTER, (366.0, 168.0), screen), (500, 300, 366, 168));
        assert_eq!(placed(DWPOS_STRETCH, (10.0, 10.0), screen), (0, 0, 1366, 768));
    }

    #[test]
    fn blur_keeps_a_plain_colour() {
        let b = backdrop(Image { width: 37, height: 21, pixels: [10, 200, 90, 255].repeat(37 * 21) });
        assert_eq!((b.soft.width, b.soft.height), (10, 6));
        assert!(b.soft.pixels.as_chunks::<4>().0.iter().all(|p| *p == [10, 200, 90, 255]));
    }

    /// Asks Windows for a picture of a file, so only by hand.
    #[test]
    #[ignore]
    fn photos_show_what_is_in_them() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let path = std::env::temp_dir().join(format!("lwkdock-look-{}.png", std::process::id()));
        let photo = Image { width: 400, height: 200, pixels: [40, 160, 230, 255].repeat(400 * 200) };
        save_png(&photo, &path.to_string_lossy()).unwrap();
        let small = look(&path.to_string_lossy(), 48);
        std::fs::remove_file(&path).unwrap();
        let small = small.unwrap();
        let middle = &small.pixels[((small.height / 2 * small.width + small.width / 2) * 4) as usize..][..3];
        println!("{} x {}, {middle:?}", small.width, small.height);
        assert!(small.width == 48 && small.height.abs_diff(24) <= 1);
        assert!(middle.iter().zip([40, 160, 230]).all(|(a, b)| a.abs_diff(b) < 8));
    }
}
