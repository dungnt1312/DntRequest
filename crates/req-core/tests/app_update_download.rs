//! Self-update download against local servers that stand for GitHub and its download host: what is refused (checksum,
//! name, size, redirect, version, leftovers), resuming and cancelling.
#![cfg(windows)]

mod app_update_common;

use app_update_common::*;
use req_core::app_update_check::UpdateInfo;
use req_core::app_update_download::{Cancelled, DownloadOptions, parse_checksum};
use req_core::app_update_exe_file::{VerifiedExe, new_path};
use req_core::app_update_install::{download_and_verify, swap_in};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RUNNING: &str = "0.3.0";

/// Fast knobs for tests: 1.5 s stall limit, no pause between retries.
fn quick() -> DownloadOptions {
    DownloadOptions { stall_timeout: Duration::from_millis(1500), max_retries: 3, request_timeout: Duration::from_secs(30), retry_pause: Duration::from_millis(10) }
}

fn offered_exe() -> Arc<Vec<u8>> {
    exe_with_version([9, 9, 9, 0])
}

/// A folder with a running exe in it.
fn installed(tag: &str) -> PathBuf {
    let exe = temp_dir(tag).join("ReqStudio.exe");
    std::fs::write(&exe, b"running build").unwrap();
    exe
}

fn download(release: &Release, info: &UpdateInfo, exe: &Path) -> anyhow::Result<VerifiedExe> {
    download_and_verify(&release.servers(), &quick(), info, exe, RUNNING, &AtomicBool::new(false), &mut |_, _| {})
}

/// The download fails, leaves no `<exe>.new` and does not touch the running exe. Returns the reason.
fn refused(release: &Release, info: &UpdateInfo) -> String {
    let exe = installed("refused");
    let err = download(release, info, &exe).unwrap_err();
    assert!(!new_path(&exe).exists());
    assert_eq!(std::fs::read(&exe).unwrap(), b"running build");
    let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    format!("{err:#}")
}

#[test]
fn a_correct_release_is_downloaded_held_and_swapped_in() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let exe = installed("correct");
    std::fs::write(new_path(&exe), b"left by an earlier run").unwrap();
    let mut last = (0, 0);
    let new = download_and_verify(&release.servers(), &quick(), &release.info(bytes.len()), &exe, RUNNING, &AtomicBool::new(false), &mut |done, total| last = (done, total)).unwrap();
    assert_eq!(last, (bytes.len() as u64, bytes.len() as u64));

    // Until it is installed nobody can write, replace, rename or delete it.
    let path = new_path(&exe);
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
    assert!(std::fs::rename(&path, path.with_extension("moved")).is_err());
    assert!(std::fs::remove_file(&path).is_err());

    swap_in(&exe, new).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), *bytes);
    assert_eq!(std::fs::read(req_core::app_update_exe_file::old_path(&exe)).unwrap(), b"running build");
    // Neither server learned more than what is asked for and by which program.
    for seen in release.github.seen.lock().unwrap().iter().chain(release.cdn.seen.lock().unwrap().iter()) {
        assert!(seen.headers.iter().all(|(name, _)| ["accept", "host", "user-agent"].contains(&name.as_str())), "{:?}", seen.headers);
    }
}

#[test]
fn checksum_files_that_are_not_exactly_as_documented_are_refused() {
    let hex = "Ab".repeat(32);
    let lower = hex.to_ascii_lowercase();
    assert_eq!(parse_checksum(format!("{hex}  {EXE}\n").as_bytes(), EXE), Some(lower.clone()));
    assert_eq!(parse_checksum(format!("{hex}  {EXE}").as_bytes(), EXE), Some(lower));
    let wrong = [
        String::new(),
        "\n".into(),
        hex.clone(),
        format!("{hex}\n"),
        format!("{hex} {EXE}\n"),
        format!("{hex}   {EXE}\n"),
        format!("{hex} *{EXE}\n"),
        format!("{hex}\t{EXE}\n"),
        format!("{hex}  {EXE}\r\n"),
        format!("{hex}  {EXE} \n"),
        format!("{hex}  {EXE}\n\n"),
        format!("{hex}  {EXE}\n{hex}  {EXE}\n"),
        format!("{hex}  other.exe\n{hex}  {EXE}\n"),
        format!("{hex}  other.exe\n"),
        format!("{hex}  {}\n", EXE.to_uppercase()),
        format!("{hex}  ./{EXE}\n"),
        format!(" {hex}  {EXE}\n"),
        format!("\u{feff}{hex}  {EXE}\n"),
        format!("{}  {EXE}\n", &hex[1..]),
        format!("{hex}a  {EXE}\n"),
        format!("{}g  {EXE}\n", &hex[1..]),
        format!("{}\u{e9}  {EXE}\n", &hex[2..]),
    ];
    for text in wrong {
        assert_eq!(parse_checksum(text.as_bytes(), EXE), None, "{text:?}");
    }
    assert_eq!(parse_checksum(format!("{hex}  ").as_bytes(), ""), None);
}

