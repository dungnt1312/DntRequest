//! Limits of a hook script, how it is stopped, and threads that do not stop. The real engine in real time.

use crate::hook_engine::{run_hook, run_hook_within};
use crate::hook_engine_types::*;
use crate::hook_test_host::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Room for a busy machine: upper bounds are generous, lower ones exact.
const SLACK: Duration = Duration::from_secs(5);

/// A string search inside the engine that never asks whether to stop; takes some seconds (measured: 3.3 s).
const STUCK_FOR_A_WHILE: &str = "return 'a'.repeat(4e5).indexOf('a'.repeat(2e5) + 'b')";

#[test]
fn each_limit_names_itself() {
    let long = format!("/*{}*/", "x".repeat(64 << 10));
    let cases = [
        ("const a = []; while (true) a.push(new Array(1000).fill(7))", "The hook used more than 32 MB of memory"),
        ("new ArrayBuffer(1 << 30)", "The hook used more than 32 MB of memory"),
        ("return 'x'.repeat(4e7) + 'y'", "The hook used more than 32 MB of memory"),
        // Piled up outside the engine.
        ("for (let i = 0; ; i++) request.headers.set('X-' + i, 'x'.repeat(1e6))", "The hook used more than 32 MB of memory"),
        ("for (let i = 0; ; i++) vars.set(i + 'x'.repeat(1e6), '1')", "The hook used more than 32 MB of memory"),
        ("for (let i = 0; i < 6; i++) await send('login')", "The hook sent more than 5 requests"),
        ("for (const name of ['a', 'b', 'c', 'd']) await vars.refresh(name)", "The hook refreshed more than 3 variables, or one of them twice"),
        ("while (true) await vars.refresh('a')", "The hook refreshed more than 3 variables, or one of them twice"),
        ("const line = 'x'.repeat(1023); while (true) console.log(line)", "The hook printed more than 256 KB"),
        (long.as_str(), "The hook is longer than 64 KB"),
    ];
    for (script, error) in cases {
        assert_eq!(error_text(&run(before(script), &mut TestHost::with(&[("a", "1"), ("b", "2"), ("c", "3"), ("d", "4")]))), error);
    }
    // The time limit as the app uses it, through the public door.
    let began = Instant::now();
    let outcome = run_hook(before("while (true) {}"), &mut TestHost::default(), None);
    assert_eq!(error_text(&outcome), "The hook ran longer than 5 s");
    assert!(began.elapsed() >= Duration::from_secs(5) && began.elapsed() < Duration::from_secs(5) + SLACK);
    assert!(outcome.time_ms >= 5000);
}

#[test]
fn what_fits_the_limits_is_kept() {
    let mut host = TestHost::default();
    let outcome = run(before("for (let i = 0; i < 5; i++) await send('login'); const line = 'x'.repeat(1023); for (let i = 0; i < 256; i++) console.log(line)"), &mut host);
    assert_eq!(error_text(&outcome), "");
    assert_eq!((outcome.console.len(), outcome.console_cut, outcome.sent.len(), host.sent.len()), (256, false, 5, 5));
    let script = "console.log('ran')".to_string() + &" ".repeat((64 << 10) - 18);
    assert_eq!(printed(before(&script), &mut host), ["ran"]);
}

/// A script that catches the error of a limit must not be able to go on as if nothing had happened.
#[test]
fn a_limit_cannot_be_caught() {
    let mut host = TestHost::default();
    let sends = run(before("for (let i = 0; i < 9; i++) try { await send('login') } catch {} request.headers.set('X', '1')"), &mut host);
    assert_eq!((error_text(&sends).as_str(), host.sent.len()), ("The hook sent more than 5 requests", 5));
    assert!(sends.request == request(), "a failed hook changes nothing");
    let mut commands = TestHost::with(&[("a", "1")]);
    let refreshes = run(before("for (let i = 0; i < 9; i++) try { await vars.refresh(i % 2 ? 'a' : ' a ') } catch {}"), &mut commands);
    assert!(refreshes.error == Some(HookError::TooManyRefreshes) && commands.refreshed.len() == 1);
    let output = run(before("try { while (true) console.log('x'.repeat(1000)) } catch {} vars.set('late', '1')"), &mut host);
    assert_eq!(error_text(&output), "The hook printed more than 256 KB");
    assert!(output.console_cut && output.console.len() == 261 && output.set.is_empty() && !host.values.contains_key("late"));
    let memory = run(before("try { await (async () => { await null; new ArrayBuffer(1 << 30) })() } catch { console.log('went on') }"), &mut host);
    assert_eq!(error_text(&memory), "The hook used more than 32 MB of memory");
    assert!(memory.console.is_empty());
}

#[test]
fn a_loop_in_try_and_finally_stops() {
    let outcome = run_for(300, before("try { while (true) {} } catch { console.log('caught') } finally { while (true) {} }"), &mut TestHost::default());
    assert!(outcome.error == Some(HookError::TimedOut) && outcome.console.is_empty());
}

#[test]
fn a_loop_after_await_stops() {
    let began = Instant::now();
    for script in ["await null; while (true) {}", "while (true) await null", "[2, 1].sort(() => { while (true) {} })", "/^(a+)+$/.test('a'.repeat(40) + 'b')"] {
        assert!(run_for(300, before(script), &mut TestHost::default()).error == Some(HookError::TimedOut), "{script}");
    }
    assert!(began.elapsed() < Duration::from_millis(4 * 300) + SLACK);
}

