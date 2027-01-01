//! "Trust this repository": the user's word that git may be run in a repository outside the workspace
//! folder (`git_repository_location`). Kept in `<data dir>/vault/repository-trust.dat` (DPAPI), never in the
//! workspace: workspace folder -> git folder the user was shown. Another git folder needs a new yes.
//! Network and device paths are refused before the store is even read. The functions that change it
//! are for the UI; no tool, command line option or file does.

use crate::app_paths::write_file_atomic;
use crate::git_repository_check::repository_problem;
use crate::git_repository_location::{Location, Repository, locate};
use crate::trusted_collection_store::root_key;
use crate::vault_process_lock::lock_for;
use crate::windows_dpapi_secret::{protect, unprotect};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, bail};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static WRITE: Mutex<()> = Mutex::new(());

/// Canonical workspace folder -> git folder.
type Decisions = BTreeMap<String, String>;

/// What the user has to know, or to decide, about the repository of a workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepositoryAccess {
    /// No repository, or the workspace folder is one itself.
    NotNeeded,
    /// Git is not run in `repository` until the user trusts it.
    Untrusted { repository: PathBuf },
    /// `problem`: why there are no marks all the same.
    Trusted { repository: PathBuf, problem: Option<&'static str> },
    /// Cannot be trusted. `repository` is the path as it was written.
    Refused { repository: String, reason: &'static str },
}

/// Reads files, so not on the UI thread.
pub fn repository_access(ws: &Workspace) -> RepositoryAccess {
    access(ws).0
}

/// Also the repository, when git may be run in it.
pub(crate) fn access(ws: &Workspace) -> (RepositoryAccess, Option<Repository>) {
    let found = match locate(ws.root()) {
        Location::Own => return (RepositoryAccess::NotNeeded, None),
        Location::Refused(repository, reason) => return (RepositoryAccess::Refused { repository, reason }, None),
        Location::Elsewhere(found) => found,
    };
    let repository = found.git_folder.clone();
    // A store that cannot be read says yes to nothing; `trust_repository` reports what is wrong with it.
    let trusted = root_key(ws).and_then(|key| Ok(read(ws.data_dir())?.remove(&key))).ok().flatten();
    if trusted.is_none_or(|trusted| Path::new(&trusted) != repository) {
        return (RepositoryAccess::Untrusted { repository }, None);
    }
    let problem = repository_problem(ws.root(), &found);
    (RepositoryAccess::Trusted { repository, problem }, problem.is_none().then_some(found))
}

/// The user said yes to `shown`. An error when that is not (or no longer) the repository of the workspace.
pub fn trust_repository(ws: &Workspace, shown: &Path) -> Result<()> {
    match locate(ws.root()) {
        Location::Elsewhere(found) if found.git_folder == shown => {}
        Location::Refused(path, reason) => bail!("{path}: {reason}"),
        _ => bail!("the repository of this workspace is not {} any more; look at it again", shown.display()),
    }
    let repository = shown.to_str().context("the path of the repository is not valid text")?.to_string();
    let key = root_key(ws)?;
    update(ws.data_dir(), |decisions| {
        decisions.insert(key, repository);
    })
}

pub fn distrust_repository(ws: &Workspace) -> Result<()> {
    let key = root_key(ws)?;
    update(ws.data_dir(), |decisions| {
        decisions.remove(&key);
    })
}

fn file_of(data_dir: &Path) -> PathBuf {
    data_dir.join("vault").join("repository-trust.dat")
}

fn read(data_dir: &Path) -> Result<Decisions> {
    let blob = match std::fs::read(file_of(data_dir)) {
        Ok(blob) => blob,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Decisions::new()),
        Err(error) => return Err(error).context("cannot read the trusted repositories"),
    };
    let plain = unprotect(&blob).context("cannot decrypt the trusted repositories")?;
    serde_json::from_slice(&plain).map_err(|_| anyhow!("the file of trusted repositories is damaged"))
}

/// Re-reads under the lock, so a decision made elsewhere meanwhile is kept.
fn update(data_dir: &Path, edit: impl FnOnce(&mut Decisions)) -> Result<()> {
    let file = file_of(data_dir);
    let _guard = lock_for(&file, &WRITE)?;
    let mut decisions = read(data_dir)?;
    edit(&mut decisions);
    let blob = protect(&serde_json::to_vec(&decisions)?).context("cannot encrypt the trusted repositories")?;
    write_file_atomic(&file, &blob).context("cannot write the trusted repositories")?;
    bump_change_counter();
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::{RepositoryAccess, repository_access, root_key, update};
    use crate::workspace_store::Workspace;

    /// However it got there, a record does not make a network path good.
    #[test]
    fn a_record_for_a_network_path_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("req-git-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"));
        for bad in [r"\\server.invalid\share\x", "//server.invalid/share/x", r"\\?\UNC\server.invalid\share\x", r"\\.\PhysicalDrive0"] {
            std::fs::write(ws.root().join(".git"), format!("gitdir: {bad}\n")).unwrap();
            let key = root_key(&ws).unwrap();
            update(ws.data_dir(), |decisions| drop(decisions.insert(key, bad.into()))).unwrap();
            assert!(matches!(repository_access(&ws), RepositoryAccess::Refused { repository, .. } if repository == bad), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
