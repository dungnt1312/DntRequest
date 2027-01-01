//! Keeps two processes (the app and `ReqStudio.exe run`) from changing one file of the vault at the
//! same moment: whoever reads, changes and writes holds an exclusive lock on `vault-locks/<name>.lock`.
//! Windows drops the lock when its process ends in any way, so none is ever left behind. A lock file
//! stays empty and is not deleted: removing it while somebody waits for it would give two owners.

use anyhow::{Context, Result, bail};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(5);

/// Held until it is dropped.
pub(crate) struct ProcessLock {
    _file: File,
    /// Threads of one process take turns here, without asking the file system again and again.
    _threads: MutexGuard<'static, ()>,
}

/// `file` lies in the vault folder, which is made when missing. `threads` belongs to its kind of file.
pub(crate) fn lock_for(file: &Path, threads: &'static Mutex<()>) -> Result<ProcessLock> {
    lock_within(file, threads, WAIT)
}

fn lock_within(file: &Path, threads: &'static Mutex<()>, wait: Duration) -> Result<ProcessLock> {
    let guard = threads.lock().unwrap_or_else(PoisonError::into_inner);
    let mut name = file.file_name().context("the vault file has no name")?.to_os_string();
    name.push(".lock");
    let vault = file.parent().context("the vault file has no folder")?;
    let locks = vault.with_file_name("vault-locks");
    [vault, &locks].into_iter().try_for_each(std::fs::create_dir_all).context("cannot create the vault folder")?;
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(locks.join(name)).context("cannot open the lock of the secret vault")?;
    let until = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(ProcessLock { _file: lock, _threads: guard }),
            Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(RETRY),
            Err(TryLockError::WouldBlock) => bail!("the secret vault is in use by another DntRequest process; nothing was changed"),
            Err(TryLockError::Error(error)) => return Err(error).context("cannot lock the secret vault"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lock_for, lock_within};
    use std::sync::Mutex;
    use std::time::Duration;

    /// Two mutexes stand for two processes: only the file keeps them apart.
    static ONE: Mutex<()> = Mutex::new(());
    static OTHER: Mutex<()> = Mutex::new(());

    #[test]
    fn the_second_owner_waits_and_gives_up_after_a_while() {
        let dir = std::env::temp_dir().join(format!("req-lock-{}", std::process::id()));
        let file = dir.join("vault").join("a.vault");
        let held = lock_for(&file, &ONE).unwrap();
        let error = lock_within(&file, &OTHER, Duration::from_millis(50)).err().unwrap().to_string();
        assert!(error.contains("in use by another"), "{error}");
        let waiting = std::thread::spawn({
            let file = file.clone();
            move || lock_for(&file, &OTHER).map(drop)
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waiting.is_finished());
        drop(held);
        waiting.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