#[test]
fn a_wrong_checksum_name_or_oversize_checksum_file_is_refused() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let info = release.info(bytes.len());
    release.set_checksum(format!("{}  other-portable.exe\n", sha256_hex(&bytes)).as_bytes());
    assert!(refused(&release, &info).contains("not one line with the checksum"));
    release.set_checksum(&[b'a'; 1025]);
    assert!(refused(&release, &info).contains("larger than 1024"));
    release.cdn.set("/blob/sha256", Reply::Endless);
    assert!(refused(&release, &info).contains("larger than 1024"));
    // Without a checksum the exe is not even asked for.
    assert!(release.exe_ranges().is_empty());
    release.set_checksum(format!("{}  {EXE}\n", "0".repeat(64)).as_bytes());
    assert!(refused(&release, &info).contains("SHA-256 mismatch"));
}

#[test]
fn the_size_must_be_the_announced_one() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    for size in [bytes.len() - 1, bytes.len() + 1] {
        assert!(refused(&release, &release.info(size)).contains("size of the download"));
    }
    // Without a length in the answer: reading stops at the announced size.
    release.cdn.set("/blob/exe", Reply::Endless);
    assert!(refused(&release, &release.info(100_000)).contains("size of the download"));
    let sent = release.cdn.sent.load(Ordering::Relaxed);
    assert!(sent < 16 * 1024 * 1024, "{sent}");
}

#[test]
fn a_redirect_to_another_host_or_too_many_are_refused() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let elsewhere = Server::start();
    let info = release.info(bytes.len());
    for name in [format!("{EXE}.sha256"), EXE.to_string()] {
        let before = Reply::Redirect(format!("{}/blob/{}", release.cdn.base, if name == EXE { "exe" } else { "sha256" }));
        release.github.set(&asset_path(&name), Reply::Redirect(format!("{}/x", elsewhere.base)));
        assert!(refused(&release, &info).contains("not one of GitHub's download servers"));
        release.github.set(&asset_path(&name), before);
    }
    // From the allowed host onwards too.
    release.cdn.set("/blob/exe", Reply::Redirect(format!("{}/x", elsewhere.base)));
    assert!(refused(&release, &info).contains("not one of GitHub's download servers"));
    assert_eq!(elsewhere.requests(), 0);

    let asked = release.exe_ranges().len();
    release.cdn.set("/blob/exe", Reply::Redirect(format!("{}/blob/exe", release.cdn.base)));
    assert!(refused(&release, &info).contains("too many redirects"));
    assert_eq!(release.exe_ranges().len() - asked, 3);
}

#[test]
fn the_app_never_talks_plain_http() {
    let release = Release::start(&offered_exe(), vec![]);
    let servers = req_core::app_update_source::UpdateServers::github();
    let exe = installed("https-only");
    assert!(download_and_verify(&servers, &quick(), &release.info(1), &exe, RUNNING, &AtomicBool::new(false), &mut |_, _| {}).is_err());
    assert_eq!(release.github.requests(), 0);
}

