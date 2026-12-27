//! A tap of the Windows key opens the launcher instead of the Start menu, and
//! with a number it opens an app of the dock instead of one of the taskbar.
//!
//! Windows opens its menu when the key goes up and no other was pressed in the
//! meantime. So one that means nothing is slipped in before that. Shortcuts such
//! as Win+E pass through untouched.
//!
//! The hook has a small thread of its own, so drawing can never slow the
//! keyboard down. It only looks at the Windows key and what is pressed with
//! it, and keeps nothing. While it is switched off, or a game runs, there is none.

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
const OURS: usize = 0x4C77_6B45;
/// Belongs to no key, and does nothing in any app.
const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// In milliseconds. Held for this long it is no tap any more.
pub const HOLD: u32 = 600;

/// `message` comes with what is said, once it is switched on.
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
                    KEYS.set(Keys::default());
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

/// What the key was used for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Said {
    Down,
    /// Pressed alone, and not for long.
    Tap,
    /// With a number from 1 to 10, and whether Shift was held.
    Number(usize, bool),
    /// It was held for a while, or used with another key.
    Over,
}

impl Said {
    fn pack(self) -> usize {
        match self {
            Said::Down => 0,
            Said::Tap => 1,
            Said::Over => 2,
            Said::Number(n, new) => 16 + n * 2 + new as usize,
        }
    }

    pub fn unpack(w: WPARAM) -> Self {
        match w.0 {
            0 => Said::Down,
            1 => Said::Tap,
            2 => Said::Over,
            n => Said::Number((n - 16) / 2, n % 2 == 1),
        }
    }
}

/// What happens to a key press.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Goes on to Windows as it is.
    On,
    /// The same, and the dock is told.
    Tell(Said),
    /// Windows does not get to see it, only that something was pressed.
    Take(Said),
    /// Windows does not get to see it.
    Drop,
}

/// Which keys are down right now, without the one that is looked at.
#[derive(Clone, Copy, Default)]
struct Held {
    windows: bool,
    /// The one that is looked at was down before.
    again: bool,
    shift: bool,
    /// Ctrl or Alt.
    more: bool,
}

#[derive(Clone, Copy, Default)]
struct Keys {
    /// The Windows key that is down, and since when. There can be two.
    held: Option<(u32, u32)>,
    /// Something else was pressed with it.
    other: bool,
    /// The number that is down, and when it was last heard of.
    number: Option<(u32, u32)>,
}

impl Keys {
    /// Takes a key that goes up or down at a time in milliseconds.
    fn key(&mut self, key: u32, up: bool, time: u32, held: impl FnOnce() -> Held) -> Way {
        if key == VK_LWIN.0 as u32 || key == VK_RWIN.0 as u32 {
            return self.windows(key, up, time, held);
        }
        // Repeats come at least once a second. Later it is another press, of
        // which the end got lost.
        if let Some((_, last)) = self.number.filter(|n| n.0 == key) {
            if up {
                self.number = None;
                return Way::Drop;
            }
            if time.wrapping_sub(last) < 1100 {
                self.number = Some((key, time));
                return Way::Drop;
            }
        }
        if up || self.held.is_none() {
            return Way::On;
        }
        let first = !std::mem::replace(&mut self.other, true);
        if (0x30..=0x39).contains(&key) {
            // After Win+L nobody told that it went up. A number that is typed
            // later must not get lost.
            let held = held();
            if held.windows && !held.more {
                self.number = Some((key, time));
                let n = if key == 0x30 { 10 } else { key as usize - 0x30 };
                return Way::Take(Said::Number(n, held.shift));
            }
        }
        if first { Way::Tell(Said::Over) } else { Way::On }
    }

    fn windows(&mut self, key: u32, up: bool, time: u32, held: impl FnOnce() -> Held) -> Way {
        if up {
            let Some((_, since)) = self.held.take().filter(|h| h.0 == key) else { return Way::On };
            return match self.other {
                true => Way::On,
                false if time.wrapping_sub(since) < HOLD => Way::Take(Said::Tap),
                false => Way::Take(Said::Over),
            };
        }
        // A key that is held comes again and again.
        let now = held();
        if now.again && self.held.is_some_and(|h| h.0 == key) {
            return Way::On;
        }
        *self = Self { held: Some((key, time)), other: now.shift || now.more, ..*self };
        if self.other { Way::On } else { Way::Tell(Said::Down) }
    }
}

