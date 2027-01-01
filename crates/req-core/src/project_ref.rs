//! Which project something is about. A `ProjectKey` compares, a `ProjectRef` is what a question shows and where
//! its project lies.

use crate::name_match::fold;
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Compares folders the way Windows does: letter case (as in `name_match`) and a trailing slash do not matter.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProjectKey(String);

impl ProjectKey {
    pub fn of(ws: &Workspace) -> Self {
        Self::of_dir(ws.root())
    }

    pub fn of_dir(dir: &Path) -> Self {
        // Put together again from its parts, it has one kind of slash and none at the end.
        Self(fold(&dir.components().collect::<PathBuf>().to_string_lossy()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// One that `as_str` wrote.
    pub(crate) fn stored(text: String) -> Self {
        Self(text)
    }

    /// The folder's name in lower case, for a project that is not open: an open one has its `ProjectRef`.
    pub fn folder_name(&self) -> &str {
        Path::new(&self.0).file_name().and_then(|name| name.to_str()).unwrap_or(&self.0)
    }
}

/// What a question or a row says about its project.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectRef {
    /// The folder's name.
    pub name: String,
    pub root: PathBuf,
}

impl ProjectRef {
    pub fn of(ws: &Workspace) -> Self {
        Self::of_root(ws.root())
    }

    pub fn of_root(root: &Path) -> Self {
        let root = root.to_path_buf();
        let name = root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned());
        Self { name, root }
    }

    pub fn key(&self) -> ProjectKey {
        ProjectKey::of_dir(&self.root)
    }

    /// Of the name only: `root` is not shown.
    pub(crate) fn masked(mut self, mask: &SecretSet) -> Self {
        self.name = mask.mask(&self.name);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectKey;
    use std::path::Path;

    fn key(dir: &str) -> ProjectKey {
        ProjectKey::of_dir(Path::new(dir))
    }

    #[test]
    fn letter_case_and_a_trailing_slash_do_not_matter() {
        let shop = key("C:/Work/Shop");
        for same in ["c:/work/shop", "C:/Work/Shop/", "C:/WORK/./Shop//"] {
            assert_eq!(key(same), shop, "{same}");
        }
        if cfg!(windows) {
            assert_eq!(key("C:\\Work\\Shop\\"), shop);
        }
    }

    #[test]
    fn different_folders_have_different_keys() {
        for other in ["C:/Work", "C:/Work/Shop2", "D:/Work/Shop", "C:/Work/Shop/api"] {
            assert_ne!(key(other), key("C:/Work/Shop"), "{other}");
        }
        // A look-alike that Windows keeps apart.
        assert_ne!(key("C:/Stoc\u{212a}"), key("C:/Stock"));
    }

    #[test]
    fn a_stored_key_is_read_back_as_itself() {
        let text = serde_json::to_string(&key("C:/Work/Shop")).unwrap();
        assert_eq!(serde_json::from_str::<ProjectKey>(&text).unwrap(), key("c:/work/shop/"));
    }
}