#[test]
fn an_exe_of_another_version_or_without_one_is_refused() {
    // An old program under a new tag, with a checksum that fits.
    for version in [[0, 2, 0, 0], [9, 9, 8, 0], [9, 9, 10, 0], [9, 9, 9, 1]] {
        let bytes = exe_with_version(version);
        let release = Release::start(&bytes, vec![]);
        let text = refused(&release, &release.info(bytes.len()));
        assert!(text.contains("but its release says 9.9.9"), "{text}");
    }
    // Compiled by Cargo without a version resource: this test program.
    for bytes in [std::fs::read(std::env::current_exe().unwrap()).unwrap(), b"MZ not a program".to_vec()] {
        let bytes = Arc::new(bytes);
        let release = Release::start(&bytes, vec![]);
        assert!(refused(&release, &release.info(bytes.len())).contains("doesn't say which version"));
    }
}

#[test]
fn a_version_that_is_not_newer_than_the_running_one_is_refused() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let exe = installed("downgrade");
    for running in ["9.9.9", "10.0.0", "unknown"] {
        let err = download_and_verify(&release.servers(), &quick(), &release.info(bytes.len()), &exe, running, &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
        assert!(format!("{err:#}").contains("not newer than the running"), "{err:#}");
        assert!(!new_path(&exe).exists());
    }
}

#[test]
fn something_else_at_the_place_of_the_download_is_left_alone() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let exe = installed("squatter");
    std::fs::create_dir(new_path(&exe)).unwrap();
    let err = download(&release, &release.info(bytes.len()), &exe).unwrap_err();
    assert!(format!("{err:#}").contains("not a regular file"), "{err:#}");
    assert!(new_path(&exe).is_dir() && release.exe_ranges().is_empty());
}

fn resume_point(range: &Option<String>) -> usize {
    range.as_deref().unwrap().strip_prefix("bytes=").unwrap().strip_suffix('-').unwrap().parse().unwrap()
}

#[test]
fn a_dropped_or_stalled_download_is_resumed() {
    let bytes = offered_exe();
    for behavior in [Behavior::DropAfter(100_000), Behavior::StallAfter(100_000, 10)] {
        let release = Release::start(&bytes, vec![behavior]);
        let exe = installed("resume");
        let started = Instant::now();
        let new = download(&release, &release.info(bytes.len()), &exe).unwrap();
        assert!(started.elapsed() < Duration::from_secs(8), "stall was not detected: {:?}", started.elapsed());
        assert_eq!(std::fs::read(new.path()).unwrap(), *bytes);
        // Resumed from the bytes that did arrive (the server may buffer a little less).
        let ranges = release.exe_ranges();
        assert_eq!(ranges.len(), 2);
        assert!((1..=100_000).contains(&resume_point(&ranges[1])), "{ranges:?}");
    }
}

#[test]
fn a_server_that_answers_200_to_a_range_request_starts_over() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![Behavior::DropAfter(80_000), Behavior::IgnoreRange]);
    let new = download(&release, &release.info(bytes.len()), &installed("resume-200")).unwrap();
    assert_eq!(std::fs::read(new.path()).unwrap(), *bytes); // no duplicated prefix
    assert_eq!(release.exe_ranges().len(), 2);
}

#[test]
fn repeated_failures_and_404_end_the_download() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![Behavior::DropAfter(0); 10]);
    assert!(refused(&release, &release.info(bytes.len())).contains("after several attempts"));
    assert_eq!(release.exe_ranges().len() as u32, quick().max_retries + 1);

    release.cdn.set("/blob/exe", Reply::Text(404, Vec::new()));
    assert!(refused(&release, &release.info(bytes.len())).contains("404"));
    assert_eq!(release.exe_ranges().len() as u32, quick().max_retries + 2);
}

#[test]
fn cancel_ends_the_download_and_removes_the_partial_file() {
    let bytes = offered_exe();
    let release = Release::start(&bytes, vec![]);
    let exe = installed("cancel");
    let cancel = AtomicBool::new(false);
    let err = download_and_verify(&release.servers(), &quick(), &release.info(bytes.len()), &exe, RUNNING, &cancel, &mut |_, _| cancel.store(true, Ordering::Relaxed)).unwrap_err();
    assert!(err.is::<Cancelled>(), "{err:#}");
    assert!(!new_path(&exe).exists());
    assert_eq!(std::fs::read(&exe).unwrap(), b"running build");
}
