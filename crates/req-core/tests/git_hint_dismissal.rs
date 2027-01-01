//! The "Git marks are off" row can be put away for one workspace folder and one repository, in the app's
//! own data folder, by nobody but the user.

mod common;

use common::Fixture;
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::command_line_run::USAGE;
use req_core::git_hint_dismissal::GitHintDismissal;
use req_core::git_repository_trust::{RepositoryAccess, repository_access};
use req_core::workspace_store::Workspace;

const FILE: &str = "dismissed-git-hints.json";

fn untrusted(path: &str) -> RepositoryAccess {
    RepositoryAccess::Untrusted { repository: path.into() }
}

/// A workspace in a folder that has a `.git` of its own.
fn inside_a_repository(f: &Fixture) -> (Workspace, RepositoryAccess) {
    let outer = f.dir.join("outer");
    std::fs::create_dir_all(outer.join(".git")).unwrap();
    let ws = Workspace::open(outer.join("ws")).unwrap().with_data_dir(&f.data_dir);
    let access = repository_access(&ws);
    assert!(matches!(access, RepositoryAccess::Untrusted { .. }), "{access:?}");
    (ws, access)
}

#[test]
fn a_dismissed_hint_stays_away_after_a_restart_and_changes_no_trust() {
    let f = Fixture::new();
    let (ws, access) = inside_a_repository(&f);
    let mut dismissal = GitHintDismissal::load(&ws);
    assert!(!dismissal.hides(&access));
    dismissal.dismiss(&ws, &access).unwrap();
    assert!(dismissal.hides(&access) && GitHintDismissal::load(&ws).hides(&access));
    assert_eq!(repository_access(&ws), access);
    assert!(f.data_dir.join(FILE).is_file());
    assert_eq!(std::fs::read_dir(ws.root()).unwrap().count(), 0, "nothing is written into the workspace");
}

#[test]
fn it_counts_for_one_workspace_and_one_repository() {
    let f = Fixture::new();
    let (ws, access) = inside_a_repository(&f);
    let other = Workspace::open(f.dir.join("outer/other")).unwrap().with_data_dir(&f.data_dir);
    GitHintDismissal::default().dismiss(&ws, &access).unwrap();
    assert!(!GitHintDismissal::load(&other).hides(&access));
    assert!(!GitHintDismissal::load(&ws).hides(&untrusted("C:\\elsewhere\\.git")));

    // Another workspace's choice leaves this one alone; a new repository takes the place of the old.
    GitHintDismissal::default().dismiss(&other, &untrusted("C:\\b\\.git")).unwrap();
    assert!(GitHintDismissal::load(&ws).hides(&access));
    GitHintDismissal::load(&ws).dismiss(&ws, &untrusted("C:\\c\\.git")).unwrap();
    assert!(GitHintDismissal::load(&ws).hides(&untrusted("C:\\c\\.git")) && !GitHintDismissal::load(&ws).hides(&access));
}

#[test]
fn a_refused_repository_can_be_dismissed_but_a_trusted_one_with_a_problem_cannot() {
    let f = Fixture::new();
    let refused = RepositoryAccess::Refused { repository: "//server.invalid/share".into(), reason: "no." };
    let problem = RepositoryAccess::Trusted { repository: "C:\\a\\.git".into(), problem: Some("Why.") };
    let mut dismissal = GitHintDismissal::load(&f.ws);
    dismissal.dismiss(&f.ws, &refused).unwrap();
    assert!(GitHintDismissal::can_dismiss(&refused) && GitHintDismissal::load(&f.ws).hides(&refused));
    dismissal.dismiss(&f.ws, &untrusted("C:\\a\\.git")).unwrap();
    assert!(!GitHintDismissal::can_dismiss(&problem) && !dismissal.hides(&problem));
    assert!(!GitHintDismissal::default().hides(&RepositoryAccess::NotNeeded));
}

#[test]
fn a_damaged_file_shows_the_hint_and_can_be_replaced() {
    let f = Fixture::new();
    let (ws, access) = inside_a_repository(&f);
    std::fs::create_dir_all(&f.data_dir).unwrap();
    std::fs::write(f.data_dir.join(FILE), "[broken").unwrap();
    let mut dismissal = GitHintDismissal::load(&ws);
    assert!(!dismissal.hides(&access));
    dismissal.dismiss(&ws, &access).unwrap();
    assert!(GitHintDismissal::load(&ws).hides(&access));
}

#[test]
fn no_tool_option_or_workspace_file_dismisses_it() {
    for text in [default_registry().definitions().to_string(), USAGE.to_string()] {
        assert!(!text.to_lowercase().contains("dismiss"));
    }
    let f = Fixture::new();
    let (ws, access) = inside_a_repository(&f);
    let RepositoryAccess::Untrusted { repository } = &access else { unreachable!() };
    // What the app would write, but in the workspace.
    let root = std::fs::canonicalize(ws.root()).unwrap();
    std::fs::write(ws.root().join(FILE), serde_json::json!({ root.to_str().unwrap(): repository }).to_string()).unwrap();
    let ctx = ToolContext { workspace: ws.clone(), ..f.context(Caller::Mcp) };
    for name in default_registry().names() {
        let args = serde_json::json!({"path": "shop/a", "collection": "shop", "dismissed": true, "repository": repository});
        let _ = default_registry().run(&ctx, name, &args);
    }
    assert!(!GitHintDismissal::load(&ws).hides(&access));
}
