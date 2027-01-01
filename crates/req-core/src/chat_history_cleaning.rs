//! Cleans the chats saved by earlier versions, once: each goes through `masked_for_disk` with the secrets
//! of every vault of this computer, since a saved chat does not say which workspace it was about. Only
//! a value that is a secret now can be recognised.

use crate::app_paths::{app_data_dir, write_file_atomic};
use crate::chat_history_store::{Conversation, chat_files, history_lock, masked_for_disk};
use crate::cookie_jar_store::read_cookies;
use crate::environment_migration::add_unmoved_secrets;
use crate::secret_mask::SecretSet;
use crate::secret_vault::{read_vault, vault_ids};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use std::path::Path;

/// Raise it when the cleaning learns something new: every saved chat is then looked at again.
pub const CLEANING_VERSION: u32 = 1;
const MARKER: &str = "chats-cleaned-at-version";

#[derive(Debug, Default, PartialEq)]
pub struct CleaningReport {
    pub rewritten: usize,
    /// Files that are no chat; they are left as they are.
    pub unreadable: usize,
}

/// `add` for every vault, also after one that fails; the first failure is returned.
fn add_vault_secrets(data_dir: &Path, set: &mut SecretSet) -> Result<()> {
    let mut result = Ok(());
    for id in vault_ids(data_dir)? {
        let added = read_vault(data_dir, &id).map(|data| data.iter().for_each(|data| data.add_secrets(set)));
        let cookies = read_cookies(data_dir, &id).map(|cookies| cookies.add_values(set));
        result = result.and(added).and(cookies);
    }
    result
}

fn is_done(marker: &Path) -> bool {
    std::fs::read_to_string(marker).ok().and_then(|text| text.trim().parse::<u32>().ok()).is_some_and(|version| version >= CLEANING_VERSION)
}

/// Whether the file was rewritten; `None` when it holds no chat.
fn clean(file: &Path, secrets: &SecretSet) -> Result<Option<bool>> {
    let bytes = std::fs::read(file).context("cannot read a saved chat")?;
    let Ok(chat) = serde_json::from_slice::<Conversation>(&bytes) else { return Ok(None) };
    let before = serde_json::to_vec(&chat)?;
    let after = serde_json::to_vec(&masked_for_disk(chat, secrets))?;
    if before != after {
        write_file_atomic(file, &after).context("cannot rewrite a saved chat")?;
    }
    Ok(Some(before != after))
}

/// Call at start-up, off the UI thread. `workspace` = the open one, whose v0.1 environments may not be in
/// a vault yet. On an error the rest was cleaned all the same, and the next start does it again.
pub fn clean_saved_chats(workspace: Option<&Workspace>) -> Result<CleaningReport> {
    let data_dir = app_data_dir();
    let marker = data_dir.join(MARKER);
    let mut report = CleaningReport::default();
    if is_done(&marker) {
        return Ok(report);
    }
    // Nobody may open or save a chat meanwhile: the old text would come back with the next save.
    let _guard = history_lock();
    let mut secrets = SecretSet::default();
    // Those not moved first: a file goes only after its values are in a vault.
    let mut result = workspace.map_or(Ok(()), |ws| add_unmoved_secrets(ws, &mut secrets));
    result = result.and(add_vault_secrets(&data_dir, &mut secrets));
    for file in chat_files() {
        match clean(&file, &secrets) {
            Ok(Some(rewritten)) => report.rewritten += usize::from(rewritten),
            Ok(None) => report.unreadable += 1,
            Err(error) => result = result.and(Err(error)),
        }
    }
    result.context("not every saved chat could be cleaned of secrets; the next start tries again")?;
    std::fs::create_dir_all(&data_dir).and_then(|()| write_file_atomic(&marker, CLEANING_VERSION.to_string().as_bytes())).context("cannot note that the saved chats are clean")?;
    Ok(report)
}
