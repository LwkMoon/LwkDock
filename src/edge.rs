//! Notices a cursor that is pushed against the lower edge of the screen, the
//! way LwkNotch does it at the upper one.
//!
//! A mouse hook on a small thread of its own, so drawing can never slow the
//! mouse down. It is only there while the dock is away, compares a few numbers,
//! and posts a message when the cursor arrives or leaves.

use std::sync::RwLock;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;

/// A piece of the edge: from `left` to `right`, above `bottom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub left: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Zone {
    /// The cursor can be reported a little beyond the edge it is pushed against.
    pub fn has(&self, p: POINT) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.bottom - 1 && p.y < self.bottom + 200
    }
}

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static ZONES: RwLock<Vec<Zone>> = RwLock::new(Vec::new());
/// Number of the zone the cursor is in, from 1. 0 is none.
static INSIDE: AtomicUsize = AtomicUsize::new(0);

const WATCH: u32 = WM_USER + 1;
const REST: u32 = WM_USER + 2;

/// `message` comes with the number of the zone in its first value, or 0 when
/// the cursor left it or a button was pressed.
pub fn start(window: HWND, message: u32) {
    WINDOW.store(window.0 as isize, Relaxed);
    MESSAGE.store(message, Relaxed);
    let (tell, id) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let mut m = MSG::default();
        // Makes the message queue, before anyone can write to it.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let _ = tell.send(GetCurrentThreadId());
        let mut hook: Option<HHOOK> = None;
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            match m.message {
                WATCH if hook.is_none() => hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0).ok(),
                REST => {
                    if let Some(h) = hook.take() {
                        let _ = UnhookWindowsHookEx(h);
                    }
                    INSIDE.store(0, Relaxed);
                }
                _ => {}
            }
        }
    });
    if let Ok(id) = id.recv() {
        THREAD.store(id, Relaxed);
    }
}

/// Watches these zones from now on. None: takes the hook away.
pub fn watch(zones: Vec<Zone>) {
    let Ok(mut now) = ZONES.write() else { return };
    if *now == zones {
        return;
    }
    let message = if zones.is_empty() { REST } else { WATCH };
    *now = zones;
    unsafe {
        let _ = PostThreadMessageW(THREAD.load(Relaxed), message, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let p = (*(l.0 as *const MSLLHOOKSTRUCT)).pt;
            let tell = |zone: usize| {
                let _ = PostMessageW(Some(HWND(WINDOW.load(Relaxed) as _)), MESSAGE.load(Relaxed), WPARAM(zone), LPARAM(0));
            };
            match w.0 as u32 {
                WM_MOUSEMOVE => {
                    let zone = ZONES.try_read().ok().and_then(|z| z.iter().position(|z| z.has(p))).map_or(0, |i| i + 1);
                    if zone != INSIDE.swap(zone, Relaxed) {
                        tell(zone);
                    }
                }
                // A click there is meant for the taskbar.
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if INSIDE.load(Relaxed) != 0 => tell(0),
                _ => {}
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_row_counts() {
        let z = Zone { left: 500, right: 860, bottom: 768 };
        assert!(z.has(POINT { x: 600, y: 767 }) && z.has(POINT { x: 500, y: 771 }));
        assert!(!z.has(POINT { x: 600, y: 766 }) && !z.has(POINT { x: 499, y: 767 }) && !z.has(POINT { x: 860, y: 767 }));
    }
}
