//! Profiles and processes, with the program itself. `%APPDATA%` and the user folder point to temp folders, so neither the data
//! nor the window of whoever runs the tests can be met. No case here gets as far as a window; if one did by mistake, capture
//! mode would keep it off every screen.

use req_core::data_root::AppDirs;
use req_core::named_mutex::Presence;
use req_core::profile_registry::{Profile, ProfileColor, ProfileKey};
use req_core::profile_store::ProfileStore;
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, save_agent_approvals};
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::JobId;
use req_core::workspace_store::Workspace;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Scratch {
    dir: PathBuf,
    store: ProfileStore,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("req-profile-processes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("roaming")).unwrap();
        Self { store: ProfileStore::new(AppDirs::at(&dir.join("roaming"))), dir }
    }

    fn create(&self, name: &str) -> Profile {
        self.store.create(name, ProfileColor::Sky, &|_| true).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ReqStudio"));
        command.args(args).env("APPDATA", self.dir.join("roaming")).env("USERPROFILE", &self.dir).env("REQ_STUDIO_CAPTURE", "1").env_remove("REQ_STUDIO_DATA_DIR").stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> (Option<i32>, String) {
        let out = self.command(args).output().unwrap();
        (out.status.code(), String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned())
    }

    /// The exit code, or `None` when it still ran after `seconds` and was ended.
    fn start(&self, args: &[&str], seconds: u64) -> Option<i32> {
        let mut child = self.command(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < until {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        None
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn key(profile: &Profile) -> ProfileKey {
    ProfileKey::Other(profile.id.clone())
}

#[test]
fn a_second_start_of_an_open_profile_ends_and_touches_nothing() {
    let scratch = Scratch::new("second-start");
    let work = scratch.create("Work");
    let root = scratch.store.dirs().profile_root(&work.id);
    for (profile, args) in [(key(&work), &["--profile", "work"][..]), (key(&work), &["--profile", work.id.as_str()]), (ProfileKey::Default, &["--profile", "Default"]), (ProfileKey::Default, &[])] {
        // This process stands for the window that is open.
        let _open = Presence::take(&scratch.store.dirs().instance_name(&profile)).unwrap().unwrap();
        assert_eq!(scratch.start(args, 25), Some(0), "{args:?}");
    }
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(scratch.dir.join("roaming/ReqStudio")).unwrap().count(), 1, "only the list");
}

#[test]
fn a_run_uses_the_approvals_of_the_profile_it_names() {
    let scratch = Scratch::new("run");
    let work = scratch.create("Work");
    let folder = scratch.dir.join("collections");
    std::fs::create_dir_all(folder.join("shop")).unwrap();
    // Port 1 answers nobody: the run starts and its request fails.
    std::fs::write(folder.join("shop/ping.req.json"), r#"{"url": "http://127.0.0.1:1/"}"#).unwrap();
    let ws = Workspace::open(&folder).unwrap().with_data_dir(scratch.store.dirs().profile_root(&work.id));
    prepare_approval(&ws, &JobId::CommandLine { path: "shop".into(), environment: None }).unwrap().commit(&ws).unwrap();
    for data in [scratch.store.dirs().default_root(), scratch.store.dirs().profile_root(&work.id)] {
        save_agent_approvals(&data, AgentApprovals::RELAXED.with(ApprovalKind::CommandLine, DefaultAnswer::Ask), &[]).unwrap();
    }
    let workspace = folder.to_string_lossy().into_owned();

    let (code, text) = scratch.run(&["run", "shop", "--workspace", &workspace, "--profile", "Work"]);
    assert!(code == Some(1) && text.contains("ERROR shop/ping"), "{text}");
    let (code, text) = scratch.run(&["run", "shop", "--workspace", &workspace]);
    assert!(code == Some(2) && text.contains("Approve for command line"), "the approval is not one of Default: {text}");
    let (code, text) = scratch.run(&["run", "--help"]);
    assert!(code == Some(0) && text.contains("--profile <name or id>"), "{text}");
}

#[test]
fn an_unknown_profile_or_a_bad_folder_ends_a_run_and_creates_nothing() {
    let scratch = Scratch::new("unknown");
    for (args, why) in [
        (&["run", "shop", "--profile", "Nope"][..], "There is no profile \"Nope\""),
        (&["run", "shop", "--profile"], "--profile needs"),
        (&["run", "shop", "--data-dir", "relative"], "--data-dir must be a full path"),
        (&["--data-dir", "\\\\server\\share"], "--data-dir must be a full path"),
    ] {
        let (code, text) = scratch.run(args);
        assert!(code == Some(2) && text.contains(why), "{args:?}: {text}");
    }
    assert_eq!(std::fs::read_dir(scratch.dir.join("roaming")).unwrap().count(), 0);
}
