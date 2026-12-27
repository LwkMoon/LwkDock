//! The icons next to the clock of Windows, for the control centre.
//!
//! There is no official way to them. In Windows 10 they lie on two toolbars of
//! Explorer, which can be asked for them. In newer versions of Windows 11 there
//! are none, and the list stays empty.

use crate::picture::Image;
use std::ffi::c_void;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// In the `windows` crate these need more features.
windows_core::link!("kernel32.dll" "system" fn VirtualAllocEx(process: HANDLE, at: *const c_void, size: usize, kind: u32, may: u32) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn VirtualFreeEx(process: HANDLE, at: *mut c_void, size: usize, kind: u32) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn ReadProcessMemory(process: HANDLE, at: *const c_void, to: *mut c_void, size: usize, got: *mut usize) -> BOOL);

#[derive(Clone, PartialEq)]
pub struct Icon {
    window: isize,
    id: u32,
    /// How the app wants to hear of clicks.
    message: u32,
    version: u32,
    pub name: String,
    pub image: Option<Image>,
}

/// TBBUTTON, as it is in a 64-bit Explorer.
#[repr(C)]
#[derive(Default)]
struct Button {
    bitmap: i32,
    command: i32,
    state: u8,
    style: u8,
    unused: [u8; 6],
    data: usize,
    text: isize,
}

/// What Explorer keeps for each icon.
#[repr(C)]
#[derive(Default)]
struct Data {
    window: isize,
    id: u32,
    message: u32,
    state: u32,
    version: u32,
    icon: isize,
}

const COUNT: u32 = WM_USER + 24;
const GET: u32 = WM_USER + 23;
const TEXT: u32 = WM_USER + 75;
const HIDDEN: u8 = 8;
const ROOM: usize = 4096;

/// The hidden ones, and those that are always there if `all`. Of these the ones
/// that Windows itself has, such as the volume, are in the menu bar already.
pub fn read(all: bool) -> Vec<Icon> {
    unsafe {
        let inside = |parent: HWND, class| FindWindowExW(Some(parent), None, class, None);
        let bar = w!("ToolbarWindow32");
        let hidden = FindWindowW(w!("NotifyIconOverflowWindow"), None).and_then(|w| inside(w, bar));
        let clock = FindWindowW(w!("Shell_TrayWnd"), None).and_then(|w| inside(w, w!("TrayNotifyWnd")));
        let mut list = Vec::new();
        if let Ok(clock) = clock
            && all
        {
            // One for those that are always there, and one where Windows puts
            // a new icon for a while.
            let bars = [inside(clock, w!("SysPager")).and_then(|w| inside(w, bar)), inside(clock, bar)];
            bars.into_iter().flatten().for_each(|b| from_bar(b, false, &mut list));
        }
        if let Ok(b) = hidden {
            from_bar(b, true, &mut list);
        }
        list
    }
}

unsafe fn from_bar(bar: HWND, own: bool, list: &mut Vec<Icon>) {
    unsafe {
        // Explorer can be busy, and must not hold us up for long.
        let ask = |msg, w: usize, l: usize| {
            let mut answer = 0usize;
            let sent = SendMessageTimeoutW(bar, msg, WPARAM(w), LPARAM(l as isize), SMTO_ABORTIFHUNG, 500, Some(&mut answer));
            (sent.0 != 0).then_some(answer)
        };
        let mut pid = 0;
        GetWindowThreadProcessId(bar, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, false, pid) else { return };
        // The answers can only be written into the memory of Explorer itself.
        let desk = VirtualAllocEx(process, std::ptr::null(), ROOM, 0x3000, 4);
        if !desk.is_null() {
            let fetch = |from: usize, to: *mut c_void, size: usize| ReadProcessMemory(process, from as _, to, size, std::ptr::null_mut()).as_bool();
            for i in 0..ask(COUNT, 0, 0).unwrap_or(0).min(100) {
                let (mut b, mut d) = (Button::default(), Data::default());
                let known = ask(GET, i, desk as usize).is_some_and(|a| a != 0)
                    && fetch(desk as usize, &mut b as *mut _ as _, size_of::<Button>())
                    && b.data != 0
                    && fetch(b.data, &mut d as *mut _ as _, size_of::<Data>());
                // Some apps leave their icon behind when they end.
                if !known || b.state & HIDDEN != 0 || d.message == 0 || !IsWindow(Some(HWND(d.window as _))).as_bool() {
                    continue;
                }
                let mut of = 0;
                GetWindowThreadProcessId(HWND(d.window as _), Some(&mut of));
                if of == pid && !own {
                    continue;
                }
                let mut name = vec![0u16; 256];
                let long = ask(TEXT, b.command as usize, 0).map_or(0, |n| n as i32).max(0) as usize;
                let read = long < ROOM / 2 - 1 && ask(TEXT, b.command as usize, desk as usize).is_some() && fetch(desk as usize, name.as_mut_ptr() as _, 512);
                name.truncate(if read { long.min(255) } else { 0 });
                let name = String::from_utf16_lossy(&name).lines().next().unwrap_or_default().trim().to_string();
                let image = picture(HICON(d.icon as _)).or_else(|| of_app(of));
                list.push(Icon { window: d.window, id: d.id, message: d.message, version: d.version, name, image });
            }
            let _ = VirtualFreeEx(process, desk, 0, 0x8000);
        }
        let _ = CloseHandle(process);
    }
}

