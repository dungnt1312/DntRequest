//! Where the repository of a workspace really is: the workspace itself, a folder around it, or the main
//! repository of a git worktree, whose `.git` is a file with a path. Such a path is text somebody else
//! may have written, so it is judged as text first and then walked from the drive down without following
//! any link: merely looking at `\\server\share` would sign in there with the user's Windows account.

use std::path::{Component, Path, PathBuf};

/// `.git` files and `commondir` hold one path.
const MAX_POINTER_BYTES: u64 = 4096;

const NETWORK: &str = "it is on a network path. Windows would sign in there with your account, so such a repository can't be trusted.";
const DEVICE: &str = "this is a device path or not a full path of a local folder, so it can't be trusted.";
const LINK: &str = "the way there goes through a link, which could lead anywhere, so it can't be trusted.";
const MISSING: &str = "there is no such folder on a disk of this computer.";
const BROKEN: &str = "a file that names the git folder can't be read.";
const NOT_ITS_WORKTREE: &str = "the worktree folder is not one of this repository.";

/// A repository other than the workspace itself. All paths are resolved, local and free of links.
#[derive(Debug, PartialEq)]
pub(crate) struct Repository {
    /// The git folder with config and objects; what the user is shown and trusts.
    pub git_folder: PathBuf,
    /// The part of one worktree, inside `git_folder`; the same folder for the main one.
    pub worktree_folder: PathBuf,
    /// The folder holding `.git`: the workspace or one around it.
    pub work_tree: PathBuf,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Location {
    /// No repository, or the workspace is one itself (`git_repository_check` judges it alone).
    Own,
    Elsewhere(Repository),
    /// Never looked at: the path as it was written, and why.
    Refused(String, &'static str),
}

type Refusal = (String, &'static str);

pub(crate) fn locate(workspace: &Path) -> Location {
    let Some(root) = resolved(workspace) else { return Location::Own };
    for folder in root.ancestors() {
        let marker = folder.join(".git");
        // Of the entry itself, so a link is not followed.
        let Ok(entry) = std::fs::symlink_metadata(&marker) else { continue };
        if folder == root && entry.is_dir() {
            return Location::Own;
        }
        let shown = marker.display().to_string();
        let found = if starts_like_a_share(&shown) {
            Err((shown, NETWORK))
        } else if entry.is_dir() {
            Ok((marker.clone(), marker))
        } else if entry.is_file() {
            follow(&marker)
        } else {
            Err((shown, LINK))
        };
        return match found {
            Ok((git_folder, worktree_folder)) => Location::Elsewhere(Repository { git_folder, worktree_folder, work_tree: folder.to_path_buf() }),
            Err((path, reason)) => Location::Refused(path, reason),
        };
    }
    Location::Own
}

/// The existing path as Windows spells it, without the `\\?\` git does not understand.
pub(crate) fn resolved(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let text = real.to_str()?;
    Some(match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => PathBuf::from(format!(r"\\{share}")),
        (None, Some(path)) => PathBuf::from(path),
        (None, None) => real,
    })
}

/// The git folder a `.git` file stands for, and the worktree's part of it.
fn follow(marker: &Path) -> Result<(PathBuf, PathBuf), Refusal> {
    let broken = |file: &Path| (file.display().to_string(), BROKEN);
    let text = read_pointer(marker).ok_or_else(|| broken(marker))?;
    let named = text.strip_prefix("gitdir: ").ok_or_else(|| broken(marker))?;
    let folder = local_folder(marker.parent().unwrap_or(marker), named).map_err(|reason| (named.to_string(), reason))?;
    let pointer = folder.join("commondir");
    if std::fs::symlink_metadata(&pointer).is_err() {
        return Ok((folder.clone(), folder));
    }
    let named = read_pointer(&pointer).ok_or_else(|| broken(&pointer))?;
    let main = local_folder(&folder, &named).map_err(|reason| (named.clone(), reason))?;
    // Else anybody could put their own state in front of a repository the user trusts.
    if folder.parent() != Some(&main.join("worktrees")) {
        return Err((main.display().to_string(), NOT_ITS_WORKTREE));
    }
    Ok((main, folder))
}

fn read_pointer(file: &Path) -> Option<String> {
    std::fs::symlink_metadata(file).ok().filter(|entry| entry.is_file() && entry.len() <= MAX_POINTER_BYTES)?;
    let text = std::fs::read_to_string(file).ok()?;
    Some(text.trim_end_matches(['\r', '\n']).to_string()).filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

fn starts_like_a_share(path: &str) -> bool {
    cfg!(windows) && path.replace('/', "\\").starts_with(r"\\")
}

/// `named`, as seen from `base`, when it is a folder on a drive of this computer.
fn local_folder(base: &Path, named: &str) -> Result<PathBuf, &'static str> {
    if starts_like_a_share(named) {
        let text = named.replace('/', "\\").to_ascii_lowercase();
        let device = text.starts_with(r"\\.\") || (text.starts_with(r"\\?\") && !text.starts_with(r"\\?\unc\"));
        return Err(if device { DEVICE } else { NETWORK });
    }
    let joined = base.join(named);
    // Without `.` and `..`, by the text alone.
    let mut path = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            Component::Normal(name) if cfg!(windows) && !is_plain_name(name.to_str().ok_or(DEVICE)?) => return Err(DEVICE),
            other => path.push(other),
        }
    }
    // `C:x` has a drive but no root.
    if !path.is_absolute() {
        return Err(DEVICE);
    }
    check_drive(&path)?;
    let mut parts: Vec<&Path> = path.ancestors().collect();
    parts.pop(); // the drive
    for part in parts.into_iter().rev() {
        // Each one is known to be no link before the next is looked at.
        let entry = std::fs::symlink_metadata(part).map_err(|_| MISSING)?;
        if entry.file_type().is_symlink() {
            return Err(LINK);
        }
        if !entry.is_dir() {
            return Err(MISSING);
        }
    }
    let real = resolved(&path).ok_or(MISSING)?;
    if starts_like_a_share(&real.to_string_lossy()) { Err(NETWORK) } else { Ok(real) }
}

/// No device (`NUL`, `com1.txt`), stream (`a:b`) or `??`, which Windows takes for the start of any path.
fn is_plain_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|rest| rest.chars().count() == 1 && rest.chars().all(|c| c.is_ascii_digit() || "\u{b9}\u{b2}\u{b3}".contains(c)));
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT");
    !device && !name.contains(['<', '>', ':', '"', '|', '?', '*']) && !name.ends_with([' ', '.'])
}

