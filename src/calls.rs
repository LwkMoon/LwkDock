//! Which windows want to be looked at. Windows tells when one flashes, and many
//! apps begin their title with the number of new messages, like "(3) Chat".

use std::collections::HashMap;

/// More than this is only shown as "99+".
pub const MANY: u32 = 100;

#[derive(Default)]
struct One {
    flashed: bool,
    /// The number in the title, and the one that was there when the window was
    /// last looked at: that one is no news.
    now: u32,
    seen: u32,
}

#[derive(Default)]
pub struct Calls(HashMap<isize, One>);

impl Calls {
    pub fn flash(&mut self, window: isize) {
        self.0.entry(window).or_default().flashed = true;
    }

    /// `open` has the number in the title of each window.
    pub fn look(&mut self, open: &[(isize, u32)], front: isize) {
        self.0.retain(|w, _| open.iter().any(|o| o.0 == *w));
        for (window, number) in open {
            let one = self.0.entry(*window).or_default();
            one.now = *number;
            if *window == front {
                (one.flashed, one.seen) = (false, *number);
            }
            one.seen = one.seen.min(*number);
        }
    }

    /// Whether one of these windows calls, and with which number. 0 is none.
    pub fn of(&self, windows: &[isize]) -> Option<u32> {
        let calling = windows.iter().filter_map(|w| self.0.get(w)).filter(|o| o.flashed || o.now > o.seen);
        calling.map(|o| o.now).reduce(|a, b| (a + b).min(MANY))
    }
}

/// The number that a title begins with, or 0. Years and the like are none.
pub fn number(title: &str) -> u32 {
    let Some((inside, rest)) = title.trim_start().strip_prefix('(').and_then(|t| t.split_once(')')) else { return 0 };
    let digits = inside.strip_suffix('+').unwrap_or(inside);
    if rest.trim().is_empty() || digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    let n = digits.parse().unwrap_or(0);
    if inside != digits { MANY } else { n.min(MANY) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_titles() {
        let all = ["(3) Chat", " (12) Mail - Browser", "(99+) Feed", "(250) Feed", "(2027) Plans.pdf", "Letter (2)", "(3)", "(a) b", "() x", "(-1) x", "Chat", ""];
        assert_eq!(all.map(number), [3, 12, 100, 100, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_flash_lasts_until_the_window_is_in_front() {
        let mut c = Calls::default();
        c.look(&[(1, 0), (2, 0)], 2);
        assert_eq!(c.of(&[1, 2]), None);
        c.flash(1);
        c.look(&[(1, 0), (2, 0)], 2);
        assert_eq!((c.of(&[1, 2]), c.of(&[2])), (Some(0), None));
        c.look(&[(1, 0), (2, 0)], 1);
        c.look(&[(1, 0), (2, 0)], 2);
        assert_eq!(c.of(&[1, 2]), None);
        // Gone, and another one gets its number.
        c.flash(1);
        c.look(&[(2, 0)], 2);
        c.look(&[(1, 0), (2, 0)], 2);
        assert_eq!(c.of(&[1]), None);
    }

    #[test]
    fn only_new_numbers_call() {
        let mut c = Calls::default();
        let mut at = |n, front| {
            c.look(&[(1, n), (2, 0)], front);
            c.of(&[1])
        };
        assert_eq!(at(3, 2), Some(3));
        assert_eq!(at(3, 1), None);
        assert_eq!(at(3, 2), None);
        assert_eq!(at(4, 2), Some(4));
        // Read elsewhere, for example on the phone.
        assert_eq!(at(0, 2), None);
        assert_eq!(at(1, 2), Some(1));
    }

    #[test]
    fn windows_of_one_app_add_up() {
        let mut c = Calls::default();
        c.look(&[(1, 3), (2, 4), (3, 99)], 0);
        assert_eq!((c.of(&[1, 2]), c.of(&[1, 2, 3])), (Some(7), Some(MANY)));
    }
}
