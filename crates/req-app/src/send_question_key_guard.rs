//! When keys count for an open question. It can open in the middle of a word, so whatever is typed on is
//! swallowed: keys count only after a pause of the keyboard that began with the question on screen, and Enter
//! says yes only some time after "Allow" was chosen. Times come from the caller, so the rules are tested without a clock.

use crate::send_question_keys::{Extras, KeyChoice, Stop, key_choice};
use gpui_kit::Keystroke;
use std::time::{Duration, Instant};

/// Longer than the pauses inside of ordinary typing and than the repeat of a held key.
pub(crate) const PAUSE: Duration = Duration::from_millis(1000);
/// `Right`, `Enter` in one go is typing; choosing and confirming is not.
const SETTLE: Duration = Duration::from_millis(400);

/// The two pauses, also for the list of "Review all" in Approvals.
#[derive(Clone, Copy, Debug)]
pub(crate) struct QuietKeys {
    /// The question appeared, or the last key that was swallowed since.
    quiet_since: Instant,
    armed: bool,
    chosen_at: Instant,
}

impl QuietKeys {
    pub fn new(shown_at: Instant) -> Self {
        Self { quiet_since: shown_at, armed: false, chosen_at: shown_at }
    }

    pub fn is_armed(&self, now: Instant) -> bool {
        self.armed || now.saturating_duration_since(self.quiet_since) >= PAUSE
    }

    /// Whether a key pressed now means something. One that does not makes the pause start again.
    pub fn counts(&mut self, now: Instant) -> bool {
        self.armed = self.is_armed(now);
        if !self.armed {
            self.quiet_since = now;
        }
        self.armed
    }

    /// The keyboard went to another button.
    pub fn choose(&mut self, now: Instant) {
        self.chosen_at = now;
    }

    /// Whether Enter may say yes on the button chosen last.
    pub fn settled(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.chosen_at) >= SETTLE
    }
}

/// One per question that is shown: nothing of it carries over to the next, so asking again starts all over.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KeyGuard {
    quiet: QuietKeys,
    pub on: Stop,
}

impl KeyGuard {
    pub fn new(shown_at: Instant) -> Self {
        Self { quiet: QuietKeys::new(shown_at), on: Stop::default() }
    }

    pub fn is_armed(&self, now: Instant) -> bool {
        self.quiet.is_armed(now)
    }

    pub fn key(&mut self, stroke: &Keystroke, extras: Extras, now: Instant) -> KeyChoice {
        let choice = key_choice(stroke, self.on, extras);
        if choice == KeyChoice::PassOn {
            return choice;
        }
        if !self.quiet.counts(now) {
            return KeyChoice::Nothing;
        }
        match choice {
            KeyChoice::Move(stop) => {
                self.on = stop;
                self.quiet.choose(now);
            }
            KeyChoice::Allow | KeyChoice::AllowSession if !self.quiet.settled(now) => return KeyChoice::Nothing,
            _ => {}
        }
        choice
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::KeyGuard;
    use crate::send_question_keys::{Extras, KeyChoice, Stop};
    use gpui_kit::Keystroke;
    use std::time::{Duration, Instant};

    /// Presses each key after a pause of so many milliseconds and returns what they did.
    fn typed(guard: &mut KeyGuard, from: Instant, keys: &[(&'static str, u64)]) -> Vec<KeyChoice> {
        let mut now = from;
        let mut press = |(key, pause): &(&'static str, u64)| {
            now += Duration::from_millis(*pause);
            guard.key(&Keystroke::parse(key).unwrap(), Extras { details: true, session: true }, now)
        };
        keys.iter().map(&mut press).collect()
    }

    #[test]
    fn typing_that_goes_on_answers_nothing_however_long_it_takes() {
        let start = Instant::now();
        // The review's case: `Right` during the first moment, `Enter` after it.
        for keys in [vec![("right", 100), ("enter", 500)], vec![("tab", 100), ("enter", 900)], vec![("left", 10), ("left", 10), ("enter", 990)]] {
            let mut guard = KeyGuard::new(start);
            assert!(typed(&mut guard, start, &keys).iter().all(|choice| *choice == KeyChoice::Nothing), "{keys:?}");
            assert_eq!(guard.on, Stop::Deny);
        }
        let mut guard = KeyGuard::new(start);
        let prose: Vec<(&'static str, u64)> = ["a", "right", "enter", "tab", "enter", "escape", "space", "down"].into_iter().cycle().take(400).map(|key| (key, 600)).collect();
        assert!(typed(&mut guard, start, &prose).iter().all(|choice| *choice == KeyChoice::Nothing));
        // Enter held down since before the question.
        let mut guard = KeyGuard::new(start);
        assert!(typed(&mut guard, start, &[("enter", 30); 200]).iter().all(|choice| *choice == KeyChoice::Nothing));
    }

    #[test]
    fn after_a_pause_yes_takes_a_choice_and_a_separate_enter() {
        let start = Instant::now();
        let allow = KeyChoice::Move(Stop::Allow);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("tab", 1000), ("enter", 400)]), [allow, KeyChoice::Allow]);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("right", 5000), ("enter", 150), ("enter", 300)]), [allow, KeyChoice::Nothing, KeyChoice::Allow]);
        // The worst a single Enter can do is to say no.
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("enter", 1000)]), [KeyChoice::Deny]);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("escape", 200), ("escape", 1000)]), [KeyChoice::Nothing, KeyChoice::Deny]);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("alt-f4", 1)]), [KeyChoice::PassOn]);
    }

    #[test]
    fn the_session_takes_a_choice_and_a_separate_enter_too() {
        let start = Instant::now();
        let session = KeyChoice::Move(Stop::AllowSession);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("shift-tab", 1000), ("enter", 150), ("enter", 300)]), [session, KeyChoice::Nothing, KeyChoice::AllowSession]);
        assert_eq!(typed(&mut KeyGuard::new(start), start, &[("shift-tab", 100), ("enter", 900)]), [KeyChoice::Nothing; 2]);
    }

    /// An agent that asks again right after a "no" gains nothing: the same pause, and "Deny" has the keyboard.
    #[test]
    fn asking_again_starts_all_over() {
        let start = Instant::now();
        let mut first = KeyGuard::new(start);
        assert_eq!(typed(&mut first, start, &[("tab", 1000), ("shift-tab", 500), ("enter", 500)]).pop(), Some(KeyChoice::Deny));
        let again = start + Duration::from_millis(2000);
        let mut second = KeyGuard::new(again);
        assert!(!second.is_armed(again) && second.on == Stop::Deny);
        assert_eq!(typed(&mut second, again, &[("tab", 300), ("enter", 700)]), [KeyChoice::Nothing; 2]);
    }
}