/// The drive letter must be a disk of this computer and not a mapped network drive.
#[cfg(windows)]
fn check_drive(path: &Path) -> Result<(), &'static str> {
    use std::path::Prefix;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else { return Err(DEVICE) };
    let Prefix::Disk(letter) = prefix.kind() else { return Err(DEVICE) };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: `root` ends with a zero and outlives the call, which only reads it.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        // Removable, fixed, RAM disk.
        2 | 3 | 6 => Ok(()),
        4 => Err(NETWORK),
        // Unknown, no such drive (also a mapped one that is away), CD.
        _ => Err(MISSING),
    }
}

#[cfg(not(windows))]
fn check_drive(_: &Path) -> Result<(), &'static str> {
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::{DEVICE, MISSING, is_plain_name, local_folder};
    use std::path::Path;

    #[test]
    fn only_plain_names_make_up_a_local_path() {
        for good in ["a", "my repo", ".git", "worktree-x", "console", "com10", "a.nul.b"] {
            assert!(is_plain_name(good), "{good}");
        }
        for bad in ["NUL", "nul.txt", "Con ", "COM1", "lpt\u{b9}", "??", "a:b", "a.", "a ", "a|b"] {
            assert!(!is_plain_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_drive_that_is_not_here_is_not_opened() {
        let base = Path::new(r"C:\");
        assert_eq!(local_folder(base, "no-such-folder-of-req-studio"), Err(MISSING));
        assert_eq!(local_folder(base, r"..\..\\"), Ok(base.into()));
        assert_eq!(local_folder(base, r"c:nowhere"), Err(DEVICE));
        let free = ('D'..='Z').find(|letter| !Path::new(&format!("{letter}:\\")).exists());
        if let Some(letter) = free {
            assert_eq!(local_folder(base, &format!("{letter}:\\x")), Err(MISSING));
        }
    }
}
