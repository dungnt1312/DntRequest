//! Whether git may be run in a workspace somebody else may have made. A repository can point at other
//! places: a `.git` file, a shared git folder, borrowed objects, included config, a link. When such a
//! place is `\\server\share`, Windows signs in there with the user's account (an NTLM hash anyone can
//! try passwords on), only because the tree is shown. So git runs only when `.git` is a real folder of
//! the workspace itself, or of a repository the user trusts (`git_repository_trust`), and nothing in it, or
//! below the workspace, leads elsewhere.

use crate::git_repository_location::{Repository, resolved};
use std::path::{Path, PathBuf};

/// Files and folders looked at; a larger workspace has no marks.
const MAX_ENTRIES: usize = 100_000;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
/// Each names another git folder, or is a config beside `config`.
const ELSEWHERE: [&str; 4] = ["commondir", "config.worktree", "objects/info/alternates", "objects/info/http-alternates"];

const NAMES_A_PLACE: &str = "Its settings name another place (an included file, borrowed objects, a work tree elsewhere or a path starting with //).";
const LINK_IN_GIT: &str = "It holds a link, or too many files to look through.";
const LINK_IN_WORKSPACE: &str = "The workspace holds a link or another repository, or too many files to look through.";

/// The workspace folder when it is a repository itself and git may be run in it.
pub(crate) fn plain_repository(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    // Of the entry itself, so a link is not followed.
    if !std::fs::symlink_metadata(&git).is_ok_and(|entry| entry.is_dir()) {
        return None;
    }
    problem_of(&git, root).is_none().then(|| resolved(root)).flatten()
}

/// Why git may not be run in the workspace `root`, although the user trusts its repository.
pub(crate) fn repository_problem(root: &Path, repository: &Repository) -> Option<&'static str> {
    let Repository { git_folder, worktree_folder, work_tree } = repository;
    if worktree_folder != git_folder && exists(&worktree_folder.join("config.worktree")) {
        return Some(NAMES_A_PLACE);
    }
    // Git reads these in every folder down to the workspace.
    let Some(root) = resolved(root) else { return Some(LINK_IN_WORKSPACE) };
    let above = root.ancestors().skip(1).take_while(|folder| folder.starts_with(work_tree));
    let is_link = |file: PathBuf| std::fs::symlink_metadata(file).is_ok_and(|entry| entry.file_type().is_symlink());
    if above.flat_map(|folder| [".gitignore", ".gitattributes", ".gitmodules"].map(|name| folder.join(name))).any(is_link) {
        return Some(LINK_IN_GIT);
    }
    problem_of(git_folder, &root)
}

fn problem_of(git: &Path, root: &Path) -> Option<&'static str> {
    if ELSEWHERE.iter().any(|name| exists(&git.join(name))) || !is_plain_config(&git.join("config")) {
        return Some(NAMES_A_PLACE);
    }
    let mut left = MAX_ENTRIES;
    if !stays_inside(git, false, &mut left) {
        return Some(LINK_IN_GIT);
    }
    (!stays_inside(root, true, &mut left)).then_some(LINK_IN_WORKSPACE)
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// No links below `folder`; in the work tree no repository of its own either (git would open it).
fn stays_inside(folder: &Path, work_tree: bool, left: &mut usize) -> bool {
    let mut open = vec![folder.to_path_buf()];
    while let Some(next) = open.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else { return false };
        for entry in entries {
            // Of the entry itself; a junction counts as a link.
            let Ok((entry, kind)) = entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind))) else { return false };
            if *left == 0 || kind.is_symlink() {
                return false;
            }
            *left -= 1;
            if work_tree && entry.file_name().eq_ignore_ascii_case(".git") {
                if next != folder {
                    return false;
                }
                continue;
            }
            if kind.is_dir() {
                open.push(entry.path());
            }
        }
    }
    true
}

/// Only addresses of remotes, which `status` does not use, may name another computer. Refuses more
/// than it has to: git's quoting is not read here.
fn is_plain_config(file: &Path) -> bool {
    if !std::fs::symlink_metadata(file).is_ok_and(|entry| entry.is_file() && entry.len() <= MAX_CONFIG_BYTES) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    text.lines().all(|line| {
        let line: String = line.trim().to_ascii_lowercase().replace('"', "").replace('\\', "/");
        let key = line.split('=').next().unwrap_or_default().trim_end();
        let is_address = matches!(key, "url" | "pushurl");
        // The key may follow its section on one line. As a value the word is harmless: a branch may be called so.
        let is_place = key.ends_with("worktree") || key.ends_with("worktreeconfig");
        // A line that goes on in the next one could be the start of anything.
        !line.ends_with('/') && !line.contains("[include") && !is_place && (is_address || !line.contains("//"))
    })
}

#[cfg(test)]
mod tests {
    use super::is_plain_config;

    #[test]
    fn a_config_that_names_another_place_is_refused() {
        let dir = std::env::temp_dir().join(format!("req-git-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config");
        let plain = |text: &str| {
            std::fs::write(&file, text).unwrap();
            is_plain_config(&file)
        };
        assert!(plain("[core]\n\tbare = false\n\tautocrlf = true\n[remote \"origin\"]\n\turl = https://a.test/r\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tmerge = refs/heads/main\n"));
        assert!(plain("[branch \"worktree-x\"]\n\tmerge = refs/heads/worktree-x\n"));
        for bad in [
            "[include]\n\tpath = //evil.test/s/c",
            "[Include]path=x",
            "[includeIf \"gitdir:/\"]\n\tpath = x",
            "[core]\n\tworktree = ../other",
            "[core]WorkTree=../other",
            "[core] worktree \t = ../other",
            "[core]\n\texcludesFile = //evil.test/s/x",
            "[core]\n\texcludesFile = \\\\\\\\evil.test\\\\s\\\\x",
            "[core]\n\texcludesFile = \"/\"\"/evil.test/s/x\"",
            "[core]\n\texcludesFile = /\\\\evil.test/s/x",
            "[core]\n\tattributesFile = /\\\n/evil.test/s/x",
            "[remote \"o\"] url = //evil.test/s/x",
            "[extensions]\n\tworktreeConfig = true",
        ] {
            assert!(!plain(bad), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
