//! The keyboard in "Review all": Up and Down go through the rows and the buttons, Space ticks a row, Enter presses the
//! button the keyboard is on. Nothing counts before the keyboard was quiet, and "Confirm selected" takes an Enter of its own
//! some time after it was reached (`QuietKeys`, the rules of the question prompt).

use crate::send_question_key_guard::QuietKeys;
use gpui_kit::Keystroke;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Stop {
    Row(usize),
    Close,
    Confirm,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum BatchKey {
    Toggle(usize),
    Confirm,
    Close,
    Moved(Stop),
    /// Swallowed.
    Nothing,
    /// A shortcut of the app or of Windows.
    PassOn,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BatchKeys {
    quiet: QuietKeys,
    pub on: Stop,
}

fn moved(on: Stop, forward: bool, rows: usize) -> Stop {
    let at = match on {
        Stop::Row(row) => row,
        Stop::Close => rows,
        Stop::Confirm => rows + 1,
    };
    let next = if forward { (at + 1).min(rows + 1) } else { at.saturating_sub(1) };
    match next {
        next if next < rows => Stop::Row(next),
        next if next == rows => Stop::Close,
        _ => Stop::Confirm,
    }
}

impl BatchKeys {
    /// Space turned a page of the script on the row.
    pub fn note_page(&mut self, now: Instant) {
        self.quiet.choose(now);
    }

    /// Whether Space may tick a row whose script was just read: only when it was let go since the last page.
    pub fn tick_counts(&mut self, now: Instant) -> bool {
        let settled = self.quiet.settled(now);
        if !settled {
            self.quiet.choose(now);
        }
        settled
    }

    pub fn new(shown_at: Instant) -> Self {
        Self { quiet: QuietKeys::new(shown_at), on: Stop::Row(0) }
    }

    pub fn key(&mut self, stroke: &Keystroke, rows: usize, now: Instant) -> BatchKey {
        let modifiers = stroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return BatchKey::PassOn;
        }
        // Closing confirms nothing, so it needs no pause.
        if stroke.key == "escape" {
            return BatchKey::Close;
        }
        if !self.quiet.counts(now) {
            return BatchKey::Nothing;
        }
        let next = match (stroke.key.as_str(), self.on) {
            ("space", Stop::Row(row)) if !modifiers.shift && row < rows => return BatchKey::Toggle(row),
            ("enter", Stop::Close) if !modifiers.shift => return BatchKey::Close,
            ("enter", Stop::Confirm) if !modifiers.shift && self.quiet.settled(now) => return BatchKey::Confirm,
            ("up", _) => moved(self.on, false, rows),
            ("down", _) => moved(self.on, true, rows),
            // Past the rows at once.
            ("tab", Stop::Row(_)) if !modifiers.shift => Stop::Close,
            ("tab", Stop::Close) if !modifiers.shift => Stop::Confirm,
            ("tab", Stop::Confirm) if !modifiers.shift => moved(Stop::Row(0), false, rows),
            ("tab", Stop::Confirm) => Stop::Close,
            ("tab", Stop::Close) => moved(Stop::Row(0), false, rows),
            ("tab", Stop::Row(_)) => Stop::Confirm,
            _ => return BatchKey::Nothing,
        };
        if next != self.on {
            self.on = next;
            self.quiet.choose(now);
        }
        BatchKey::Moved(next)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::{BatchKey, BatchKeys, Stop};
    use gpui_kit::Keystroke;
    use std::time::{Duration, Instant};

    /// Presses each key after a pause of so many milliseconds, with three rows on screen.
    fn typed(keys: &[(&'static str, u64)]) -> Vec<BatchKey> {
        let mut now = Instant::now();
        let mut guard = BatchKeys::new(now);
        let mut press = |(key, pause): &(&'static str, u64)| {
            now += Duration::from_millis(*pause);
            guard.key(&Keystroke::parse(key).unwrap(), 3, now)
        };
        keys.iter().map(&mut press).collect()
    }

    #[test]
    fn space_ticks_the_row_the_keyboard_is_on() {
        let at = |row| BatchKey::Moved(Stop::Row(row));
        assert_eq!(typed(&[("space", 1000), ("down", 50), ("space", 50), ("space", 50), ("up", 50)]), [BatchKey::Toggle(0), at(1), BatchKey::Toggle(1), BatchKey::Toggle(1), at(0)]);
        assert_eq!(typed(&[("enter", 1000)]), [BatchKey::Nothing], "Enter on a row confirms nothing");
    }

    #[test]
    fn typing_that_goes_on_ticks_and_confirms_nothing() {
        let keys: Vec<(&'static str, u64)> = ["space", "tab", "tab", "enter", "down", "space"].into_iter().cycle().take(300).map(|key| (key, 600)).collect();
        assert!(typed(&keys).iter().all(|key| *key == BatchKey::Nothing));
        assert!(typed(&[("enter", 30); 200]).iter().all(|key| *key == BatchKey::Nothing));
    }

    #[test]
    fn confirm_takes_a_choice_and_a_separate_enter() {
        let reached = [BatchKey::Moved(Stop::Close), BatchKey::Moved(Stop::Confirm)];
        assert_eq!(typed(&[("tab", 1000), ("tab", 100), ("enter", 150), ("enter", 300)])[..], [reached[0], reached[1], BatchKey::Nothing, BatchKey::Confirm]);
        for keys in ["space", "shift-enter", "y"] {
            assert_eq!(typed(&[("tab", 1000), ("tab", 100), (keys, 1000)])[2], BatchKey::Nothing, "{keys}");
        }
        assert_eq!(typed(&[("tab", 1000), ("enter", 1000)])[1], BatchKey::Close);
    }

    #[test]
    fn space_held_down_through_a_script_ticks_nothing() {
        let mut now = Instant::now();
        let mut keys = BatchKeys::new(now);
        keys.note_page(now);
        for _ in 0..200 {
            now += Duration::from_millis(30);
            assert!(!keys.tick_counts(now));
        }
        now += Duration::from_millis(400);
        assert!(keys.tick_counts(now));
    }

    #[test]
    fn escape_closes_and_shortcuts_go_on() {
        assert_eq!(typed(&[("escape", 0), ("ctrl-shift-m", 0), ("alt-f4", 0), ("ctrl-enter", 2000)]), [BatchKey::Close, BatchKey::PassOn, BatchKey::PassOn, BatchKey::PassOn]);
    }
}
