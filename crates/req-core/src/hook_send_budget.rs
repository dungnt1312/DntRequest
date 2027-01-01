//! What all hooks of one send may do together. A second try of the send, however it came about, gets nothing new.

use crate::hook_engine_types::HookError;

const SENDS: usize = 10;
const REFRESHES: usize = 5;
/// Each write is a value to hide and a file to write.
const WRITES: usize = 50;

pub(crate) struct SendBudget {
    sends: usize,
    refreshes: usize,
    writes: usize,
    /// The one second try of the request, for `retry()` or for a command secret the server refused.
    retry: bool,
}

impl Default for SendBudget {
    fn default() -> Self {
        Self { sends: SENDS, refreshes: REFRESHES, writes: WRITES, retry: true }
    }
}

fn take(left: &mut usize, did: &'static str, limit: usize, what: &'static str) -> Result<(), HookError> {
    *left = left.checked_sub(1).ok_or(HookError::TooManyInAll { did, limit, what })?;
    Ok(())
}

impl SendBudget {
    pub fn take_send(&mut self) -> Result<(), HookError> {
        take(&mut self.sends, "sent", SENDS, "requests")
    }

    pub fn take_refresh(&mut self) -> Result<(), HookError> {
        take(&mut self.refreshes, "refreshed", REFRESHES, "variables")
    }

    pub fn take_write(&mut self) -> Result<(), HookError> {
        take(&mut self.writes, "wrote", WRITES, "variables")
    }

    pub fn has_retry(&self) -> bool {
        self.retry
    }

    /// Whether the request may go out once more; it may not after this.
    pub fn take_retry(&mut self) -> bool {
        std::mem::replace(&mut self.retry, false)
    }
}

#[cfg(test)]
mod tests {
    use super::SendBudget;

    #[test]
    fn each_limit_names_itself() {
        let mut budget = SendBudget::default();
        for (allowed, take, text) in [
            (10, SendBudget::take_send as fn(&mut SendBudget) -> _, "sent more than 10 requests in all"),
            (5, SendBudget::take_refresh, "refreshed more than 5 variables in all"),
            (50, SendBudget::take_write, "wrote more than 50 variables in all"),
        ] {
            assert!((0..allowed).all(|_| take(&mut budget).is_ok()), "{text}");
            assert_eq!(take(&mut budget).unwrap_err().to_string(), format!("The hooks of this send {text}"));
        }
        assert!(budget.has_retry() && budget.take_retry() && !budget.take_retry() && !budget.has_retry());
    }
}