/// The icon of the app itself.
fn of_app(process: u32) -> Option<Image> {
    let mut path = [0u16; 1024];
    let mut n = path.len() as u32;
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let found = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        found.ok()?;
    }
    crate::picture::icon(&String::from_utf16_lossy(&path[..n as usize]), 32)
}

/// Draws it on black and on white: the difference tells how see-through it is,
/// also for old icons that say so with a mask.
fn picture(icon: HICON) -> Option<Image> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let mut size = BITMAP::default();
        let color = !info.hbmColor.is_invalid();
        let of = if color { info.hbmColor } else { info.hbmMask };
        GetObjectW(of.into(), size_of::<BITMAP>() as i32, Some(&mut size as *mut _ as _));
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        // The mask alone has two pictures in it, one above the other.
        let (w, h) = (size.bmWidth, if color { size.bmHeight } else { size.bmHeight / 2 });
        if !(1..=256).contains(&w) || !(1..=256).contains(&h) {
            return None;
        }
        let n = (w * h * 4) as usize;
        let on = |ground: u8| -> Option<Vec<u8>> {
            let head = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dc = CreateCompatibleDC(None);
            let made = CreateDIBSection(None, &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0);
            let result = made.ok().and_then(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                std::ptr::write_bytes(bits as *mut u8, ground, n);
                let drawn = DrawIconEx(dc, 0, 0, icon, w, h, 0, None, DI_NORMAL);
                let _ = GdiFlush();
                let pixels = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
                drawn.is_ok().then_some(pixels)
            });
            let _ = DeleteDC(dc);
            result
        };
        let pixels = see_through(on(0)?, &on(255)?);
        Some(Image { width: w as u32, height: h as u32, pixels })
    }
}

fn see_through(mut black: Vec<u8>, white: &[u8]) -> Vec<u8> {
    for (b, w) in black.as_chunks_mut::<4>().0.iter_mut().zip(white.as_chunks::<4>().0) {
        let shines = (0..3).map(|c| w[c].saturating_sub(b[c])).max().unwrap_or(0);
        b[3] = 255 - shines;
        (0..3).for_each(|c| b[c] = b[c].min(b[3]));
    }
    black
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    Double,
    Right,
}

/// What an app hears of a click, in the order that Explorer says it.
fn words(click: Click, version: u32) -> Vec<u32> {
    // NIN_SELECT.
    const CHOSEN: u32 = WM_USER;
    let mut words = match click {
        Click::Left => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
        Click::Double => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
        Click::Right => vec![WM_RBUTTONDOWN, WM_RBUTTONUP],
    };
    if version >= 3 {
        words.push(if click == Click::Right { WM_CONTEXTMENU } else { CHOSEN });
    }
    words
}

