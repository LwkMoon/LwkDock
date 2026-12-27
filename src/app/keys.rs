//! What the Windows key does: a tap opens the launcher, with a number it opens
//! an app of the dock, and while it is held the dock shows these numbers.

use super::*;
use crate::winkey::Said;

impl App {
    pub(super) fn windows_key(&mut self, said: Said) {
        match said {
            Said::Down => return main_timer(HOLD, winkey::HOLD),
            Said::Tap => self.key_launcher(),
            Said::Number(n, new) => self.press_number(n, new),
            Said::Over => {}
        }
        self.stop(HOLD);
        self.show_numbers(false);
    }

    /// The key is held, or was the last time.
    pub(super) fn hold_timer(&mut self) {
        // Nobody tells that it went up when the PC was locked meanwhile.
        let on = winkey::held();
        self.show_numbers(on);
        if on {
            main_timer(HOLD, winkey::HOLD);
        }
    }

    fn show_numbers(&mut self, on: bool) {
        if (self.here.dock.numbers.to > 0.0) == on {
            return;
        }
        self.each(|a| {
            a.here.dock.numbers.to = on as i32 as f32;
            // Comes out to show them, and goes away after that.
            a.here.called |= on;
            a.timer(LEAVE, STAY);
            a.here.dirty = true;
        });
        self.check_cover();
    }

    /// Like a click on that app. `new`: another window of it.
    fn press_number(&mut self, n: usize, new: bool) {
        let Some(i) = self.here.dock.numbered().nth(n - 1).filter(|_| self.here.dock.drag.is_none()) else { return };
        self.each(|a| {
            if let Some(l) = &mut a.here.launch {
                l.sheet.close(false);
            }
        });
        winkey::have_a_word();
        if new { self.open(i) } else { self.click(i, true) }
    }
}
