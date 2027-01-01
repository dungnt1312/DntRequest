//! Self-update with several windows of the app: one process at a time touches the files beside the exe.

use crate::named_mutex::Presence;
use crate::profile_instance::path_mark;
use anyhow::Result;
use std::path::Path;

/// Held from before the download until it is dropped. It belongs to no thread and is gone when the process ends.
pub struct UpdateTurn {
    presence: Presence,
}

impl UpdateTurn {
    /// `None`: another process is updating this very exe.
    pub fn take(exe: &Path) -> Result<Option<Self>> {
        let name = format!("Local\\ReqStudio.Update.{}", path_mark(exe));
        Ok(Presence::take(&name)?.map(|presence| Self { presence }))
    }

    /// The exe was replaced and this process is about to end: until then nobody else may begin.
    pub fn keep_until_exit(self) {
        std::mem::forget(self.presence);
    }
}
