//! Ends, or nearly ends, in a way the error log has to record. For `tests/error_log.rs`:
//! `req_crash_fixture <data dir> <what> [<secret>]`.

use req_core::{crash_record, error_log};
use std::path::PathBuf;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetErrorMode(mode: u32) -> u32;
}

fn main() {
    let mut args = std::env::args().skip(1);
    let data = PathBuf::from(args.next().expect("a data folder"));
    let what = args.next().expect("what to do");
    let secret = args.next().unwrap_or_default();
    // SAFETY: takes flags only. No box on the screen of whoever runs the tests.
    #[cfg(windows)]
    unsafe {
        SetErrorMode(0x8003)
    };
    error_log::note("noted before the start");
    error_log::start(&data, "1.2.3");
    crash_record::install();
    match what.as_str() {
        "fixed-text" => panic!("a text of the source"),
        "formatted" => panic!("the token is {secret}"),
        "slice" => println!("{}", &secret[..secret.len() + 1]),
        "unwrap" => drop(Err::<(), _>(secret).unwrap()),
        "thread" => {
            let worker = std::thread::Builder::new().name("worker".into()).spawn(move || panic!("the token is {secret}"));
            assert!(worker.unwrap().join().is_err());
            error_log::ended_normally();
        }
        "callback" => in_a_callback(),
        "survived" => {
            assert!(std::panic::catch_unwind(|| panic!("caught")).is_err());
            error_log::ended_normally();
        }
        "access" => {
            // SAFETY: none, that is the point.
            let byte = unsafe { std::ptr::read_volatile(std::hint::black_box(8usize) as *const u8) };
            println!("{byte}");
        }
        "overflow" => println!("{}", endless(&[1; 512])),
        "errors" => errors_that_quote(&secret),
        "fill" => (0..6000).for_each(|_| error_log::note("one of many lines that fill the file, so that it has to be rotated")),
        other => panic!("unknown: {other}"),
    }
}

/// Windows calls much of the app this way; a panic cannot pass through.
extern "C" fn in_a_callback() {
    let list: Vec<u8> = Vec::new();
    println!("{}", list[std::hint::black_box(3)]);
}

#[allow(unconditional_recursion)]
fn endless(before: &[u8; 512]) -> u64 {
    let mut here = *before;
    here[7] = std::hint::black_box(here[7]).wrapping_add(1);
    endless(&here) + u64::from(here[7])
}

/// Errors whose words hold the value they are about.
fn errors_that_quote(secret: &str) {
    let json = serde_json::from_str::<Vec<u8>>(&format!("[\"{secret}\"]")).unwrap_err();
    assert!(json.to_string().contains(secret));
    error_log::note_error("the settings cannot be read", &json);
    let file = std::fs::read(std::env::temp_dir().join(secret)).unwrap_err();
    let chain = anyhow::Error::new(file).context(format!("cannot read {secret}")).context("outer");
    error_log::note_error("the file cannot be read", chain.as_ref());
    error_log::note_error("the request failed", anyhow::anyhow!("GET https://x.test/?key={secret}").as_ref());
    error_log::note_error("the write failed", &std::io::Error::other(secret.to_string()));
}
