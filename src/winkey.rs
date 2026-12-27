//! A tap of the Windows key opens the launcher instead of the Start menu.
//!
//! Windows opens its menu when the key goes up and no other was pressed in the
//! meantime. So one that means nothing is slipped in before that. Shortcuts such
//! as Win+E pass through untouched.
//!
//! The hook has a small thread of its own, so drawing can never slow the
//! keyboard down. It only looks whether the Windows key was pressed alone, and
//! keeps nothing. While it is switched off, or a game runs, there is none.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static ON: AtomicBool = AtomicBool::new(false);

const WATCH: u32 = WM_USER + 1;
const REST: u32 = WM_USER + 2;

/// Marks the keys that come from here.
const OURS: usize = 0x4C77_6B44;
/// Belongs to no key, and does nothing in any app.
const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// `message` comes with each tap, once it is switched on.
pub fn start(window: HWND, message: u32) {
    WINDOW.store(window.0 as isize, Relaxed);
    MESSAGE.store(message, Relaxed);
    let (tell, id) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let mut m = MSG::default();
        // Makes the message queue, before anyone can write to it.
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        // Every key press waits for this thread.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let _ = tell.send(GetCurrentThreadId());
        let mut hook: Option<HHOOK> = None;
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            match m.message {
                WATCH if hook.is_none() => {
                    TAP.set(Tap::default());
                    hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).inspect_err(|e| log!("windows key: {e}")).ok();
                }
                REST => {
                    if let Some(h) = hook.take() {
                        let _ = UnhookWindowsHookEx(h);
                    }
                }
                _ => {}
            }
        }
    });
    if let Ok(id) = id.recv() {
        THREAD.store(id, Relaxed);
    }
}

pub fn watch(on: bool) {
    if ON.swap(on, Relaxed) != on {
        unsafe {
            let _ = PostThreadMessageW(THREAD.load(Relaxed), if on { WATCH } else { REST }, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Tap {
    /// The Windows key that is down. There can be two.
    held: Option<u32>,
    /// Something else was pressed with it.
    other: bool,
}

impl Tap {
    /// Takes a key that goes up or down. True when that ends a tap. `fresh` is
    /// asked when a Windows key goes down: whether it was up before, and whether
    /// something like Ctrl is held.
    fn key(&mut self, key: u32, up: bool, fresh: impl FnOnce() -> (bool, bool)) -> bool {
        if key != VK_LWIN.0 as u32 && key != VK_RWIN.0 as u32 {
            self.other |= !up;
            return false;
        }
        if up {
            return self.held.take() == Some(key) && !self.other;
        }
        // A key that is held comes again and again. And after Win+L nobody told
        // that it went up.
        let (fresh, with) = fresh();
        if fresh || self.held != Some(key) {
            *self = Self { held: Some(key), other: with };
        }
        false
    }
}

thread_local!(static TAP: Cell<Tap> = const { Cell::new(Tap { held: None, other: false }) });

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let k = *(l.0 as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo != OURS {
                let mut tap = TAP.get();
                let up = matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
                // This key is not counted in there yet.
                let fresh = || (!down(VIRTUAL_KEY(k.vkCode as u16)), [VK_CONTROL, VK_SHIFT, VK_MENU].into_iter().any(down));
                let tapped = tap.key(k.vkCode, up, fresh);
                TAP.set(tap);
                // In place of this one it goes up a moment later, after the other.
                if tapped && send(&[(NOTHING, false), (NOTHING, true), (VIRTUAL_KEY(k.vkCode as u16), true)]) {
                    let _ = PostMessageW(Some(HWND(WINDOW.load(Relaxed) as _)), MESSAGE.load(Relaxed), WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Presses keys, and lets go of those marked with true.
fn send(keys: &[(VIRTUAL_KEY, bool)]) -> bool {
    let input = |(key, up): &(VIRTUAL_KEY, bool)| {
        let mut flags = if *up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        if *key != NOTHING {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *key, dwFlags: flags, dwExtraInfo: OURS, ..Default::default() } } }
    };
    let list: Vec<INPUT> = keys.iter().map(input).collect();
    unsafe { SendInput(&list, size_of::<INPUT>() as i32) as usize == list.len() }
}

/// Opens the Start menu of Windows, past the hook.
pub fn windows_menu() {
    send(&[(VK_LWIN, false), (VK_LWIN, true)]);
}

/// Windows only lets an app come to the front that had the last word from the
/// user. The hook does not count as that, but a mouse that moves by nothing does.
pub fn have_a_word() {
    let still = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
    unsafe { SendInput(&[still], size_of::<INPUT>() as i32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: u32 = 0x5B;
    const RIGHT: u32 = 0x5C;
    const E: u32 = 0x45;

    /// Goes through keys, each with whether it goes up. Counts the taps.
    fn taps(tap: &mut Tap, keys: &[(u32, bool)]) -> usize {
        keys.iter().filter(|(k, up)| tap.key(*k, *up, || (tap_is_up(k), false))).count()
    }

    thread_local!(static DOWN: Cell<u32> = const { Cell::new(0) });

    /// Stands in for what Windows knows: up, unless a test says it is held.
    fn tap_is_up(key: &u32) -> bool {
        DOWN.get() != *key
    }

    #[test]
    fn only_alone_it_is_a_tap() {
        let mut t = Tap::default();
        assert_eq!(taps(&mut t, &[(WIN, false), (WIN, true), (RIGHT, false), (RIGHT, true)]), 2);
        assert_eq!(taps(&mut t, &[(WIN, false), (E, false), (E, true), (WIN, true)]), 0, "Win+E");
        assert_eq!(taps(&mut t, &[(E, false), (E, true), (WIN, false), (WIN, true)]), 1, "typed before");
        assert_eq!(taps(&mut t, &[(E, false), (WIN, false), (E, true), (WIN, true)]), 1, "let go in between");
        assert_eq!(taps(&mut t, &[(WIN, true)]), 0, "it went down before we looked");
        assert!(!t.key(WIN, false, || (true, true)) && !t.key(WIN, true, || (true, true)), "Ctrl was held");
    }

    #[test]
    fn a_held_key_that_repeats_forgets_nothing() {
        let mut t = Tap::default();
        taps(&mut t, &[(WIN, false), (E, false), (E, true)]);
        DOWN.set(WIN);
        assert_eq!(taps(&mut t, &[(WIN, false), (WIN, false), (WIN, true)]), 0);
        DOWN.set(0);
        // Win+L: nobody hears it go up.
        taps(&mut t, &[(WIN, false), (0x4C, false)]);
        assert_eq!(taps(&mut t, &[(WIN, false), (WIN, true)]), 1);
    }
}
