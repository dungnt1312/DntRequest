//! Self-update install: the hold on the verified exe, the self-check and the swap / roll-back / cleanup, in temp folders.

mod app_update_common;

use app_update_common::{sha256_hex, temp_dir};
use req_core::app_update_exe_file::{VerifiedExe, bad_path, create_exclusive, new_path, old_path, remove_leftover};
use req_core::app_update_install::{cleanup_after_update, roll_back, swap_in, swap_in_with};
use std::path::Path;
use std::time::Duration;

/// `<exe>.new` with `content`, verified.
fn verified_new(exe: &Path, content: &[u8]) -> VerifiedExe {
    std::fs::write(new_path(exe), content).unwrap();
    VerifiedExe::open(&new_path(exe), &sha256_hex(content).to_uppercase()).unwrap()
}

#[test]
fn a_file_with_another_hash_is_not_verified() {
    let file = temp_dir("sha").join("a.bin");
    std::fs::write(&file, b"abc").unwrap();
    // sha256("abc")
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(sha256_hex(b"abc"), abc);
    let mut held = VerifiedExe::open(&file, abc).unwrap();
    held.verify().unwrap(); // a second time from the start of the file
    drop(held);
    assert!(VerifiedExe::open(&file, &"0".repeat(64)).is_err());
}

