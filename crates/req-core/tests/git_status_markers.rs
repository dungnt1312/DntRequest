//! Git marks of the tree against a real repository; reading them must leave it untouched.

mod common;

use common::{Fixture, path};
use req_core::git_status_markers::{GitMark, GitMarks, read_git_marks};
use req_core::caller_policy::Caller;
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, send_saved};
use req_core::websocket_request::WebSocketDoc;
use req_core::workspace_store::Workspace;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "core.autocrlf=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_repository_as_workspace_neither_shows_nor_sends_hidden_files() {
    let fixture = Fixture::new();
    let doc = RequestDoc { url: "http://127.0.0.1:9/".into(), ..Default::default() };
    fixture.ws.write_request(&path("shop/a"), &doc).unwrap();
    git(fixture.ws.root(), &["init", "-q"]);
    std::fs::write(fixture.ws.root().join(".env"), "KEY=x").unwrap();
    assert_eq!(fixture.ws.tree().unwrap().len(), 1);
    assert_eq!(read_git_marks(fixture.ws.root()).of("shop/a", false), Some(GitMark::Untracked));

    let ctx = SendContext::new(fixture.ws.clone(), Arc::new(|_| true));
    for file in [".git/config", ".env"] {
        let doc = RequestDoc { method: "POST".into(), body: RequestBody::Binary { path: file.into(), content_type: Default::default() }, ..doc.clone() };
        for caller in [Caller::User, Caller::Chat] {
            let outcome = format!("{:?}", send_saved(&ctx, &path("shop/a"), &doc, None, caller));
            assert!(outcome.contains("hidden files"), "{file}: {outcome}");
        }
    }
}

#[test]
fn a_repository_that_leads_out_of_the_workspace_is_left_alone() {
    let fixture = Fixture::new();
    let (outer, root) = (fixture.dir.join("outer"), fixture.dir.join("outer/ws"));
    let ws = Workspace::open(&root).unwrap();
    ws.write_request(&path("shop/a"), &RequestDoc { url: "https://a.test/1".into(), ..Default::default() }).unwrap();
    let new_repository = |at: &Path| {
        std::fs::create_dir_all(at).unwrap();
        git(at, &["init", "-q"]);
    };
    let unmarked = |what: &str| assert_eq!(read_git_marks(ws.root()), GitMarks::default(), "{what}");
    let marker = root.join(".git");

    // One further up belongs to somebody else as far as the app knows.
    new_repository(&outer);
    unmarked("a repository around the workspace");
    // A file that names the git folder could name `//server/share`.
    std::fs::write(&marker, format!("gitdir: {}", outer.join(".git").to_string_lossy().replace('\\', "/"))).unwrap();
    unmarked("a .git file");
    std::fs::remove_file(&marker).unwrap();

    git(&root, &["init", "-q"]);
    let marked = || read_git_marks(ws.root()).of("shop/a", false) == Some(GitMark::Untracked);
    assert!(marked());
    for name in ["commondir", "objects/info/alternates"] {
        std::fs::write(marker.join(name), "//server.invalid/share/x").unwrap();
        unmarked(name);
        std::fs::remove_file(marker.join(name)).unwrap();
        assert!(marked());
    }
    let config = std::fs::read_to_string(marker.join("config")).unwrap();
    std::fs::write(marker.join("config"), format!("{config}[include]\n\tpath = //server.invalid/share/x\n")).unwrap();
    unmarked("an included config");
    std::fs::write(marker.join("config"), config).unwrap();
    assert!(marked());
    // `status` opens a repository it finds below.
    std::fs::write(root.join("shop/.git"), "gitdir: //server.invalid/share/x").unwrap();
    unmarked("a .git file further down");
}

