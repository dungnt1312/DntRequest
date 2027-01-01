//! The blocking half of a send question: the sending thread waits here until the user answers,
//! the send is cancelled or the time is up. Everything but an explicit "Allow" means "no".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a question stays open once it is shown.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(60);
const CANCEL_CHECK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    /// Also when the send was cancelled or the window closed.
    Refused,
    /// Nobody was there: a "no" the user has not given.
    TimedOut,
}

/// Runs from the moment the question is on the screen: one that waits behind others loses no time. Shared by the prompt
/// and the thread that waits.
#[derive(Clone, Default)]
pub struct Countdown(Arc<Mutex<Option<Instant>>>);

impl Countdown {
    fn end(&self) -> MutexGuard<'_, Option<Instant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The question is shown. Only the first time counts.
    pub fn start(&self, now: Instant) {
        self.end().get_or_insert(now + ANSWER_WITHIN);
    }

    /// Time left, `None` = not shown yet.
    pub fn left(&self, now: Instant) -> Option<Duration> {
        self.end().map(|end| end.saturating_duration_since(now))
    }

    pub fn is_over(&self, now: Instant) -> bool {
        self.left(now).is_some_and(|left| left.is_zero())
    }
}

pub fn wait_for_answer(answer: &Receiver<bool>, cancel: Option<&AtomicBool>, countdown: &Countdown) -> Answer {
    let cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
    loop {
        let left = countdown.left(Instant::now()).unwrap_or(CANCEL_CHECK);
        if cancelled() {
            return Answer::Refused;
        }
        if left.is_zero() {
            return Answer::TimedOut;
        }
        match answer.recv_timeout(left.min(CANCEL_CHECK)) {
            Ok(allowed) => return if allowed && !cancelled() { Answer::Allowed } else { Answer::Refused },
            Err(RecvTimeoutError::Timeout) => {}
            // The prompt drops a question when its time is up, maybe a moment before this thread sees it.
            Err(RecvTimeoutError::Disconnected) => return if countdown.is_over(Instant::now()) { Answer::TimedOut } else { Answer::Refused },
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::{ANSWER_WITHIN, Answer, CANCEL_CHECK, Countdown, wait_for_answer};
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn ending_in(ms: u64) -> Countdown {
        Countdown(Arc::new(Mutex::new(Some(Instant::now() + Duration::from_millis(ms)))))
    }

    #[test]
    fn only_an_explicit_yes_lets_the_send_go() {
        let (tx, rx) = channel();
        tx.send(true).unwrap();
        assert_eq!(wait_for_answer(&rx, None, &ending_in(300)), Answer::Allowed);
        tx.send(false).unwrap();
        assert_eq!(wait_for_answer(&rx, None, &ending_in(300)), Answer::Refused);
        // No answer in time.
        assert_eq!(wait_for_answer(&rx, None, &ending_in(300)), Answer::TimedOut);
        drop(tx);
        assert_eq!(wait_for_answer(&rx, None, &ending_in(300)), Answer::Refused);
        assert_eq!(wait_for_answer(&rx, None, &ending_in(0)), Answer::TimedOut);
    }

    #[test]
    fn a_cancelled_send_is_refused_even_with_a_yes_waiting() {
        let (tx, rx) = channel();
        tx.send(true).unwrap();
        assert_eq!(wait_for_answer(&rx, Some(&AtomicBool::new(true)), &ending_in(300)), Answer::Refused);
    }

    #[test]
    fn the_time_runs_only_from_when_the_question_is_shown() {
        let (start, countdown) = (Instant::now(), Countdown::default());
        let much_later = start + ANSWER_WITHIN * 10;
        assert!(countdown.left(much_later).is_none() && !countdown.is_over(much_later));
        countdown.start(much_later);
        assert_eq!(countdown.left(much_later), Some(ANSWER_WITHIN));
        // Shown is shown: a second look at it gives no more time.
        countdown.start(much_later + Duration::from_secs(30));
        assert!(countdown.is_over(much_later + ANSWER_WITHIN));

        // The waiting thread does not give up on one that nobody has seen.
        let (tx, rx) = channel();
        let waiting = std::thread::spawn(move || wait_for_answer(&rx, None, &Countdown::default()));
        std::thread::sleep(CANCEL_CHECK * 4);
        assert!(!waiting.is_finished());
        tx.send(true).unwrap();
        assert_eq!(waiting.join().unwrap(), Answer::Allowed);
    }
}
