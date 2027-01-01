//! A throw-away copy of the workspace's own files, on which a reviewed turn runs its write tools:
//! later tools of the turn see the staged state while the real files stay untouched. It has its own
//! data folder, so it holds no secrets and never touches a vault binding.

use crate::agent_approval_settings::copy_agent_approvals;
use crate::app_paths::now_ms;
use crate::dashboard_panel_store::PANEL_SUFFIX;
use crate::folder_colors::copy_colors;
use crate::openapi_import_state::STATE_FILE;
use crate::scheduled_check_store::CHECKS_FILE;
use crate::workspace_store::{REQUEST_SUFFIX, TRASH_DIR, Workspace};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct StagingWorkspace {
    dir: PathBuf,
    pub workspace: Workspace,
}

fn is_workspace_file(name: &str) -> bool {
    name.ends_with(REQUEST_SUFFIX) || name.ends_with(".env.json") || name.ends_with(PANEL_SUFFIX) || ["order.json", "collection.json", "folder.json", CHECKS_FILE, STATE_FILE].contains(&name)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        // `file_type` does not follow links, so a linked folder is not walked into.
        let kind = entry.file_type()?;
        if kind.is_dir() && !text.eq_ignore_ascii_case(TRASH_DIR) && text != ".git" && text != "node_modules" {
            copy_tree(&entry.path(), &to.join(&name))?;
        } else if kind.is_file() && is_workspace_file(&text) {
            std::fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

impl StagingWorkspace {
    pub fn copy_of(real: &Workspace) -> Result<Self> {
        let made = Self::filled(real, |root| copy_tree(real.root(), root))?;
        copy_colors(real, &made.workspace)?;
        Ok(made)
    }

    /// Without anything of `real` but the names that are taken there.
    pub fn empty_beside(real: &Workspace) -> Result<Self> {
        Self::filled(real, |root| {
            std::fs::create_dir_all(root)?;
            for entry in std::fs::read_dir(real.root())? {
                let entry = entry?;
                if entry.path().is_dir() {
                    std::fs::create_dir(root.join(entry.file_name()))?;
                }
            }
            Ok(())
        })
    }

    fn filled(real: &Workspace, fill: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = format!("{}-{}-{}", std::process::id(), now_ms(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let dir = real.data_dir().join("chat-staging").join(unique);
        let root = dir.join("workspace");
        // Made first, so that a failure leaves nothing behind either.
        let mut made = Self { workspace: real.clone(), dir };
        fill(&root).context("couldn't prepare the review copy of the workspace")?;
        // The tools say of a staged change what will be so once it is applied.
        copy_agent_approvals(real.data_dir(), &made.dir.join("data"))?;
        made.workspace = Workspace::open(root)?.with_data_dir(made.dir.join("data"));
        Ok(made)
    }
}

impl Drop for StagingWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