#[test]
fn marks_of_a_workspace_that_is_a_repository() {
    let fixture = Fixture::new();
    // A name git would quote without `-z`.
    let repo = fixture.dir.join("my api \u{fc}");
    let ws = Workspace::open(&repo).unwrap();
    let doc = |url: &str| RequestDoc { url: url.into(), ..Default::default() };
    for item in ["shop/kept", "shop/orders/edited", "shop/old name", "users/gone"] {
        ws.write_request(&path(item), &doc("https://a.test/one/of/the/requests")).unwrap();
    }
    assert_eq!(read_git_marks(ws.root()), GitMarks::default(), "no repository yet");
    std::fs::write(repo.join("outside.txt"), "x").unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "first"]);
    assert_eq!(read_git_marks(ws.root()), GitMarks::default(), "all committed");

    ws.write_request(&path("shop/orders/edited"), &doc("https://a.test/2")).unwrap();
    ws.write_request(&path("fresh/new one"), &doc("https://a.test/3")).unwrap();
    ws.write_websocket(&path("fresh/feed"), &WebSocketDoc::default()).unwrap();
    git(&repo, &["mv", "shop/old name.req.json", "shop/new name.req.json"]);
    std::fs::remove_file(ws.root().join("users/gone.req.json")).unwrap();
    std::fs::write(repo.join("outside.txt"), "changed").unwrap();

    let index = std::fs::read(repo.join(".git/index")).unwrap();
    let marks = read_git_marks(ws.root());
    assert_eq!(std::fs::read(repo.join(".git/index")).unwrap(), index, "the index was written");
    assert!(!repo.join(".git/index.lock").exists());

    for (item, expected) in [("shop/kept", None), ("shop/orders/edited", Some(GitMark::Modified)), ("shop/new name", Some(GitMark::Modified)), ("shop/old name", None), ("fresh/new one", Some(GitMark::Untracked)), ("fresh/feed", Some(GitMark::Untracked))] {
        assert_eq!(marks.of(item, false), expected, "{item}");
    }
    for (folder, expected) in [("shop", Some(GitMark::Modified)), ("shop/orders", Some(GitMark::Modified)), ("users", Some(GitMark::Modified)), ("fresh", Some(GitMark::Untracked))] {
        assert_eq!(marks.of(folder, true), expected, "{folder}");
    }
    assert!(!marks.items.keys().any(|k| k.contains("outside")));
}

/// A repository somebody else made must not get to run its programs because the tree is shown.
#[test]
fn no_program_of_the_repository_is_started() {
    let fixture = Fixture::new();
    let (root, doc) = (fixture.ws.root(), RequestDoc { url: "https://a.test/1".into(), ..Default::default() });
    fixture.ws.write_request(&path("shop/a"), &doc).unwrap();
    std::fs::write(root.join(".gitattributes"), "*.json filter=evil.one\n*.txt filter=two\n").unwrap();
    std::fs::write(root.join("b.txt"), "text").unwrap();
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "first"]);
    let marker = |name: &str| root.join(".git").join(name);
    let program = |name: &str| format!("touch '{}'; cat", marker(name).to_string_lossy().replace('\\', "/"));
    git(root, &["config", "filter.evil.one.clean", &program("ran-clean")]);
    git(root, &["config", "filter.evil.one.required", "true"]);
    git(root, &["config", "filter.two.process", &program("ran-process")]);
    git(root, &["config", "core.fsmonitor", &program("ran-fsmonitor")]);
    // Same length, so only the content tells whether it changed.
    fixture.ws.write_request(&path("shop/a"), &RequestDoc { url: "https://a.test/2".into(), ..doc }).unwrap();
    std::fs::write(root.join("b.txt"), "TEXT").unwrap();

    assert_eq!(read_git_marks(root).of("shop/a", false), Some(GitMark::Modified));
    let ran = || ["ran-clean", "ran-process", "ran-fsmonitor"].into_iter().filter(|name| marker(name).exists()).collect::<Vec<_>>();
    assert!(ran().is_empty(), "{:?}", ran());
    // The programs are real: git without the switches starts them.
    let _ = Command::new("git").arg("-C").arg(root).args(["status", "--porcelain"]).output().unwrap();
    assert!(ran().contains(&"ran-clean") && ran().contains(&"ran-fsmonitor"), "{:?}", ran());

    // One that cannot be switched off by name: no marks rather than a risk.
    git(root, &["config", "filter.a=b.clean", &program("ran-odd")]);
    std::fs::remove_file(marker("ran-clean")).unwrap();
    assert_eq!(read_git_marks(root), GitMarks::default());
    assert!(!marker("ran-clean").exists());
}
