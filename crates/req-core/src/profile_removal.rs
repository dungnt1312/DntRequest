//! Deleting a profile: its data root and its entry, all or nothing as long as that is possible. What it may delete follows from
//! the id of a listed profile alone and has to lie directly in the folder of the profiles, with no link on the way.

use crate::named_mutex::{Presence, exists};
use crate::profile_registry::{ProfileId, ProfileKey};
use crate::profile_store::ProfileStore;
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::time::Duration;

const OPEN: &str = "This profile is open. Close its window first.";

impl ProfileStore {
    /// `typed`: the name as the user typed it to confirm. Returns a folder that could not be deleted completely, when the
    /// profile itself is gone.
    pub fn delete(&self, key: &ProfileKey, typed: &str) -> Result<Option<PathBuf>> {
        let ProfileKey::Other(id) = key else { bail!("The Default profile cannot be deleted.") };
        let name = self.load().registry.profile(id).context("This profile is no longer in the list.")?.name.clone();
        ensure!(typed.trim() == name, "Type the name of the profile to delete it.");
        // Held until the end: whoever starts this profile meanwhile finds it taken.
        let _held = Presence::take(&self.dirs().instance_name(key))?.context(OPEN)?;
        ensure!(!exists(&self.dirs().run_name(key)), "A run from the command line has this profile open. Wait until it ends.");
        let root = self.dirs().checked_profile_root(id)?;
        let parked = if root.exists() { Some(self.park(id, &root)?) } else { None };
        let forgotten = self.change(|registry| {
            registry.profiles.retain(|profile| profile.id != *id);
            Ok(())
        });
        if let (Err(_), Some(parked)) = (&forgotten, &parked) {
            // Still in the list, so its data has to be where it was.
            std::fs::rename(parked, &root).with_context(|| format!("The data of the profile is now in {}.", parked.display()))?;
        }
        forgotten?;
        // Links in it are removed, not followed.
        Ok(parked.filter(|parked| std::fs::remove_dir_all(parked).is_err() && parked.exists()))
    }

    /// Windows renames a folder only when no file in it is open. A virus scanner may have one for a moment.
    fn park(&self, id: &ProfileId, root: &Path) -> Result<PathBuf> {
        let parked = self.dirs().parked_root(id);
        let mut tries = 0;
        while let Err(error) = std::fs::rename(root, &parked) {
            tries += 1;
            if tries == 10 {
                return Err(error).context("Files of this profile are in use, so nothing was deleted. Close the programs that use them and try again.");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(parked)
    }
}

/// Bytes below `dir`, from the folder entries alone: no file is opened and no link followed.
pub fn folder_size(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|entry| Some((entry.path(), entry.metadata().ok()?))).map(|(path, found)| if found.is_dir() { folder_size(&path) } else { found.len() }).sum()
}
