//! The values of command secrets that sends use, in memory only and gone when the app closes (`command_secret_seen_values`
//! only hides them). Whoever needs a value while the command runs waits for that one run. A run nobody waits for any
//! more is ended.

use crate::command_secret::{CommandError, CommandFailure, CommandSecret};
use crate::command_secret_runner::run_command;
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A schedule must not start a broken tool on every request.
const REUSE_FAILURE: Duration = Duration::from_secs(10);
/// How long no other value is got because a server refused one: some refuse whatever comes, and every send would start
/// the command.
const REFRESH_PAUSE: Duration = Duration::from_secs(30);
/// How often a waiting send looks at its cancel flag.
const POLL: Duration = Duration::from_millis(50);

/// Whose value it is. Two panels of one project and environment share it, two environments never do.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CommandKey {
    /// Canonical folder of the project.
    pub project: String,
    /// Id of the collection, which stays when it is renamed.
    pub collection: String,
    /// Folded name.
    pub environment: String,
    pub name: String,
}

type Outcome = Result<String, CommandFailure>;

/// One run of a command and those who wait for it.
#[derive(Default)]
struct Run {
    /// Changed under the lock of `ENTRIES` only.
    waiting: AtomicUsize,
    cancel: AtomicBool,
    outcome: Mutex<Option<Outcome>>,
    ended: Condvar,
}

enum State {
    Running(Arc<Run>),
    Ready { value: String, until: Instant },
    Failed { failure: CommandFailure, until: Instant },
}

struct Entry {
    /// What the state came from: another process may have saved another definition since.
    command: CommandSecret,
    state: State,
}

pub(crate) struct Fetched {
    pub value: String,
    /// It was there already, so it may be stale.
    pub from_cache: bool,
}

static ENTRIES: Mutex<BTreeMap<CommandKey, Entry>> = Mutex::new(BTreeMap::new());

