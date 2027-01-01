//! Which items of the workspace differ from the last commit, for the tree. Only reads: `status` is
//! told not to take locks or refresh the index. Without git, or outside a repository, there are no marks.
//!
//! A repository somebody else made may name programs in its config: a file-system monitor, hooks,
//! content filters (which `status` runs on changed files) and transports. All of them are switched off
//! on the command line, which outranks the repository's config. Git itself refuses a repository that
//! belongs to another Windows user (`safe.directory`); then there are no marks either. Which
//! repositories are looked at in the first place: `git_repository_check`.

use crate::command_secret_program::find_program;
use crate::git_repository_check::plain_repository;
use crate::git_repository_location::resolved;
use crate::git_repository_trust::{RepositoryAccess, access};
use crate::websocket_request::WEBSOCKET_SUFFIX;
use crate::workspace_store::{REQUEST_SUFFIX, Workspace};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Whatever else could make git start a program or use the network.
const NO_PROGRAMS: [&str; 6] = ["safe.bareRepository=explicit", "core.fsmonitor=false", "core.hooksPath=/dev/null", "core.pager=cat", "status.submoduleSummary=false", "protocol.allow=never"];
/// No repository in use has as many; the command line has a limit.
const MAX_FILTERS: usize = 50;
/// More output than this is no workspace anyone reads marks in.
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitMark {
    Modified,
    Untracked,
}

/// Marks by item path. A request and a folder may share a path, so they are apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitMarks {
    pub items: HashMap<String, GitMark>,
    pub folders: HashMap<String, GitMark>,
}

impl GitMarks {
    pub fn of(&self, path: &str, is_folder: bool) -> Option<GitMark> {
        if is_folder { &self.folders } else { &self.items }.get(path).copied()
    }

    /// `file` is relative to the workspace, with `/`.
    fn add(&mut self, file: &str, mark: GitMark) {
        let mut folder = file.trim_end_matches('/');
        while let Some((parent, _)) = folder.rsplit_once('/') {
            // One tracked change below makes the folder "modified"; "new" means new throughout.
            let kept = self.folders.entry(parent.to_string()).or_insert(mark);
            if mark == GitMark::Modified {
                *kept = mark;
            }
            folder = parent;
        }
        if let Some(item) = file.strip_suffix(REQUEST_SUFFIX).or_else(|| file.strip_suffix(WEBSOCKET_SUFFIX)) {
            self.items.insert(item.to_string(), mark);
        }
    }
}

/// The marks of a workspace, also of one in a repository around it (or in a worktree) that the user
/// trusts, and what there is to say about that repository. Blocks, so never on the UI thread.
pub fn read_workspace_marks(ws: &Workspace) -> (GitMarks, RepositoryAccess) {
    let (access, trusted) = access(ws);
    let marks = match (&access, trusted) {
        (RepositoryAccess::NotNeeded, _) => read_git_marks(ws.root()),
        (_, Some(repository)) => resolved(ws.root()).and_then(|root| marks_below(&root, &repository.work_tree)).unwrap_or_default(),
        _ => GitMarks::default(),
    };
    (marks, access)
}

/// The marks of a workspace that is a repository itself; no other one is looked at. Blocks as well.
pub fn read_git_marks(root: &Path) -> GitMarks {
    // Outside a repository, or with one that may lead elsewhere, no process is started at all.
    plain_repository(root).and_then(|root| marks_below(&root, &root)).unwrap_or_default()
}

/// Both paths are resolved, and `root` lies in `work_tree`.
fn marks_below(root: &Path, work_tree: &Path) -> Option<GitMarks> {
    let filters = filters_off(root, work_tree)?;
    let status = run_git(root, work_tree, &filters, &["status", "--porcelain", "-z", "--untracked-files=all", "--ignore-submodules=all", "--", "."])?.success()?;
    let mut below = root.strip_prefix(work_tree).ok()?.to_str()?.replace('\\', "/");
    if !below.is_empty() {
        below.push('/');
    }
    Some(parse_status(&status, &below))
}

/// Settings that empty every content filter the config defines, wherever it does. `None` = one of them
/// cannot be named on the command line, so git must not look at the files.
fn filters_off(root: &Path, work_tree: &Path) -> Option<Vec<String>> {
    // Reading the config starts nothing. Exit code 1 = no such key.
    let found = run_git(root, work_tree, &[], &["config", "-z", "--name-only", "--get-regexp", "^filter\\."])?;
    if !matches!(found.code, 0 | 1) {
        return None;
    }
    let names: BTreeSet<&str> = found.text.split('\0').filter_map(|key| Some(key.strip_prefix("filter.")?.rsplit_once('.')?.0)).collect();
    if names.len() > MAX_FILTERS || names.iter().any(|name| name.contains('=') || name.chars().any(char::is_control)) {
        return None;
    }
    Some(names.iter().flat_map(|name| ["clean=", "smudge=", "process=", "required=false"].map(|setting| format!("filter.{name}.{setting}"))).collect())
}

struct Output {
    code: i32,
    text: String,
}

impl Output {
    fn success(self) -> Option<String> {
        Some(self.text).filter(|_| self.code == 0)
    }
}

/// `below`: the workspace within the repository, whose top the names in `status` start from.
fn parse_status(status: &str, below: &str) -> GitMarks {
    let mut marks = GitMarks::default();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (Some(code), Some(file)) = (entry.get(..2), entry.get(3..)) else { continue };
        if code.contains(['R', 'C']) {
            entries.next(); // the old name
        }
        let Some(file) = file.strip_prefix(below) else { continue };
        let mark = if code == "??" { GitMark::Untracked } else { GitMark::Modified };
        marks.add(file, mark);
    }
    marks
}

fn run_git(root: &Path, work_tree: &Path, settings: &[String], args: &[&str]) -> Option<Output> {
    // By its whole path: a bare name is looked for beside the exe of the app first. One that the project brings does not count.
    let git = find_program("git", work_tree, &std::env::var_os("PATH")?).ok()?;
    let mut command = Command::new(git);
    command.arg("--no-optional-locks");
    for setting in NO_PROGRAMS.into_iter().chain(settings.iter().map(String::as_str)) {
        command.args(["-c", setting]);
    }
    command.arg("-C").arg(root).args(args);
    // Git must not look for a repository further up, nor take one from this app's surroundings.
    match work_tree.parent() {
        Some(above) => command.env("GIT_CEILING_DIRECTORIES", above),
        None => command.env_remove("GIT_CEILING_DIRECTORIES"),
    };
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT"] {
        command.env_remove(name);
    }
    // A partial clone would fetch missing objects through a program its config names.
    command.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none").env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // Read apart from the wait: a full pipe would keep git from ending.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.take(MAX_OUTPUT).read_to_end(&mut out).map(|_| out)
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let out = reader.join().ok()?.ok()?;
    Some(Output { code: status.code()?, text: String::from_utf8_lossy(&out).into_owned() })
}