#[test]
fn endless_microtasks_stop() {
    let outcome = run(before("const f = () => Promise.resolve().then(f); await f()"), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "The hook used more than 32 MB of memory");
}

#[test]
fn waiting_for_a_send_costs_no_run_time() {
    let mut host = TestHost { send_time: Duration::from_millis(500), ..Default::default() };
    let outcome = run_for(300, before("const all = await Promise.all([send('a'), send('b'), send('c')]); console.log(all.length)"), &mut host);
    assert_eq!((error_text(&outcome).as_str(), outcome.console), ("", vec!["3".to_string()]));
    assert!(outcome.time_ms >= 1500);
    let looped = run_for(300, before("await send('a'); while (true) {}"), &mut host);
    assert!(looped.error == Some(HookError::TimedOut) && looped.time_ms >= 800);
}

#[test]
fn a_promise_that_never_settles_is_named() {
    let began = Instant::now();
    let outcome = run(before("await new Promise(() => {})"), &mut TestHost::default());
    assert_eq!(error_text(&outcome), "The hook waits for something that never happens");
    assert!(began.elapsed() < SLACK);
}

#[test]
fn deep_recursion_does_not_crash() {
    for script in ["const f = () => f(); f()", "JSON.parse('['.repeat(1e6))", "new RegExp('('.repeat(1e6))", "let a = []; for (let i = 0; i < 2e5; i++) a = [a]; console.log(a)"] {
        // A stack error, thrown or turned into text; what counts is that the process lives.
        let outcome = run(before(script), &mut TestHost::default());
        assert!(matches!(outcome.error, Some(HookError::Threw { .. }) | None), "{script}: {}", error_text(&outcome));
    }
}

#[test]
fn cancel_stops_the_script() {
    let cancel = Arc::new(AtomicBool::new(false));
    let (flag, began) = (cancel.clone(), Instant::now());
    let user = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::Relaxed);
    });
    let outcome = run_cancelled_by(cancel.clone(), before("while (true) {}"));
    user.join().unwrap();
    assert_eq!(error_text(&outcome), "The hook was cancelled");
    assert!(began.elapsed() >= Duration::from_millis(200) && began.elapsed() < Duration::from_secs(4));
    // Cancelled before it began: not one line runs.
    let outcome = run_cancelled_by(cancel, before("console.log('ran')"));
    assert!(outcome.error == Some(HookError::Cancelled) && outcome.console.is_empty());
}

fn impatient() -> HookLimits {
    HookLimits { run_time: Duration::from_millis(200), grace: Duration::from_millis(200), ..HookLimits::DEFAULT }
}

#[test]
fn a_stuck_script_is_given_up() {
    let (stuck, began) = (own_count(), Instant::now());
    let script = format!("console.log('before'); crypto.sha256('x'); {STUCK_FOR_A_WHILE}");
    let outcome = run_hook_within(impatient(), stuck, before(&script), &mut TestHost::default(), None);
    let waited = began.elapsed();
    assert_eq!(error_text(&outcome), "The hook did not stop after its time limit");
    assert!(waited >= Duration::from_millis(400) && waited < Duration::from_millis(400) + SLACK);
    assert_eq!(stuck.count(), 1);
    // What it did until then is still known, also what has to be masked.
    assert!(outcome.console == ["before"] && !outcome.derived.is_empty() && outcome.request == request());
    // The count goes down when the thread does end.
    while stuck.count() > 0 {
        assert!(began.elapsed() < Duration::from_secs(60), "the thread never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn two_stuck_threads_turn_hooks_off() {
    let stuck = own_count();
    let run = |script: &str| run_hook_within(impatient(), stuck, before(script), &mut TestHost::default(), None);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| assert!(run(STUCK_FOR_A_WHILE).error == Some(HookError::Stuck)));
        }
    });
    let refused = run("console.log('ran')");
    assert_eq!(error_text(&refused), "Hooks are off: two of them did not stop. They come back when those end, at the latest after a restart of the app");
    assert!(refused.console.is_empty());
    while stuck.count() > 0 {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(run("console.log('ran')").console, ["ran"]);
}

/// A given-up script that wakes up again must not send or write anything any more.
#[test]
fn a_given_up_script_reaches_nobody() {
    let (stuck, mut host) = (own_count(), TestHost::default());
    let script = STUCK_FOR_A_WHILE.replace("return ", "") + "; vars.set('late', '1'); await send('late')";
    let outcome = run_hook_within(impatient(), stuck, before(&script), &mut host, None);
    assert!(outcome.error == Some(HookError::Stuck));
    while stuck.count() > 0 {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(host.values.is_empty() && host.sent.is_empty());
}

/// Questions of an agent's call find that call through a thread-local, so the host must run on the caller's thread.
#[test]
fn the_host_is_asked_on_the_thread_of_the_caller() {
    let mut host = TestHost::with(&[("a", "1")]);
    assert_eq!(printed(before("console.log(vars.get('a'))"), &mut host), ["1"]);
    assert_eq!(host.threads, [std::thread::current().id()]);
}
