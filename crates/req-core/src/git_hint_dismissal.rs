//! "Git marks are off", put away by the user: `<data dir>/dismissed-git-hints.json`, workspace folder ->
//! repository the hint was about. Another repository shows it again. It only hides a row: git is not run
//! because of it (`git_repository_trust` decides that). For the UI; no tool, command line option or
//! workspace file reads or sets it.

use crate::app_paths::write_file_atomic;
use crate::git_repository_trust::RepositoryAccess;
use crate::trusted_collection_store::root_key;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The repository whose hint is put away in one workspace.
#[derive(Debug, Default, PartialEq)]
pub struct GitHintDismissal(Option<String>);

/// Only a hint about a repository that is not trusted: after a yes the user wants to know why there are
/// no marks.
fn repository_of(access: &RepositoryAccess) -> Option<String> {
    match access {
        RepositoryAccess::Untrusted { repository } => Some(repository.to_string_lossy().into_owned()),
        RepositoryAccess::Refused { repository, .. } => Some(repository.clone()),
        RepositoryAccess::NotNeeded | RepositoryAccess::Trusted { .. } => None,
    }
}

fn file_of(data_dir: &Path) -> PathBuf {
    data_dir.join("dismissed-git-hints.json")
}

/// A missing or damaged file only means that hints show again.
fn read(data_dir: &Path) -> BTreeMap<String, String> {
    std::fs::read(file_of(data_dir)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

impl GitHintDismissal {
    pub fn load(ws: &Workspace) -> Self {
        Self(root_key(ws).ok().and_then(|key| read(ws.data_dir()).remove(&key)))
    }

    pub fn can_dismiss(access: &RepositoryAccess) -> bool {
        repository_of(access).is_some()
    }

    pub fn hides(&self, access: &RepositoryAccess) -> bool {
        self.0.is_some() && self.0 == repository_of(access)
    }

    /// Hidden from now on; an error means that it will be back after a restart.
    pub fn dismiss(&mut self, ws: &Workspace, access: &RepositoryAccess) -> Result<()> {
        let Some(repository) = repository_of(access) else { return Ok(()) };
        self.0 = Some(repository.clone());
        let mut all = read(ws.data_dir());
        all.insert(root_key(ws)?, repository);
        std::fs::create_dir_all(ws.data_dir()).context("cannot create the app data folder")?;
        write_file_atomic(&file_of(ws.data_dir()), &serde_json::to_vec_pretty(&all)?).context("cannot remember the dismissed hint")
    }
}
