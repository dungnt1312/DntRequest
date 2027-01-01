//! What ends the app, in the error log: panics, and crashes outside Rust (a GPU driver, a stack overflow). Places are
//! written as `module+offset`, which the symbols of the build turn into a line. No memory dump is made: it would hold
//! secrets. Windows ends a program without asking anybody after a corrupted heap, `abort` or a failed security check, so of
//! those nothing is written unless a panic came first.

use crate::error_log::{append, crash_mark};
use std::panic::PanicHookInfo;

/// The panics the standard library answers with the end of the process.
const ENDS_THE_PROCESS: [&str; 2] = ["panic in a function that cannot unwind", "panic in a destructor during cleanup"];

/// Call on the main thread, after `error_log::start`. What was there before goes on working.
pub fn install() {
    let main = std::thread::current().id();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note_panic(info, std::thread::current().id() == main);
        before(info);
    }));
    #[cfg(windows)]
    crate::crash_record_native::install();
}

fn note_panic(info: &PanicHookInfo<'_>, on_main: bool) {
    // Only a text that was written in the source is a `&'static str`. One that was put together may quote a secret.
    let text = info.payload().downcast_ref::<&'static str>().copied();
    let place = info.location().map_or_else(|| "an unknown place".to_string(), |at| format!("{}:{}:{}", source_path(at.file()), at.line(), at.column()));
    let thread = std::thread::current();
    // The names of this program's threads are fixed texts.
    let thread = if on_main { "main" } else { thread.name().unwrap_or("without a name") };
    append(&format!("panic in thread {thread} at {place}: {}{}", text.unwrap_or("message withheld"), stack()));
    if (on_main || text.is_some_and(|text| ENDS_THE_PROCESS.contains(&text)))
        && let Some(mark) = crash_mark()
    {
        let _ = std::fs::write(mark, "");
    }
}

/// The path of a source file without the folders of the computer it was compiled on, which name its user.
fn source_path(path: &str) -> String {
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let absolute = path.starts_with(['/', '\\']) || path.contains(':');
    let registry = parts.iter().position(|part| part.starts_with("index.crates.io-"));
    let start = match (registry, parts.iter().position(|part| *part == "rustc")) {
        (Some(index), _) => index + 1,
        // `/rustc/<commit>/library/...`
        (_, Some(rustc)) => rustc + 2,
        _ if absolute => parts.len() - 1,
        _ => 0,
    };
    parts.get(start..).unwrap_or_default().join("/")
}

#[cfg(windows)]
fn stack() -> String {
    crate::crash_record_native::stack().iter().map(|place| format!("\n    {place}")).collect()
}

#[cfg(not(windows))]
fn stack() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::source_path;

    #[test]
    fn a_source_path_names_no_user() {
        for (path, shown) in [
            (r"crates\req-app\src\main.rs", "crates/req-app/src/main.rs"),
            (r"C:\Users\somebody\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\gpui-0.2.0\src\window.rs", "gpui-0.2.0/src/window.rs"),
            ("/rustc/20ddd01716a87c0f/library/core\\src\\str\\mod.rs", "library/core/src/str/mod.rs"),
            (r"C:\Users\somebody\x\y.rs", "y.rs"),
            ("/home/somebody/y.rs", "y.rs"),
        ] {
            assert_eq!(source_path(path), shown);
        }
    }
}
