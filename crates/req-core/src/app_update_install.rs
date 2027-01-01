//! Self-update, part 2: install a release found by `app_update_check`.
//! 1. `download_and_verify`: the portable exe goes to `<exe>.new` next to the running exe (same volume, so the swap is
//!    a rename), a file made for this download. Its size must be the announced one, its SHA-256 the one of the release's
//!    `.sha256`, its embedded version the one of the tag and newer than the running one. From the hash check on
//!    nobody else can change the file (`app_update_exe_file`). Up to here it is never run.
//! 2. `self_check`: `<exe>.new --self-check` must exit 0.
//! 3. `swap_in`: hashed once more, then running exe → `<exe>.old` (Windows allows renaming a running exe), `.new` →
//!    exe path. A failure in between puts the old exe back.
//! 4. The app starts the new exe and quits; if starting fails, `roll_back` restores the old one.
//! 5. The new exe calls `cleanup_after_update` once its window is open: only then is `.old` deleted.

use crate::app_update_check::UpdateInfo;
use crate::app_update_download::{Cancelled, Download, DownloadOptions, fetch_checksum};
use crate::app_update_exe_file::{VerifiedExe, bad_path, create_exclusive, new_path, old_path, remove_leftover};
use crate::app_update_exe_version::require_version;
use crate::app_update_http::download_client;
use crate::app_update_source::UpdateServers;
use anyhow::{Context, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Downloads the update next to `exe` and checks everything about it, the self-check included; on any failure
/// `<exe>.new` is gone. `current` is the running version, `on_progress(done, total)` is called while downloading, and
/// setting `cancel` ends it with [`Cancelled`].
pub fn download_update(info: &UpdateInfo, exe: &Path, current: &str, cancel: &AtomicBool, on_progress: &mut dyn FnMut(u64, u64)) -> Result<VerifiedExe> {
    let new = download_and_verify(&UpdateServers::github(), &DownloadOptions::default(), info, exe, current, cancel, on_progress)?;
    let checked = self_check(new.path()).and_then(|()| if cancel.load(Ordering::Relaxed) { Err(Cancelled.into()) } else { Ok(()) });
    match checked {
        Ok(()) => Ok(new),
        Err(err) => {
            drop(new); // it keeps the file from being deleted
            discard_download(exe);
            Err(err)
        }
    }
}

/// `download_update` without running the file.
pub fn download_and_verify(
    servers: &UpdateServers,
    options: &DownloadOptions,
    info: &UpdateInfo,
    exe: &Path,
    current: &str,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<VerifiedExe> {
    let client = download_client(servers)?;
    let expected = fetch_checksum(&client, info)?;
    let new = new_path(exe);
    remove_leftover(&new)?;
    let mut file = create_exclusive(&new)?;
    let written = Download { client: &client, options, info, cancel, on_progress }.run(&mut file);
    // Windows does not start a file that is open for writing. `VerifiedExe::open` hashes what is there afterwards.
    drop(file);
    let result = written.and_then(|()| VerifiedExe::open(&new, &expected)).and_then(|verified| {
        require_version(verified.path(), &info.version, current)?;
        Ok(verified)
    });
    if result.is_err() {
        discard_download(exe);
    }
    result
}

/// How long the downloaded exe gets to answer `--self-check`.
pub const SELF_CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// Runs `new --self-check` hidden; it must exit with code 0 within [`SELF_CHECK_TIMEOUT`].
/// Catches a build that is intact (hash ok) but cannot start (missing DLL, blocked by AV, ...).
pub fn self_check(new: &Path) -> Result<()> {
    run_self_check_with(new, &["--self-check"], SELF_CHECK_TIMEOUT)
}

/// `Command::new(path)` passes the full path as the application name, so a `<exe>.new` file
/// without an `.exe` extension starts fine on Windows.
pub fn run_self_check_with(program: &Path, args: &[&str], timeout: Duration) -> Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().context("the new version doesn't run (couldn't start the process)")?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait().context("couldn't monitor the new version during its self-test")? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => anyhow::bail!("the new version failed its self-test ({status})"),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("the new version didn't respond to its self-test (over {} seconds)", timeout.as_secs());
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Removes a partial / finished `<exe>.new`. Best effort: while a download is writing it the file stays, and the next
/// start removes it.
pub fn discard_download(exe: &Path) {
    let _ = remove_leftover(&new_path(exe));
}

/// Puts `new` at `exe`'s path, keeping the running exe as `<exe>.old`. On failure the old exe is
/// back at `exe`; if even that fails, the error says where the old exe is.
pub fn swap_in(exe: &Path, mut new: VerifiedExe) -> Result<()> {
    new.verify()?;
    swap_in_with(exe, &|from, to| std::fs::rename(from, to), &|to| new.rename_to(to))
}

/// `swap_in` with injectable renames (tests make steps fail); `place_new` puts the new exe at the given path.
pub fn swap_in_with(exe: &Path, rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>, place_new: &dyn Fn(&Path) -> std::io::Result<()>) -> Result<()> {
    let old = old_path(exe);
    remove_leftover(&old)?;
    rename(exe, &old).context("couldn't rename the running exe")?;
    if let Err(err) = place_new(exe) {
        return match rename(&old, exe) {
            Ok(()) => Err(err).context("couldn't put the new exe in place"),
            Err(restore) => Err(anyhow::anyhow!(
                "couldn't put the new exe in place ({err}) and couldn't restore the old exe ({restore}); the old version is at {}",
                old.display()
            )),
        };
    }
    Ok(())
}

/// After `swap_in`, when the new exe cannot be started: the old exe goes back to `exe`.
/// Renames only (the new exe may be locked by an AV scan, which blocks deleting but not always
/// renaming): exe → `.bad`, `.old` → exe, then `.bad` is deleted best effort.
pub fn roll_back(exe: &Path) -> Result<()> {
    let old = old_path(exe);
    let bad = bad_path(exe);
    anyhow::ensure!(old.exists(), "no old version left to restore");
    let _ = remove_leftover(&bad);
    let parked = exe.exists();
    if parked {
        std::fs::rename(exe, &bad).context("couldn't move the new exe aside")?;
    }
    if let Err(err) = std::fs::rename(&old, exe) {
        if parked {
            let _ = std::fs::rename(&bad, exe);
        }
        return Err(err).context("couldn't restore the old exe");
    }
    let _ = remove_leftover(&bad);
    Ok(())
}

/// First start after an update: removes `<exe>.old` and leftover `<exe>.new` / `<exe>.bad`.
/// Best effort; call it once the main window is open.
pub fn cleanup_after_update(exe: &Path) {
    for path in [old_path(exe), new_path(exe), bad_path(exe)] {
        let _ = remove_leftover(&path);
    }
}
