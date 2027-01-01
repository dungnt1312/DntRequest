//! The count behind `secret_guess_guard`: how often one caller used the value of a secret, and what time takes off it.
//! A hit on a short value stays until the user unlocks or the app is closed: a few forgiven tries an hour would be
//! enough to find one.

use crate::caller_policy::Caller;
use std::time::{Duration, Instant};

/// Hits after which the tools that send, write or delete are locked. One more, in a call that reads, locks those that
/// read as well: else a locked agent could go on guessing with them.
pub const MAX_HITS: u32 = 5;
/// One forgivable hit is taken off for each of these that passes without a new hit of any kind. So whoever goes on
/// guessing has at most one hit in that time, six per hour, once the first few are used up.
pub const FORGIVE_AFTER: Duration = Duration::from_secs(10 * 60);

/// What one caller did in one workspace folder.
pub(crate) struct Hits {
    pub caller: Caller,
    /// Those that time takes off.
    forgivable: u32,
    /// Those that stay.
    lasting: u32,
    /// The last hit, or the last time one was forgiven since.
    since: Instant,
    /// Variable of the last hit, and its collection.
    pub name: String,
    pub collection: Option<String>,
    /// When the user was last told that the locked caller goes on.
    pub reminded: Option<Instant>,
}

impl Hits {
    pub fn new(caller: Caller, now: Instant) -> Self {
        Self { caller, forgivable: 0, lasting: 0, since: now, name: String::new(), collection: None, reminded: None }
    }

    /// As it is at `now`: every look at the count begins with this.
    pub fn at(&mut self, now: Instant) -> &mut Self {
        while self.forgivable > 0 && now.saturating_duration_since(self.since) >= FORGIVE_AFTER {
            self.forgivable -= 1;
            self.since += FORGIVE_AFTER;
        }
        self
    }

    /// `forgivable`: see `SecretSet::is_forgivable`.
    pub fn add(&mut self, now: Instant, forgivable: bool) {
        self.at(now);
        if forgivable {
            self.forgivable += 1;
        } else {
            self.lasting += 1;
        }
        self.since = now;
    }

    pub fn count(&self) -> u32 {
        self.forgivable + self.lasting
    }

    pub fn locked(&self) -> bool {
        self.count() >= MAX_HITS
    }

    /// Whether a call is turned away. `reads`: its tool only reads.
    pub fn turns_away(&self, reads: bool) -> bool {
        self.count() >= MAX_HITS + u32::from(reads)
    }
}

#[cfg(test)]
mod tests {
    use super::{FORGIVE_AFTER, Hits, MAX_HITS};
    use crate::caller_policy::Caller;
    use std::time::{Duration, Instant};

    #[test]
    fn a_hit_on_a_long_secret_is_forgiven_after_ten_minutes_without_another() {
        let start = Instant::now();
        let mut hits = Hits::new(Caller::Mcp, start);
        (0..MAX_HITS).for_each(|_| hits.add(start, true));
        assert!(hits.at(start + FORGIVE_AFTER - Duration::from_secs(1)).locked());
        assert_eq!(hits.at(start + FORGIVE_AFTER).count(), MAX_HITS - 1);
        assert!(!hits.locked());
        // A new one starts the ten minutes again.
        let again = start + FORGIVE_AFTER + Duration::from_secs(599);
        hits.add(again, true);
        assert_eq!((hits.at(again + Duration::from_secs(599)).count(), hits.at(again + FORGIVE_AFTER).count()), (MAX_HITS, MAX_HITS - 1));
        assert_eq!(hits.at(again + FORGIVE_AFTER * 1000).count(), 0);
    }

    #[test]
    fn a_hit_on_a_short_secret_is_never_forgiven_by_time() {
        let start = Instant::now();
        let mut hits = Hits::new(Caller::Mcp, start);
        (0..MAX_HITS - 2).for_each(|_| hits.add(start, false));
        (0..2).for_each(|_| hits.add(start, true));
        assert!(hits.locked());
        // The two on long ones go, the others stay.
        let much_later = start + FORGIVE_AFTER * 1000;
        assert_eq!(hits.at(much_later).count(), MAX_HITS - 2);
        (0..2).for_each(|_| hits.add(much_later, false));
        assert!(hits.at(much_later + FORGIVE_AFTER * 1000).locked());
    }

    /// The most an agent can get out of it: it tries every ten seconds, with whatever tool is open, or only when it knows
    /// that nothing would be locked.
    #[test]
    fn the_decay_gives_at_most_six_guesses_per_hour() {
        const STEP: Duration = Duration::from_secs(10);
        const HOURS: usize = 48;
        for (name, may_try) in [("a tool that writes", (|hits: &Hits| !hits.turns_away(false)) as fn(&Hits) -> bool), ("any tool", |hits| !hits.turns_away(true)), ("never locked", |hits| hits.count() + 1 < MAX_HITS)] {
            let start = Instant::now();
            let mut hits = Hits::new(Caller::Mcp, start);
            let mut made: Vec<Duration> = Vec::new();
            let mut at = Duration::ZERO;
            while at < Duration::from_secs(3600) * HOURS as u32 {
                while may_try(hits.at(start + at)) {
                    hits.add(start + at, true);
                    made.push(at);
                }
                at += STEP;
            }
            let first = made.iter().filter(|at| at.is_zero()).count();
            assert!(first <= MAX_HITS as usize + 1, "{name}: {first} at once");
            assert!(made.len() <= first + 6 * HOURS, "{name}: {} in {HOURS} hours", made.len());
            for hour in 0..HOURS as u32 {
                let (from, to) = (Duration::from_secs(3600) * hour, Duration::from_secs(3600) * (hour + 1));
                let count = made.iter().filter(|at| !at.is_zero() && **at > from && **at <= to).count();
                assert!(count <= 6, "{name}: {count} in hour {hour}");
            }
        }
    }
}
