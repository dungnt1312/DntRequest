//! Where the app keeps things: its own data folder (`%APPDATA%\ReqStudio`: settings, chats,
//! history) and the default workspace folder holding the collections
//! (`%USERPROFILE%\Documents\ReqStudio`). Plus the two small file/time helpers every store uses.

use crate::data_root::DataRoot;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The data folder of this process, decided in `data_root`: `%APPDATA%\ReqStudio`, that of another profile, or a custom one.
pub fn app_data_dir() -> PathBuf {
    DataRoot::current().dir
}

/// `%USERPROFILE%\Documents\ReqStudio`, or the folder of another profile: collections live here unless the owner picks another.
pub fn default_workspace_dir() -> PathBuf {
    DataRoot::current().workspace_folder(&documents_dir())
}

pub fn documents_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents")
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Writes `bytes` to a unique temp file next to `path`, then renames it over `path`: readers see
/// the old or the new content, never a half-written file. The temp file is removed on failure.
/// The bytes are on the disk before the rename, so a power cut leaves the old or the new content too.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace_file(path, bytes, true)
}

/// The same without waiting for the disk: after a power cut the file may be empty or full of zeros. Only for a second
/// copy of what `write_file_atomic` has written.
pub(crate) fn write_file_atomic_unflushed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace_file(path, bytes, false)
}

fn replace_file(path: &Path, bytes: &[u8], flush: bool) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(format!(".{}-{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let tmp = path.with_file_name(name);
    let result = write_new(&tmp, bytes, flush).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn write_new(path: &Path, bytes: &[u8], flush: bool) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    if flush { file.sync_all() } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("req-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.json");
        write_file_atomic(&file, b"one").unwrap();
        write_file_atomic(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        write_file_atomic_unflushed(&file, b"three").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"three");
        // A folder cannot be replaced: the error is told and the temp file goes.
        std::fs::create_dir(dir.join("folder")).unwrap();
        assert!(write_file_atomic(&dir.join("folder"), b"x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
