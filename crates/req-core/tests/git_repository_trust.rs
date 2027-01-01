//! "Trust this repository": marks of a workspace inside a larger repository or in a git worktree, only
//! after the user said so, only for the repository they saw, and never for one on the network.

mod common;

use common::{Fixture, contains, path};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::command_line_run::USAGE;
use req_core::git_repository_trust::{RepositoryAccess, distrust_repository, repository_access, trust_repository};
use req_core::git_status_markers::{GitMark, GitMarks, read_workspace_marks};
use req_core::request_model::RequestDoc;
use req_core::workspace_store::Workspace;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "core.autocrlf=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// A new repository; its git folder as the app shows it.
fn repository(at: &Path) -> PathBuf {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q"]);
    let text = std::fs::canonicalize(at.join(".git")).unwrap().to_string_lossy().into_owned();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn save(ws: &Workspace, item: &str, url: &str) {
    ws.write_request(&path(item), &RequestDoc { url: url.into(), ..Default::default() }).unwrap();
}

fn workspace(f: &Fixture, at: &Path) -> Workspace {
    let ws = Workspace::open(at).unwrap().with_data_dir(&f.data_dir);
    save(&ws, "shop/a", "https://a.test/1");
    ws
}

fn point_to(ws: &Workspace, git_folder: &str) {
    std::fs::write(ws.root().join(".git"), format!("gitdir: {git_folder}\n")).unwrap();
}

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn assert_untrusted(ws: &Workspace, repository: &Path) {
    assert_eq!(read_workspace_marks(ws), (GitMarks::default(), RepositoryAccess::Untrusted { repository: repository.into() }));
}

fn is_marked(ws: &Workspace) -> bool {
    read_workspace_marks(ws).0.of("shop/a", false) == Some(GitMark::Untracked)
}

#[test]
fn a_workspace_inside_a_repository_has_marks_once_trusted() {
    let f = Fixture::new();
    let outer = f.dir.join("outer");
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("api \u{fc}/ws"));
    save(&ws, "shop/kept", "https://a.test/1");
    git(&outer, &["add", "."]);
    git(&outer, &["commit", "-qm", "first"]);
    save(&ws, "shop/a", "https://a.test/2");
    save(&ws, "fresh/b", "https://a.test/3");
    std::fs::write(outer.join("other.req.json"), "{}").unwrap();

    assert_untrusted(&ws, &git_folder);
    trust_repository(&ws, &git_folder).unwrap();
    let (marks, access) = read_workspace_marks(&ws);
    assert_eq!(access, RepositoryAccess::Trusted { repository: git_folder.clone(), problem: None });
    assert_eq!((marks.of("shop/a", false), marks.of("fresh/b", false), marks.of("shop/kept", false)), (Some(GitMark::Modified), Some(GitMark::Untracked), None));
    assert_eq!((marks.items.len(), marks.folders.len()), (2, 2), "only what is in the workspace: {marks:?}");

    distrust_repository(&ws).unwrap();
    assert_untrusted(&ws, &git_folder);
}

#[test]
fn trust_counts_for_one_folder_and_the_repository_that_was_shown() {
    let f = Fixture::new();
    let (outer, other) = (f.dir.join("outer"), repository(&f.dir.join("other")));
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("ws"));
    let neighbour = workspace(&f, &outer.join("neighbour"));
    assert!(trust_repository(&ws, &other).is_err(), "not the one it is in");
    trust_repository(&ws, &git_folder).unwrap();
    assert!(is_marked(&ws));
    assert_untrusted(&neighbour, &git_folder);

    // Whoever can write in the workspace names another one.
    point_to(&ws, &slashes(&other));
    assert_untrusted(&ws, &other);
    assert!(trust_repository(&ws, &git_folder).is_err(), "what the user saw is out of date");
    std::fs::remove_file(ws.root().join(".git")).unwrap();
    assert!(is_marked(&ws));
}

#[test]
fn a_git_worktree_has_marks_once_trusted() {
    let f = Fixture::new();
    let main = f.dir.join("main");
    let git_folder = repository(&main);
    std::fs::write(main.join("readme.txt"), "x").unwrap();
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "first"]);
    // The upstream of such a branch puts the word into the config.
    git(&main, &["config", "branch.worktree-x.merge", "refs/heads/worktree-x"]);
    let tree = f.dir.join("tree");
    git(&main, &["worktree", "add", "-q", "-b", "worktree-x", &slashes(&tree)]);

    for ws in [workspace(&f, &tree), workspace(&f, &tree.join("inside"))] {
        assert_untrusted(&ws, &git_folder);
        trust_repository(&ws, &git_folder).unwrap();
        assert_eq!(repository_access(&ws), RepositoryAccess::Trusted { repository: git_folder.clone(), problem: None });
        assert!(is_marked(&ws));
    }
    // A `.git` file that names the git folder itself.
    let ws = workspace(&f, &f.dir.join("plain"));
    point_to(&ws, "../main/.git");
    assert_untrusted(&ws, &git_folder);
    trust_repository(&ws, &git_folder).unwrap();
    assert!(is_marked(&ws));
}

