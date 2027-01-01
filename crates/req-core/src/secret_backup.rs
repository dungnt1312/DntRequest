//! Settings > Storage > "Back up secrets": the secrets of the open workspace in one file with a password, because the
//! vaults themselves can be read by one Windows user on one computer only. For the user's own click: no tool, command
//! line or hook calls this or `secret_backup_restore` (a test names the calling files).

use crate::app_paths::write_file_atomic;
use crate::secret_backup_contents::BackupContents;
use crate::secret_backup_file::seal;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Also keeps the file from agents, beside its first bytes (`request_file_access`).
pub const BACKUP_EXTENSION: &str = "dntsecrets";
pub const MIN_PASSWORD_CHARS: usize = 12;

const TOO_SHORT: &str = "The password needs at least 12 characters.";

/// Wiped when it is dropped. What the text field of the dialog holds itself is not.
pub type Password = Zeroizing<String>;

/// Why a new password cannot be used.
pub fn password_problem(password: &str, repeated: &str) -> Option<&'static str> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Some(TOO_SHORT);
    }
    (password != repeated).then_some("The two passwords are not the same.")
}

/// How much there is of each kind, for the user.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Amounts {
    pub secrets: usize,
    pub sign_ins: usize,
    pub commands: usize,
    pub hosts: usize,
    /// Environments with a production mark or choices about who can send.
    pub settings: usize,
}

impl Amounts {
    pub(crate) fn add(&mut self, other: &Self) {
        self.secrets += other.secrets;
        self.sign_ins += other.sign_ins;
        self.commands += other.commands;
        self.hosts += other.hosts;
        self.settings += other.settings;
    }

    /// "2 secrets, 1 command": what there is none of is not named.
    pub fn text(&self) -> String {
        let kinds = [(self.secrets, "secret"), (self.sign_ins, "OAuth 2 sign-in"), (self.commands, "secret command"), (self.hosts, "allowed host"), (self.settings, "environment setting")];
        let named: Vec<String> = kinds.into_iter().filter(|(number, _)| *number > 0).map(|(number, what)| count(number, what)).collect();
        if named.is_empty() { "nothing".into() } else { named.join(", ") }
    }
}

/// "1 secret", "2 secrets".
pub(crate) fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

/// What a backup of the workspace holds, and what it cannot.
#[derive(Clone)]
pub struct BackupScope {
    pub collections: usize,
    pub amounts: Amounts,
    /// Collections whose secrets belong to another folder: that of a copy, or the one they were in before they were moved.
    pub skipped: Vec<String>,
}

impl BackupScope {
    fn of(contents: &BackupContents, skipped: Vec<String>) -> Self {
        let mut amounts = Amounts::default();
        contents.collections.iter().for_each(|collection| amounts.add(&collection.amounts()));
        Self { collections: contents.collections.len(), amounts, skipped }
    }

    pub fn text(&self) -> String {
        format!("{} of {}", self.amounts.text(), count(self.collections, "collection"))
    }

    pub fn skipped_text(&self) -> Option<String> {
        (!self.skipped.is_empty()).then(|| format!("Not in the backup: {}. The secrets stored under the id of this collection belong to another folder.", self.skipped.join(", ")))
    }
}

/// For the dialog, before anything is written.
pub fn backup_scope(ws: &Workspace) -> Result<BackupScope> {
    let (contents, skipped) = BackupContents::of(ws)?;
    Ok(BackupScope::of(&contents, skipped))
}

pub struct BackupWritten {
    /// With the extension, which the chosen name may not have had.
    pub file: PathBuf,
    pub scope: BackupScope,
}

fn with_extension(file: &Path) -> Result<PathBuf> {
    if file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(BACKUP_EXTENSION)) {
        return Ok(file.to_path_buf());
    }
    let mut name = file.as_os_str().to_os_string();
    name.push(format!(".{BACKUP_EXTENSION}"));
    let named = PathBuf::from(name);
    // The save dialog has asked about the name it knew, not about this one.
    ensure!(!named.exists(), "{} exists already. Choose it in the save dialog to replace it, or take another name.", named.display());
    Ok(named)
}

/// Writes the whole file or none. It replaces `file`: the save dialog has asked about that.
pub fn write_secret_backup(ws: &Workspace, file: &Path, password: &str) -> Result<BackupWritten> {
    ensure!(password_problem(password, password).is_none(), TOO_SHORT);
    let file = with_extension(file)?;
    let (contents, skipped) = BackupContents::of(ws)?;
    let scope = BackupScope::of(&contents, skipped);
    let skipped = scope.skipped_text().unwrap_or_default();
    ensure!(scope.collections > 0, "No collection of this project has secrets or allowed hosts, so there is nothing to back up. {skipped}");
    contents.check()?;
    let plain = Zeroizing::new(serde_json::to_vec(&contents)?);
    let sealed = seal(&plain, password)?;
    write_file_atomic(&file, &sealed).with_context(|| format!("Couldn't write {}", file.display()))?;
    Ok(BackupWritten { file, scope })
}
