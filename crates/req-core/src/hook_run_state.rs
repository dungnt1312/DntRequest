//! What the thread of a hook and its caller both look at: what the script did so far, why it must stop, and
//! whether the thread is still alive.

use crate::hook_engine::StuckThreads;
use crate::hook_engine_types::{HookError, HookLimits, HookReads};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Kept outside the engine, so it is known also when the thread never comes back.
#[derive(Default)]
pub(crate) struct HookTrace {
    pub console: Vec<String>,
    pub console_bytes: usize,
    pub derived: Vec<String>,
    pub read: BTreeSet<String>,
    /// See `HookOutcome::secrets`.
    pub secrets: BTreeSet<String>,
    pub set: Vec<String>,
    pub sent: Vec<String>,
    /// Variables it asked a new value for.
    pub refreshed: Vec<String>,
    /// Bytes of all names, paths and values it gave the host.
    pub handed_over: usize,
    /// Calls to the host.
    pub calls: usize,
    /// Time spent waiting for the host, which the script does not pay for.
    pub waited: Duration,
}

#[derive(PartialEq)]
enum Life {
    Running,
    GivenUp,
    Ended,
}

pub(crate) struct HookRun {
    pub limits: HookLimits,
    cancel: Option<Arc<AtomicBool>>,
    began: Instant,
    trace: Mutex<HookTrace>,
    /// The first limit that was passed. It decides the result whatever the script does afterwards.
    stopped: OnceLock<HookError>,
    life: Mutex<Life>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HookRun {
    pub fn new(limits: HookLimits, cancel: Option<Arc<AtomicBool>>) -> Self {
        Self { limits, cancel, began: Instant::now(), trace: Mutex::default(), stopped: OnceLock::new(), life: Mutex::new(Life::Running) }
    }

    pub fn trace(&self) -> MutexGuard<'_, HookTrace> {
        lock(&self.trace)
    }

    pub fn reads(&self) -> HookReads {
        let trace = self.trace();
        HookReads { read: trace.read.clone(), secrets: trace.secrets.clone(), derived: trace.derived.clone() }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }

    pub fn stop(&self, reason: HookError) {
        let _ = self.stopped.set(reason);
    }

    /// For what a script piles up outside the engine: the memory limit holds there too.
    pub fn check_size(&self, bytes: usize) -> Result<(), String> {
        if bytes <= self.limits.memory {
            return Ok(());
        }
        self.stop(HookError::OutOfMemory);
        Err(HookError::OutOfMemory.to_string())
    }

    /// Notes a variable the script wrote.
    pub fn note_set(&self, name: String) {
        let mut trace = self.trace();
        if !trace.set.contains(&name) {
            trace.set.push(name);
        }
    }

    /// Before the host gets `texts`: whatever it keeps of them, all of them together are within the memory limit.
    pub fn hand_over<'a>(&self, texts: impl IntoIterator<Item = &'a String>) -> Result<(), String> {
        let mut trace = self.trace();
        trace.handed_over += texts.into_iter().map(|text| text.len() + size_of::<String>()).sum::<usize>();
        self.check_size(trace.handed_over)
    }

    /// Time spent waiting for the host is not the script's, so calls have a limit of their own.
    pub fn count_call(&self) -> Result<(), String> {
        let mut trace = self.trace();
        trace.calls += 1;
        if trace.calls <= self.limits.host_calls {
            return Ok(());
        }
        self.stop(HookError::TooManyCalls);
        Err(HookError::TooManyCalls.to_string())
    }

    /// Notes a variable the script wants a new value of, unless that is one too many.
    pub fn note_refresh(&self, name: &str) -> Result<(), String> {
        let (mut trace, name) = (self.trace(), name.trim());
        if trace.refreshed.len() >= self.limits.refreshes || trace.refreshed.iter().any(|known| known == name) {
            self.stop(HookError::TooManyRefreshes);
            return Err(HookError::TooManyRefreshes.to_string());
        }
        trace.refreshed.push(name.to_string());
        Ok(())
    }

    /// Asked by the engine again and again while it runs, and before every call to the host.
    pub fn must_stop(&self) -> Option<HookError> {
        if self.stopped.get().is_none() {
            if self.is_cancelled() {
                self.stop(HookError::Cancelled);
            } else if self.began.elapsed() > self.limits.run_time + self.trace().waited {
                self.stop(HookError::TimedOut);
            }
        }
        self.stopped.get().cloned()
    }

    /// Counts the thread as stuck, unless it has just ended. Its script stops as soon as it can.
    pub fn give_up(&self, stuck: &StuckThreads) -> bool {
        let mut life = lock(&self.life);
        if *life == Life::Ended {
            return false;
        }
        *life = Life::GivenUp;
        stuck.add();
        self.stop(HookError::Stuck);
        true
    }

    /// Held by the thread as long as it lives.
    pub fn life<'a>(&'a self, stuck: &'a StuckThreads) -> impl Drop + 'a {
        ThreadLife { run: self, stuck }
    }
}

struct ThreadLife<'a> {
    run: &'a HookRun,
    stuck: &'a StuckThreads,
}

impl Drop for ThreadLife<'_> {
    fn drop(&mut self) {
        let mut life = lock(&self.run.life);
        if *life == Life::GivenUp {
            self.stuck.remove();
        }
        *life = Life::Ended;
    }
}