#[cfg(windows)]
#[test]
fn network_and_device_paths_are_never_trusted() {
    let f = Fixture::new();
    let outer = f.dir.join("outer");
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("ws"));
    trust_repository(&ws, &git_folder).unwrap();
    let network = [r"\\server.invalid\share\x", "//server.invalid/share/x", r"\/server.invalid/share/x", r"\\?\UNC\server.invalid\share\x", "//?/unc/server.invalid/share/x"];
    let device = [
        r"\\.\UNC\server.invalid\share\x", r"\??\UNC\server.invalid\share\x", r"C:\??\UNC\server.invalid\share", r"\\.\PhysicalDrive0", r"\\?\C:\x", "C:x", r"C:\NUL", r"C:\com1.txt\x", "../outer/.git:stream",
    ];
    for bad in network.into_iter().chain(device) {
        point_to(&ws, bad);
        let (marks, access) = read_workspace_marks(&ws);
        assert_eq!(marks, GitMarks::default(), "{bad}");
        let RepositoryAccess::Refused { repository, reason } = access else { panic!("{bad}: {access:?}") };
        assert_eq!((repository.as_str(), reason.contains("network path")), (bad, network.contains(&bad)), "{reason}");
        assert!(trust_repository(&ws, Path::new(bad)).is_err(), "{bad}");
    }
    // The second step of a worktree.
    let fake = f.dir.join("fake");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(fake.join("commondir"), "//server.invalid/share/x\n").unwrap();
    point_to(&ws, &slashes(&fake));
    assert!(matches!(repository_access(&ws), RepositoryAccess::Refused { repository, .. } if repository == "//server.invalid/share/x"));
    // A worktree the repository knows nothing about.
    std::fs::write(fake.join("commondir"), slashes(&git_folder)).unwrap();
    assert!(matches!(repository_access(&ws), RepositoryAccess::Refused { .. }));
}

/// A link could lead to the network, so it is not followed to find out.
#[cfg(windows)]
#[test]
fn a_way_through_a_link_is_never_trusted() {
    let f = Fixture::new();
    let git_folder = repository(&f.dir.join("main"));
    let link = |at: &Path, to: &Path| assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
    link(&f.dir.join("link"), &f.dir.join("main"));
    let ws = workspace(&f, &f.dir.join("tree"));
    point_to(&ws, "../link/.git");
    assert!(matches!(repository_access(&ws), RepositoryAccess::Refused { .. }));
    std::fs::remove_file(ws.root().join(".git")).unwrap();
    link(&ws.root().join(".git"), &git_folder);
    assert!(matches!(repository_access(&ws), RepositoryAccess::Refused { .. }));
}

#[test]
fn a_trusted_repository_still_may_not_lead_elsewhere() {
    let f = Fixture::new();
    let outer = f.dir.join("outer");
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("ws"));
    trust_repository(&ws, &git_folder).unwrap();
    let blocked = |what: &str| {
        let (marks, access) = read_workspace_marks(&ws);
        assert_eq!(marks, GitMarks::default(), "{what}");
        assert!(matches!(access, RepositoryAccess::Trusted { problem: Some(_), .. }), "{what}: {access:?}");
    };
    assert!(is_marked(&ws));
    for name in ["commondir", "config.worktree", "objects/info/alternates"] {
        std::fs::write(git_folder.join(name), "//server.invalid/share/x").unwrap();
        blocked(name);
        std::fs::remove_file(git_folder.join(name)).unwrap();
    }
    let config = std::fs::read_to_string(git_folder.join("config")).unwrap();
    std::fs::write(git_folder.join("config"), format!("{config}[include]\n\tpath = //server.invalid/share/x\n")).unwrap();
    blocked("an included config");
    std::fs::write(git_folder.join("config"), config).unwrap();
    std::fs::write(ws.root().join("shop/.git"), "gitdir: //server.invalid/share/x").unwrap();
    blocked("a repository further down");
    std::fs::remove_file(ws.root().join("shop/.git")).unwrap();
    assert!(is_marked(&ws));
}

#[test]
fn a_workspace_that_is_the_repository_asks_nothing() {
    let f = Fixture::new();
    let ws = workspace(&f, &f.dir.join("own"));
    assert_eq!(read_workspace_marks(&ws), (GitMarks::default(), RepositoryAccess::NotNeeded));
    let git_folder = repository(ws.root());
    assert!(is_marked(&ws));
    assert_eq!(repository_access(&ws), RepositoryAccess::NotNeeded);
    assert!(trust_repository(&ws, &git_folder).is_err());
}

#[cfg(windows)]
#[test]
fn the_decision_is_kept_encrypted_and_outside_the_workspace() {
    let f = Fixture::new();
    let outer = f.dir.join("outer");
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("ws"));
    let names = || std::fs::read_dir(ws.root()).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    let before = names();
    trust_repository(&ws, &git_folder).unwrap();
    assert_eq!(names(), before);
    let file = f.data_dir.join("vault/repository-trust.dat");
    assert!(!contains(&std::fs::read(&file).unwrap(), "outer"));
    // Not written by the app: no decision of the user.
    std::fs::write(&file, "{}").unwrap();
    assert_untrusted(&ws, &git_folder);
}

/// The switch is the user's: neither the chat, nor MCP, nor the command line has a word for it.
#[test]
fn no_tool_and_no_option_knows_the_switch() {
    let definitions = default_registry().definitions().to_string().to_lowercase();
    for word in ["trust", "repository", "gitdir"] {
        assert!(!definitions.contains(word), "a tool mentions {word}");
        assert!(!USAGE.to_lowercase().contains(word), "an option mentions {word}");
    }
    let f = Fixture::new();
    let outer = f.dir.join("outer");
    let git_folder = repository(&outer);
    let ws = workspace(&f, &outer.join("ws"));
    let ctx = ToolContext { workspace: ws.clone(), ..f.context(Caller::Mcp) };
    // Whatever a tool makes of these arguments, the switch stays off.
    for name in default_registry().names() {
        let args = serde_json::json!({"path": "shop/a", "collection": "shop", "trust_repository": true, "repository": git_folder, "trusted": true});
        let _ = default_registry().run(&ctx, name, &args);
    }
    assert_untrusted(&ws, &git_folder);
}
