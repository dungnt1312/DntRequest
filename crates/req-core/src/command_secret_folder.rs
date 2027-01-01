//! Where a command secret runs. Interpreters load modules and tools load settings from there, so without a folder of the
//! user it is a new one in the data folder of the app: nobody, a git pull included, can have put anything into it.

use crate::app_paths::now_ms;
use crate::command_secret::CommandSecret;
use crate::workspace_store::Workspace;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// A folder this old belongs to no run any more: a time limit is minutes at most.
const LEFT_BEHIND_MS: u64 = 24 * 60 * 60 * 1000;

fn own_folders(ws: &Workspace) -> PathBuf {
    ws.data_dir().join("command-folders")
}

/// The one the user named.
pub(crate) fn named_folder(command: &CommandSecret) -> Option<PathBuf> {
    command.working_folder.as_deref().map(str::trim).filter(|folder| !folder.is_empty()).map(PathBuf::from)
}

/// What a relative argument starts from. Without a folder of the user nothing is there, as when it runs.
pub(crate) fn lookup_folder(command: &CommandSecret, ws: &Workspace) -> PathBuf {
    named_folder(command).unwrap_or_else(|| own_folders(ws).join("none"))
}

/// The folder of one run. One of the app goes with it.
pub(crate) struct RunFolder {
    path: PathBuf,
    own: bool,
}

impl RunFolder {
    pub fn open(command: &CommandSecret, ws: &Workspace) -> std::io::Result<Self> {
        if let Some(path) = named_folder(command) {
            return Ok(Self { path, own: false });
        }
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let folders = own_folders(ws);
        std::fs::create_dir_all(&folders)?;
        remove_left_behind(&folders);
        let path = folders.join(format!("{}-{}-{}", now_ms(), std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        // An error when it is there already, so it is always empty.
        std::fs::create_dir(&path)?;
        Ok(Self { path, own: true })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RunFolder {
    fn drop(&mut self) {
        if self.own {
            // Fails while a process the command left behind runs there; a later run removes it.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn remove_left_behind(folders: &Path) {
    let old = |name: &str| name.split('-').next().and_then(|at| at.parse::<u64>().ok()).is_some_and(|at| now_ms().saturating_sub(at) > LEFT_BEHIND_MS);
    for entry in std::fs::read_dir(folders).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_str().is_some_and(old)) {
        let _ = std::fs::remove_dir_all(entry.path());
    }
}
