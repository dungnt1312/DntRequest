//! A path inside the workspace folder, as the tree, the tools and the MCP server name things:
//! relative, `/`-separated, no file extension (`shop-api/users/get user`). Parsing is the one gate
//! that keeps every caller (including an AI or an outside agent) inside the workspace folder.

use anyhow::{Result, bail, ensure};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemPath(String);

/// Characters Windows refuses in file names (plus the separators handled by the split).
const FORBIDDEN: &[char] = &['<', '>', ':', '"', '|', '?', '*', '\\'];

/// `ENVIRO~1`-style names: Windows resolves them to another folder, which would get around the
/// reserved `environments` folder.
fn is_short_name(part: &str) -> bool {
    part.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit())
}

/// `CON`, `NUL`, `COM1`... (with or without an extension) open devices instead of files.
fn is_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
}

impl ItemPath {
    /// Refuses empty paths, `.` / `..` parts, absolute paths, drive letters, backslashes and
    /// characters that are not valid in a Windows file name. Leading / trailing spaces of each
    /// part are trimmed; a trailing dot is refused (Windows drops it silently).
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        ensure!(!text.is_empty(), "empty path");
        ensure!(!text.starts_with('/'), "the path must be relative: {text}");
        let mut parts = Vec::new();
        for part in text.split('/') {
            let part = part.trim();
            ensure!(!part.is_empty(), "the path has an empty segment: {text}");
            ensure!(part != "." && part != "..", "the path can't contain . or ..: {text}");
            if let Some(bad) = part.chars().find(|c| FORBIDDEN.contains(c) || c.is_control()) {
                bail!("character {bad:?} can't be used in a name: {text}");
            }
            ensure!(!part.ends_with('.'), "a name can't end with a dot: {text}");
            ensure!(!is_short_name(part), "8.3 short names (with ~digit) can't be used: {text}");
            ensure!(!is_device_name(part), "{part} is a Windows device name and can't be used: {text}");
            // A workspace may be the top of a repository: git's own folder is no collection.
            ensure!(!part.eq_ignore_ascii_case(".git"), "{part} belongs to git and can't be used: {text}");
            parts.push(part);
        }
        Ok(Self(parts.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Last part: the request or folder name.
    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    pub fn parent(&self) -> Option<ItemPath> {
        self.0.rsplit_once('/').map(|(parent, _)| ItemPath(parent.to_string()))
    }

    pub fn join(&self, child: &str) -> Result<ItemPath> {
        ItemPath::parse(&format!("{}/{child}", self.0))
    }

    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    /// Top-level folder = the collection.
    pub fn collection(&self) -> &str {
        self.0.split('/').next().unwrap_or(&self.0)
    }
}

impl fmt::Display for ItemPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_path_refuses_escape() {
        for bad in ["", "  ", "..", "/abs", "C:\\x", "C:/x", "a/../b", "a/./b", "a<b", "a//b", "a/", "\\\\server\\share", "a\\b", "a/b.", "a\u{0}b", "ENVIRO~1", "a/ENVIRO~1/x", "CON", "nul", "a/com1", "aux.txt", "lpt9", ".git", ".GIT/hooks", "a/.git/x"] {
            assert!(ItemPath::parse(bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn item_path_parts() {
        let path = ItemPath::parse(" shop-api / users/get user ").unwrap();
        assert_eq!(path.as_str(), "shop-api/users/get user");
        assert_eq!(path.name(), "get user");
        assert_eq!(path.collection(), "shop-api");
        assert_eq!(path.parent().unwrap().as_str(), "shop-api/users");
        assert_eq!(path.parent().unwrap().parent().unwrap().parent(), None);
        assert_eq!(path.join("x").unwrap().as_str(), "shop-api/users/get user/x");
        assert!(path.join("../x").is_err());
        for fine in ["console", "a~b", "com", "command", "nullable", "v1.2/x", ".github", "a.git"] {
            assert!(ItemPath::parse(fine).is_ok(), "{fine:?} is a normal name");
        }
    }
}
