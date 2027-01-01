//! Whose secrets are hidden from the AI provider: those of the chat's own project, of every project a panel shows, and of
//! those that were open while the composer held something. Too many rather than too few: text copied in one
//! project is easily sent in the chat of another.

use crate::chat_outbound_redaction::workspace_secrets;
use crate::project_ref::{ProjectKey, ProjectRef};
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};

fn add_missing(list: &mut Vec<Workspace>, more: &[Workspace]) {
    for ws in more {
        if !list.iter().any(|known| ProjectKey::of(known) == ProjectKey::of(ws)) {
            list.push(ws.clone());
        }
    }
}

/// The projects that were open while the composer held text or an attachment. One closed since still counts.
#[derive(Default)]
pub struct ComposerProjects(Vec<Workspace>);

impl ComposerProjects {
    pub fn note(&mut self, open: &[Workspace]) {
        add_missing(&mut self.0, open);
    }

    /// Only when the text is gone for good, so that no undo brings it back.
    pub fn forget(&mut self) {
        self.0.clear();
    }
}

/// `own`, the project of the chat, comes first: a value that several projects know gets its name.
pub fn projects_to_hide(own: Option<&Workspace>, open: &[Workspace], typed_in: &ComposerProjects) -> Vec<Workspace> {
    let mut all: Vec<Workspace> = own.cloned().into_iter().collect();
    add_missing(&mut all, open);
    add_missing(&mut all, &typed_in.0);
    all
}

/// All their secrets as one set. An error, so that nothing is sent, when those of one cannot be read.
pub fn secrets_of_projects(projects: &[Workspace]) -> Result<SecretSet> {
    let mut all = SecretSet::default();
    for ws in projects {
        let secrets = workspace_secrets(ws)
            .with_context(|| format!("the secrets of project {} can't be read, so nothing was sent. If it is closed, empty the message and start a new chat", ProjectRef::of(ws).name))?;
        all.merge(secrets);
    }
    Ok(all)
}