#[test]
fn an_exclusive_file_is_never_an_existing_one() {
    let path = temp_dir("exclusive").join("ReqStudio.exe.new");
    std::fs::write(&path, b"x").unwrap();
    assert!(create_exclusive(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"x");
    remove_leftover(&path).unwrap();
    let file = create_exclusive(&path).unwrap();
    // Nobody else writes to it meanwhile.
    assert!(!cfg!(windows) || std::fs::OpenOptions::new().write(true).open(&path).is_err());
    drop(file);
    remove_leftover(&path).unwrap();
    remove_leftover(&path).unwrap(); // nothing there is fine
}

/// A junction needs no special right, unlike a symbolic link.
#[cfg(windows)]
#[test]
fn a_link_at_the_place_of_the_download_is_refused_and_kept() {
    let dir = temp_dir("link");
    let (elsewhere, link) = (dir.join("elsewhere"), dir.join("ReqStudio.exe.new"));
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep"), b"x").unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&elsewhere).output().unwrap();
    assert!(made.status.success());
    assert!(remove_leftover(&link).unwrap_err().to_string().contains("not a regular file"));
    assert!(create_exclusive(&link).is_err());
    assert!(VerifiedExe::open(&link, &"0".repeat(64)).is_err());
    cleanup_after_update(&dir.join("ReqStudio.exe"));
    assert!(std::fs::symlink_metadata(&link).is_ok() && elsewhere.join("keep").exists());
}

#[test]
fn swap_roll_back_and_cleanup() {
    let dir = temp_dir("swap");
    let exe = dir.join("ReqStudio.exe");
    std::fs::write(&exe, b"old build").unwrap();
    std::fs::write(old_path(&exe), b"stale old").unwrap(); // left from an earlier update

    swap_in(&exe, verified_new(&exe, b"new build")).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new build");
    assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"old build");
    assert!(!new_path(&exe).exists());

    // The new exe could not be started → old one back in place (rename based, no `.bad` left,
    // even when a stale `.bad` was lying around).
    std::fs::write(bad_path(&exe), b"stale bad").unwrap();
    roll_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"old build");
    assert!(!old_path(&exe).exists() && !bad_path(&exe).exists());
    assert!(roll_back(&exe).is_err()); // nothing left to restore; exe untouched
    assert_eq!(std::fs::read(&exe).unwrap(), b"old build");

    // Swap fails half-way → the running exe is restored.
    let gone = |_: &Path| Err(std::io::ErrorKind::NotFound.into());
    assert!(swap_in_with(&exe, &|from, to| std::fs::rename(from, to), &gone).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"old build");
    assert!(!old_path(&exe).exists());

    // Next start after a successful update removes .old and stray .new / .bad.
    swap_in(&exe, verified_new(&exe, b"new build")).unwrap();
    std::fs::write(new_path(&exe), b"stray").unwrap();
    std::fs::write(bad_path(&exe), b"stray").unwrap();
    cleanup_after_update(&exe);
    assert!(!old_path(&exe).exists() && !new_path(&exe).exists() && !bad_path(&exe).exists());
    assert_eq!(std::fs::read(&exe).unwrap(), b"new build");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn swap_reports_a_failed_restore_and_where_the_old_exe_is() {
    let dir = temp_dir("swap-restore-fail");
    let exe = dir.join("ReqStudio.exe");
    std::fs::write(&exe, b"old build").unwrap();
    std::fs::write(new_path(&exe), b"new build").unwrap();
    // Putting `.new` into place and restoring `.old` both fail; only exe → `.old` works.
    let rename = |from: &std::path::Path, to: &std::path::Path| {
        if to == exe.as_path() { Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "locked")) } else { std::fs::rename(from, to) }
    };
    let err = swap_in_with(&exe, &rename, &|to| rename(&new_path(&exe), to)).unwrap_err();
    let text = format!("{err:#}");
    assert!(text.contains("couldn't restore the old exe") && text.contains(&old_path(&exe).display().to_string()), "{text}");
    assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"old build"); // still recoverable by hand
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `<exe>.new` file (no `.exe` extension) must start by its full path; exit code and timeout
/// decide the outcome. `cmd.exe` stands in for the new build.
#[cfg(windows)]
#[test]
fn self_check_runs_extensionless_file_and_judges_exit_code_and_timeout() {
    use req_core::app_update_install::run_self_check_with;
    let cmd = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
    let dir = temp_dir("selfcheck");
    let exe = dir.join("ReqStudio.exe");
    let new = new_path(&exe); // ReqStudio.exe.new
    std::fs::copy(&cmd, &new).unwrap();

    // Also while the updater holds the file.
    let held = VerifiedExe::open(&new, &sha256_hex(&std::fs::read(&cmd).unwrap())).unwrap();
    run_self_check_with(&new, &["/c", "exit", "0"], Duration::from_secs(10)).unwrap();
    drop(held);
    let err = run_self_check_with(&new, &["/c", "exit", "3"], Duration::from_secs(10)).unwrap_err();
    assert!(format!("{err:#}").contains("failed"), "{err:#}");
    // Never answers: killed at the timeout.
    let started = std::time::Instant::now();
    let err = run_self_check_with(&new, &["/c", "ping", "-n", "30", "127.0.0.1", ">nul"], Duration::from_millis(500)).unwrap_err();
    assert!(format!("{err:#}").contains("didn't respond"), "{err:#}");
    assert!(started.elapsed() < Duration::from_secs(8));
    // Not an executable at all. A separate file: Windows may keep the image of the process
    // killed above locked for a moment, so overwriting `new` here fails now and then.
    let broken = dir.join("broken.exe.new");
    std::fs::write(&broken, b"not an exe").unwrap();
    assert!(run_self_check_with(&broken, &[], Duration::from_secs(5)).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The parked new exe cannot be renamed away (a directory squats on the `.bad` name is not
/// possible to delete as a file): roll back must fail without losing the old build.
#[test]
fn roll_back_failure_keeps_old_build_recoverable() {
    let dir = temp_dir("rollback-fail");
    let exe = dir.join("ReqStudio.exe");
    std::fs::write(&exe, b"new build").unwrap();
    std::fs::write(old_path(&exe), b"old build").unwrap();
    // A non-empty directory named `<exe>.bad`: remove_file cannot clear it and rename onto it fails.
    std::fs::create_dir_all(bad_path(&exe)).unwrap();
    std::fs::write(bad_path(&exe).join("keep"), b"x").unwrap();
    assert!(roll_back(&exe).is_err());
    assert_eq!(std::fs::read(&exe).unwrap(), b"new build");
    assert_eq!(std::fs::read(old_path(&exe)).unwrap(), b"old build"); // still there for a manual restore
    let _ = std::fs::remove_dir_all(&dir);
}
