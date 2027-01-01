//! Runs one hook script on a thread of its own and answers its calls to the outside on the caller's thread.

use crate::hook_engine_script::run_script;
use crate::hook_engine_types::*;
use crate::hook_host_channel::HostLink;
use crate::hook_run_state::HookRun;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Room for the engine to notice deep recursion itself (`MAX_STACK` in `hook_engine_script`).
const THREAD_STACK: usize = 4 << 20;

/// How often a cancel is looked for while the script says nothing.
const CANCEL_CHECK: Duration = Duration::from_millis(50);

/// With this many threads given up and still busy, no hook runs any more.
const MAX_STUCK: usize = 2;

/// Threads that were given up and have not ended since. Rust cannot end them.
#[derive(Default)]
pub(crate) struct StuckThreads(AtomicUsize);

impl StuckThreads {
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    pub fn add(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    pub fn remove(&self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

static STUCK: StuckThreads = StuckThreads(AtomicUsize::new(0));

/// Runs `input` to its end or its limits. Blocks, so never on the UI thread.
pub(crate) fn run_hook(input: HookInput, host: &mut dyn HookHost, cancel: Option<Arc<AtomicBool>>) -> HookOutcome {
    run_hook_within(HookLimits::DEFAULT, &STUCK, input, host, cancel)
}

/// `run_hook` with limits and a count of its own, for tests.
pub(crate) fn run_hook_within(limits: HookLimits, stuck: &'static StuckThreads, input: HookInput, host: &mut dyn HookHost, cancel: Option<Arc<AtomicBool>>) -> HookOutcome {
    let began = Instant::now();
    let unchanged = input.request.clone();
    let run = Arc::new(HookRun::new(limits, cancel));
    let result = if input.script.len() > limits.script_bytes {
        Err(HookError::ScriptTooLong)
    } else if stuck.count() >= MAX_STUCK {
        Err(HookError::TurnedOff)
    } else if let Some(reason) = run.must_stop() {
        Err(reason)
    } else {
        run_on_thread(&run, stuck, input, host)
    };
    let (request, retry, error) = match result {
        Ok((request, retry)) => (request, retry, None),
        Err(error) => (unchanged, false, Some(error)),
    };
    let trace = std::mem::take(&mut *run.trace());
    HookOutcome {
        request,
        retry,
        console: trace.console,
        console_cut: error == Some(HookError::TooMuchOutput),
        derived: trace.derived,
        read: trace.read,
        secrets: trace.secrets,
        set: trace.set,
        sent: trace.sent,
        time_ms: began.elapsed().as_millis() as u64,
        error,
    }
}

fn run_on_thread(run: &Arc<HookRun>, stuck: &'static StuckThreads, input: HookInput, host: &mut dyn HookHost) -> Result<(HookRequest, bool), HookError> {
    let (to_caller, calls) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let engine_run = run.clone();
    let engine = move || {
        // Dropped last, after the engine has freed its memory.
        let _life = engine_run.life(stuck);
        let result = run_script(input, engine_run.clone(), HostLink::new(to_caller));
        // Nobody listens any more after a give-up.
        let _ = finish.send(result);
    };
    let started = Instant::now();
    std::thread::Builder::new().name("hook".into()).stack_size(THREAD_STACK).spawn(engine).map_err(|e| HookError::Engine(e.to_string()))?;

    let mut deadline = started + run.limits.run_time + run.limits.grace;
    let mut cancelled = false;
    loop {
        match calls.recv_timeout(CANCEL_CHECK) {
            Ok(call) => {
                let asked = Instant::now();
                call(host);
                deadline += asked.elapsed();
            }
            // The script is over, and with it the sender: normally, or by a panic that sent no result.
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let left = deadline.saturating_duration_since(Instant::now());
                match finished.recv_timeout(left) {
                    Ok(result) => return result,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err(HookError::Engine("the script engine ended unexpectedly".into())),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !cancelled && run.is_cancelled() {
            cancelled = true;
            deadline = deadline.min(Instant::now() + run.limits.grace);
        }
        if Instant::now() >= deadline && run.give_up(stuck) {
            return Err(if cancelled { HookError::Cancelled } else { HookError::Stuck });
        }
    }
}