/// Tells the app about a click. False if it cannot be told, as it runs as
/// administrator.
pub fn click(icon: &Icon, click: Click) -> bool {
    unsafe {
        let window = HWND(icon.window as _);
        let (mut pid, mut p) = (0, POINT::default());
        GetWindowThreadProcessId(window, Some(&mut pid));
        // Else its menu would open behind other windows, and not close again.
        let _ = AllowSetForegroundWindow(pid);
        let _ = GetCursorPos(&mut p);
        words(click, icon.version).into_iter().all(|word| {
            let (w, l) = if icon.version >= 4 {
                ((p.x as u16 as usize) | ((p.y as u16 as usize) << 16), (word | (icon.id & 0xffff) << 16) as isize)
            } else {
                (icon.id as usize, word as isize)
            };
            PostMessageW(Some(window), icon.message, WPARAM(w), LPARAM(l)).is_ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_shines_through_an_icon() {
        // Solid red, nothing, half white. Blue, green, red.
        let black = vec![0, 0, 255, 0, 0, 0, 0, 0, 128, 128, 128, 0];
        let white = [0, 0, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0];
        assert_eq!(see_through(black, &white), [0, 0, 255, 255, 0, 0, 0, 0, 128, 128, 128, 128]);
    }

    #[test]
    fn newer_apps_hear_more() {
        assert_eq!(words(Click::Left, 0), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert_eq!(words(Click::Right, 4), [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]);
        assert_eq!(words(Click::Double, 3), [WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_USER]);
    }

    /// Puts two icons of its own next to the clock for a moment, clicks them,
    /// and leaves all others alone.
    #[test]
    #[ignore]
    fn clicks_arrive() {
        use std::cell::RefCell;
        use windows::Win32::UI::Shell::*;
        const SAID: u32 = WM_APP + 9;
        thread_local!(static HEARD: RefCell<Vec<(usize, isize)>> = const { RefCell::new(Vec::new()) });
        unsafe extern "system" fn hear(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if m == SAID {
                HEARD.with_borrow_mut(|v| v.push((w.0, l.0)));
            }
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let wait = |ms: u64| unsafe {
            let (end, mut m) = (std::time::Instant::now() + std::time::Duration::from_millis(ms), MSG::default());
            while std::time::Instant::now() < end {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        unsafe {
            let class = w!("LwkDock.TrayTest");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(hear), lpszClassName: class, ..Default::default() });
            let window = CreateWindowExW(Default::default(), class, None, WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            let data = |id: u32, version: u32| {
                let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: id, ..Default::default() };
                (d.uFlags, d.uCallbackMessage) = (NIF_MESSAGE | NIF_ICON | NIF_TIP, SAID);
                d.hIcon = LoadIconW(None, IDI_INFORMATION).unwrap();
                "LwkDock test\nsecond line".encode_utf16().zip(&mut d.szTip).for_each(|(c, to)| *to = c);
                d.Anonymous.uVersion = version;
                d
            };
            for (id, version) in [(71, 0), (72, 4)] {
                assert!(Shell_NotifyIconW(NIM_ADD, &data(id, version)).as_bool());
                assert!(Shell_NotifyIconW(NIM_SETVERSION, &data(id, version)).as_bool());
            }
            wait(500);
            let mine: Vec<Icon> = read(true).into_iter().filter(|i| i.window == window.0 as isize).collect();
            let seen: Vec<_> = mine.iter().map(|i| (i.id, i.version, i.name.clone(), i.image.is_some())).collect();
            let mut heard = Vec::new();
            for (icon, how) in mine.iter().flat_map(|i| [(i, Click::Left), (i, Click::Right)]) {
                assert!(click(icon, how));
                wait(50);
                heard.push((icon.id, HEARD.take()));
            }
            for id in [71, 72] {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data(id, 0));
            }
            let _ = DestroyWindow(window);
            println!("{seen:?}");
            assert_eq!(seen.len(), 2);
            assert!(seen.iter().all(|s| s.2 == "LwkDock test" && s.3));
            for (id, said) in heard {
                if id == 71 {
                    assert!(said.len() == 2 && said.iter().all(|s| s.0 == 71), "{said:?}");
                } else {
                    assert!(said.len() == 3 && said.iter().all(|s| s.1 >> 16 == 72), "{said:?}");
                }
            }
        }
    }

    /// Only looks. Says no names.
    #[test]
    #[ignore]
    fn on_this_pc() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let start = std::time::Instant::now();
        let (some, all) = (read(false), read(true));
        println!("{} hidden, {} in all, read twice in {} ms", some.len(), all.len(), start.elapsed().as_millis());
        for i in &all {
            let solid = i.image.as_ref().map(|p| p.pixels.iter().skip(3).step_by(4).filter(|a| **a > 20).count());
            println!("size {:?}, solid {solid:?}, version {}, named {}", i.image.as_ref().map(|p| (p.width, p.height)), i.version, !i.name.is_empty());
        }
    }
}