thread_local!(static KEYS: Cell<Keys> = const { Cell::new(Keys { held: None, other: false, number: None }) });

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// Whether a Windows key is down.
pub fn held() -> bool {
    down(VK_LWIN) || down(VK_RWIN)
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let k = l.0 as *const KBDLLHOOKSTRUCT;
        if code >= 0 && (*k).dwExtraInfo != OURS {
            let (key, time) = ((*k).vkCode, (*k).time);
            let up = matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP);
            // This key is not counted in there yet.
            let now = || Held {
                windows: held(),
                again: down(VIRTUAL_KEY(key as u16)),
                shift: down(VK_SHIFT),
                more: down(VK_CONTROL) || down(VK_MENU),
            };
            let mut keys = KEYS.get();
            let way = keys.key(key, up, time, now);
            KEYS.set(keys);
            let tell = |s: Said| {
                let _ = PostMessageW(Some(HWND(WINDOW.load(Relaxed) as _)), MESSAGE.load(Relaxed), WPARAM(s.pack()), LPARAM(0));
            };
            match way {
                Way::On => {}
                Way::Drop => return LRESULT(1),
                Way::Tell(s) => tell(s),
                Way::Take(s) => {
                    let mut instead = vec![(NOTHING, false), (NOTHING, true)];
                    if up {
                        // In place of this one it goes up a moment later.
                        instead.push((VIRTUAL_KEY(key as u16), true));
                    }
                    if send(&instead) {
                        tell(s);
                        return LRESULT(1);
                    }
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
    const ONE: u32 = 0x31;

    /// A keyboard with a clock that goes on by 50 ms with each key.
    #[derive(Default)]
    struct Board {
        keys: Keys,
        down: Vec<u32>,
        time: u32,
    }

    impl Board {
        fn key(&mut self, key: u32, up: bool) -> Way {
            self.time += 50;
            let has = |k: u32| self.down.contains(&k);
            let held = Held { windows: has(WIN) || has(RIGHT), again: has(key), shift: has(0x10), more: has(0x11) || has(0x12) };
            let way = self.keys.key(key, up, self.time, || held);
            // What is kept from Windows is not counted by it.
            if !matches!(way, Way::Drop) && !(matches!(way, Way::Take(_)) && !up) {
                self.down.retain(|k| *k != key);
                if !up {
                    self.down.push(key);
                }
            }
            way
        }

        /// Presses all in order and lets go of them in reverse. What was said?
        fn chord(&mut self, keys: &[u32]) -> Vec<Said> {
            let all = keys.iter().map(|k| (*k, false)).chain(keys.iter().rev().map(|k| (*k, true)));
            let ways: Vec<Way> = all.map(|(k, up)| self.key(k, up)).collect();
            let said = ways.into_iter().filter_map(|w| if let Way::Take(s) | Way::Tell(s) = w { Some(s) } else { None });
            said.filter(|s| *s != Said::Down).collect()
        }
    }

    #[test]
    fn only_alone_it_is_a_tap() {
        let mut b = Board::default();
        assert_eq!(b.chord(&[WIN]), [Said::Tap]);
        assert_eq!(b.chord(&[RIGHT]), [Said::Tap]);
        assert_eq!(b.chord(&[WIN, E]), [Said::Over]);
        assert_eq!(b.chord(&[E]), []);
        assert_eq!(b.chord(&[0x11, WIN]), [], "Ctrl was held");
        assert_eq!(b.key(WIN, true), Way::On, "it went down before we looked");
        b.key(E, false);
        b.key(WIN, false);
        b.key(E, true);
        assert_eq!(b.key(WIN, true), Way::Take(Said::Tap), "let go in between");
    }

    #[test]
    fn held_for_long_it_only_shows_the_numbers() {
        let mut b = Board::default();
        assert_eq!(b.key(WIN, false), Way::Tell(Said::Down));
        for _ in 0..20 {
            assert_eq!(b.key(WIN, false), Way::On, "it repeats");
        }
        assert_eq!(b.key(WIN, true), Way::Take(Said::Over));
    }

    #[test]
    fn numbers_open_apps() {
        let mut b = Board::default();
        assert_eq!(b.chord(&[WIN, ONE]), [Said::Number(1, false)]);
        assert_eq!(b.chord(&[WIN, 0x30]), [Said::Number(10, false)]);
        assert_eq!(b.chord(&[WIN, 0x10, 0x32]), [Said::Over, Said::Number(2, true)]);
        assert_eq!(b.chord(&[WIN, 0x11, ONE]), [Said::Over], "Windows has that one");
        assert_eq!(b.chord(&[ONE]), []);
        b.key(WIN, false);
        assert_eq!(b.key(ONE, false), Way::Take(Said::Number(1, false)));
        assert_eq!(b.key(ONE, false), Way::Drop, "it repeats");
        assert_eq!(b.key(ONE, true), Way::Drop);
        assert_eq!(b.key(ONE, false), Way::Take(Said::Number(1, false)), "again, without letting go of the other");
        assert_eq!(b.key(WIN, true), Way::On);
        assert_eq!((b.key(ONE, false), b.key(ONE, true)), (Way::Drop, Way::Drop), "still held");
        assert_eq!((b.key(ONE, false), b.key(ONE, true)), (Way::On, Way::On));
    }

    #[test]
    fn after_locking_the_pc_all_is_well() {
        let mut b = Board::default();
        b.key(WIN, false);
        b.key(0x4C, false);
        b.down.clear();
        assert_eq!((b.key(ONE, false), b.key(ONE, true)), (Way::On, Way::On), "typed, not a shortcut");
        assert_eq!(b.chord(&[WIN]), [Said::Tap]);
    }

    #[test]
    fn messages_survive() {
        for s in [Said::Down, Said::Tap, Said::Over, Said::Number(1, false), Said::Number(10, true)] {
            assert_eq!(Said::unpack(WPARAM(s.pack())), s);
        }
    }
}
