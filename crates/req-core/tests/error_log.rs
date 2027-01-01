//! What the error log says after real panics and crashes of a real process, and what it never says.
#![cfg(windows)]

use req_core::error_log::take_crash_mark;
use std::path::PathBuf;
use std::process::{Command, Output};

const SECRET: &str = "tok-5f4e3d2c1b0a-known-secret";

struct Crashed {
    data: PathBuf,
    out: Output,
    log: String,
}

impl Drop for Crashed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn run(what: &str) -> Crashed {
    let data = std::env::temp_dir().join(format!("req-error-log-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let out = Command::new(env!("CARGO_BIN_EXE_req_crash_fixture")).arg(&data).args([what, SECRET]).output().unwrap();
    let log = std::fs::read_to_string(data.join("logs/app.log")).unwrap();
    // True for everything that is ever written.
    let user = std::env::var("USERNAME").unwrap();
    assert!(!log.contains(SECRET) && !log.contains("tok-5f4e") && !log.contains(&format!("\\{user}\\")) && !log.contains(&format!("/{user}/")), "{log}");
    Crashed { data, out, log }
}

impl Crashed {
    /// Whether the next start tells the user, asked twice.
    fn told(&self) -> (bool, bool) {
        (take_crash_mark(&self.data), take_crash_mark(&self.data))
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.out.stderr).into_owned()
    }
}

#[test]
fn a_panic_is_written_with_its_place_and_told_once() {
    let crashed = run("fixed-text");
    let lines: Vec<&str> = crashed.log.lines().collect();
    assert!(lines[0].contains("Z DntRequest 1.2.3 (debug build) started, Windows 10.0."), "{}", crashed.log);
    assert!(lines[1].ends_with("Z noted before the start"), "{}", crashed.log);
    assert!(lines[2].contains("panic in thread main at crates/req-core/src/bin/req_crash_fixture.rs:") && lines[2].ends_with(": a text of the source"), "{}", crashed.log);
    assert!(lines[3].starts_with("    ReqStudio.exe+0x") && crashed.log.to_lowercase().contains("kernel32.dll+0x"), "{}", crashed.log);
    assert!(crashed.stderr().contains("a text of the source"), "the hook of before still works");
    assert_eq!(crashed.told(), (true, false));
}

#[test]
fn a_message_that_was_put_together_is_withheld() {
    for what in ["formatted", "slice", "unwrap"] {
        let crashed = run(what);
        assert!(crashed.log.contains("panic in thread main at ") && crashed.log.contains(": message withheld"), "{what}: {}", crashed.log);
        // Older versions of Rust quote the string that was cut, this one does not.
        assert!(what == "slice" || crashed.stderr().contains(SECRET), "{what}: the secret was in the message");
        assert_eq!(crashed.told(), (true, false));
    }
}

#[test]
fn what_the_app_got_over_is_written_and_not_told() {
    let worker = run("thread");
    assert!(worker.log.contains("panic in thread worker at ") && worker.out.status.success(), "{}", worker.log);
    let caught = run("survived");
    assert!(caught.log.contains(": caught") && caught.out.status.success(), "{}", caught.log);
    assert_eq!((worker.told(), caught.told()), ((false, false), (false, false)));
}

#[test]
fn a_panic_in_a_callback_of_windows_ends_the_app_and_is_told() {
    let crashed = run("callback");
    assert!(crashed.log.contains("message withheld") && crashed.log.contains("panic in a function that cannot unwind"), "{}", crashed.log);
    assert_eq!(crashed.told(), (true, false));
}

#[test]
fn crashes_outside_rust_are_written_with_code_and_offset() {
    for (what, code) in [("access", "0xC0000005"), ("overflow", "0xC00000FD")] {
        let crashed = run(what);
        assert!(crashed.log.lines().last().unwrap().contains(&format!("Z crash {code} at ReqStudio.exe+0x")), "{what}: {}", crashed.log);
        // Windows still sees the crash itself.
        assert_eq!(crashed.out.status.code().map(|code| format!("0x{:08X}", code as u32)), Some(code.to_string()));
        assert_eq!(crashed.told(), (true, false), "{what}");
    }
}

#[test]
fn of_an_error_only_kind_and_numbers_are_written() {
    let run = run("errors");
    for line in [
        "Z the settings cannot be read [JSON, line 1 column ",
        "Z the file cannot be read [NotFound, Windows error 2]",
        "Z the request failed\n",
        "Z the write failed [Other]\n",
    ] {
        assert!(run.log.contains(line), "{line}: {}", run.log);
    }
    // For whoever looks at the console, as before.
    assert!(run.stderr().contains(&format!("the file cannot be read: outer: cannot read {SECRET}: ")), "{}", run.stderr());
}

#[test]
fn the_log_stays_small() {
    let run = run("fill");
    let size = |name: &str| std::fs::metadata(run.data.join("logs").join(name)).unwrap().len();
    assert!(size("app.log") <= 257 * 1024 && size("app.1.log") <= 257 * 1024, "{} {}", size("app.log"), size("app.1.log"));
    assert_eq!(std::fs::read_dir(run.data.join("logs")).unwrap().count(), 2);
}