/// When a refused value was last given up for a new one. Locked after `ENTRIES`.
static REFRESHED: Mutex<BTreeMap<CommandKey, Instant>> = Mutex::new(BTreeMap::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Run {
    /// The first outcome counts.
    fn end(&self, outcome: Outcome) {
        lock(&self.outcome).get_or_insert(outcome);
        self.ended.notify_all();
    }

    /// `None` when `cancel` was set first.
    fn wait(&self, cancel: Option<&AtomicBool>) -> Option<Outcome> {
        let mut outcome = lock(&self.outcome);
        loop {
            if let Some(outcome) = &*outcome {
                return Some(outcome.clone());
            }
            if cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
                return None;
            }
            outcome = self.ended.wait_timeout(outcome, POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

fn is_run(entry: Option<&Entry>, run: &Arc<Run>) -> bool {
    matches!(entry, Some(Entry { state: State::Running(now), .. }) if Arc::ptr_eq(now, run))
}

fn start(run: &Arc<Run>, key: &CommandKey, command: &CommandSecret, ws: &Workspace, keep: impl FnOnce(&str) -> Result<(), CommandError> + Send + 'static) {
    let (on_thread, key, command, ws) = (run.clone(), key.clone(), command.clone(), ws.clone());
    let work = move || {
        let run = on_thread;
        // A panic would leave everybody waiting.
        let outcome: Outcome = catch_unwind(AssertUnwindSafe(|| {
            let value = run_command(&command, &ws, &run.cancel)?;
            // Before anybody has it.
            keep(&value)?;
            Ok(value)
        }))
        .unwrap_or_else(|_| Err(CommandError::Failed { code: None }.into()));
        let mut entries = lock(&ENTRIES);
        if is_run(entries.get(&key), &run) {
            let now = Instant::now();
            let state = match &outcome {
                Ok(value) => Some(State::Ready { value: value.clone(), until: now + Duration::from_secs(u64::from(command.keep_minutes) * 60) }),
                Err(failure) if failure.error == CommandError::Cancelled => None,
                Err(failure) => Some(State::Failed { failure: failure.clone(), until: now + REUSE_FAILURE }),
            };
            match state {
                Some(state) => drop(entries.insert(key, Entry { command, state })),
                None => drop(entries.remove(&key)),
            }
        }
        drop(entries);
        run.end(outcome);
    };
    if std::thread::Builder::new().name("command-secret".into()).spawn(work).is_err() {
        run.end(Err(CommandError::Failed { code: None }.into()));
    }
}

/// The value of `key`: the kept one, that of a run under way, or that of a new one. `keep` gets a new value first, to
/// have it masked; when that fails nobody gets it. `fresh_failure`: a command that has just failed is started again (the
/// user pressed Send).
pub(crate) fn fetch(key: &CommandKey, command: &CommandSecret, ws: &Workspace, cancel: Option<&AtomicBool>, fresh_failure: bool, keep: impl FnOnce(&str) -> Result<(), CommandError> + Send + 'static) -> Result<Fetched, CommandFailure> {
    let run = {
        let mut entries = lock(&ENTRIES);
        let now = Instant::now();
        match entries.get(key).filter(|entry| entry.command == *command).map(|entry| &entry.state) {
            Some(State::Ready { value, until }) if now < *until => return Ok(Fetched { value: value.clone(), from_cache: true }),
            Some(State::Failed { failure, until }) if now < *until && !fresh_failure => return Err(failure.clone()),
            Some(State::Running(run)) => {
                run.waiting.fetch_add(1, Ordering::SeqCst);
                run.clone()
            }
            _ => {
                let run = Arc::new(Run { waiting: AtomicUsize::new(1), ..Default::default() });
                give_up(entries.insert(key.clone(), Entry { command: command.clone(), state: State::Running(run.clone()) }));
                start(&run, key, command, ws, keep);
                run
            }
        }
    };
    let outcome = run.wait(cancel);
    let mut entries = lock(&ENTRIES);
    if run.waiting.fetch_sub(1, Ordering::SeqCst) == 1 && outcome.is_none() {
        run.cancel.store(true, Ordering::SeqCst);
        // Whoever comes now gets a run of its own.
        if is_run(entries.get(key), &run) {
            entries.remove(key);
        }
    }
    drop(entries);
    outcome.unwrap_or_else(|| Err(CommandError::Cancelled.into())).map(|value| Fetched { value, from_cache: false })
}

/// The kept value while it counts. Starts nothing.
pub(crate) fn kept_value(key: &CommandKey, command: &CommandSecret) -> Option<String> {
    match &lock(&ENTRIES).get(key).filter(|entry| entry.command == *command)?.state {
        State::Ready { value, until } if Instant::now() < *until => Some(value.clone()),
        _ => None,
    }
}

/// The server did not take `value`. Says whether there is or will be another one; `false` = not so soon after the last
/// time. One that came since stays: ten sends that were refused ask for one new value.
pub(crate) fn forget_stale(key: &CommandKey, value: &str) -> bool {
    let mut entries = lock(&ENTRIES);
    if !matches!(entries.get(key), Some(Entry { state: State::Ready { value: kept, .. }, .. }) if kept == value) {
        return true;
    }
    let mut refreshed = lock(&REFRESHED);
    if refreshed.get(key).is_some_and(|at| at.elapsed() < REFRESH_PAUSE) {
        return false;
    }
    refreshed.insert(key.clone(), Instant::now());
    entries.remove(key);
    true
}

/// The user wants a new value next time. A run under way gives one anyway.
pub(crate) fn forget(key: &CommandKey) {
    let mut entries = lock(&ENTRIES);
    if !matches!(entries.get(key), Some(Entry { state: State::Running(_), .. })) {
        entries.remove(key);
    }
}

fn give_up(entry: Option<Entry>) {
    if let Some(Entry { state: State::Running(run), .. }) = entry {
        run.cancel.store(true, Ordering::SeqCst);
        run.end(Err(CommandError::Replaced.into()));
    }
}

/// Definitions were saved, renamed or removed: nothing that came from them is used any more.
pub(crate) fn drop_all(gone: impl Fn(&CommandKey) -> bool) {
    let mut entries = lock(&ENTRIES);
    let keys: Vec<CommandKey> = entries.keys().filter(|key| gone(key)).cloned().collect();
    keys.iter().for_each(|key| give_up(entries.remove(key)));
    lock(&REFRESHED).retain(|key, _| !gone(key));
}

/// Every value of a collection that is in memory, whether it still counts or not.
pub(crate) fn add_values(collection_id: &str, set: &mut SecretSet) {
    for (key, entry) in lock(&ENTRIES).iter().filter(|(key, _)| key.collection == collection_id) {
        if let State::Ready { value, .. } = &entry.state {
            set.add(&key.name, value);
        }
    }
}
