//! Whether the secrets of a data folder can be read here. They are encrypted for one Windows user on one computer, so a
//! folder that was copied keeps everything but them.

use crate::secret_vault::{read_vault, vault_ids};
use std::path::Path;

/// Looks at each vault once and keeps nothing of it.
pub fn has_unreadable_secrets(data_dir: &Path) -> bool {
    vault_ids(data_dir).is_ok_and(|ids| ids.iter().any(|id| read_vault(data_dir, id).is_err()))
}
