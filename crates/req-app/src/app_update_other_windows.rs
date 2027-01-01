//! Self-update while other windows of the app are open. They all run the one exe, so it is replaced only when this is the last
//! window, and by one process at a time (`UpdateTurn`).

use crate::profiles::profile_windows::others_of_this_exe;
use req_core::app_update_turn::UpdateTurn;
use req_core::data_root::DataRoot;
use req_core::profile_store::ProfileStore;
use std::path::Path;

/// The names of the profiles in the other windows.
#[derive(Clone, Debug)]
pub(crate) struct OthersOpen(pub Vec<String>);

impl std::fmt::Display for OthersOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Close the other DntRequest windows to update: {}.", self.0.join(", "))
    }
}

impl std::error::Error for OthersOpen {}

/// Asked before the download, and again before the exe is replaced.
pub(crate) fn require_only_window() -> Result<(), OthersOpen> {
    let others = others_of_this_exe(&ProfileStore::of_user());
    if others.is_empty() { Ok(()) } else { Err(OthersOpen(others)) }
}

pub(crate) fn take_turn(exe: &Path) -> anyhow::Result<UpdateTurn> {
    UpdateTurn::take(exe)?.ok_or_else(|| anyhow::anyhow!("another DntRequest window is updating the app right now"))
}

/// What a new process needs to open the data of this one.
pub(crate) fn same_data_arguments() -> [std::ffi::OsString; 2] {
    let root = DataRoot::current();
    match root.profile() {
        Some(key) => ["--profile".into(), key.as_str().into()],
        None => ["--data-dir".into(), root.dir.into()],
    }
}

/// At a start: deletes what an update left beside the exe, unless another process is updating it now.
pub(crate) fn clean_up(exe: &Path) {
    if let Ok(Some(_turn)) = UpdateTurn::take(exe) {
        req_core::app_update_install::cleanup_after_update(exe);
    }
}

#[cfg(test)]
mod tests {
    use super::OthersOpen;

    #[test]
    fn the_banner_names_the_windows() {
        assert_eq!(OthersOpen(vec!["Work".into(), "another window".into()]).to_string(), "Close the other DntRequest windows to update: Work, another window.");
    }
}
