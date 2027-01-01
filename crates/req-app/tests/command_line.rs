//! `ReqStudio.exe run` as a program: which workspace it takes. It opens no window.

use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, save_agent_approvals};
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::JobId;
use req_core::workspace_store::Workspace;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(data: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ReqStudio")).arg("run").args(args).env("REQ_STUDIO_DATA_DIR", data).output().unwrap();
    (out.status.code(), String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned())
}

#[test]
fn the_folder_chosen_in_the_app_is_the_default_workspace() {
    let scratch = Scratch(std::env::temp_dir().join(format!("req-command-line-{}", std::process::id())));
    let data = scratch.0.join("data");
    let folder = |name: &str| {
        let folder = scratch.0.join(name);
        std::fs::create_dir_all(folder.join(name)).unwrap();
        // Port 1 answers nobody: the run starts and its request fails.
        std::fs::write(folder.join(name).join("ping.req.json"), r#"{"url": "http://127.0.0.1:1/"}"#).unwrap();
        folder
    };
    let (chosen, other) = (folder("chosen"), folder("other"));
    std::fs::create_dir_all(&data).unwrap();
    save_agent_approvals(&data, AgentApprovals::RELAXED.with(ApprovalKind::CommandLine, DefaultAnswer::Ask), &[]).unwrap();
    // What the project picker writes.
    let prefs = serde_json::json!({"workspace_dir": chosen, "recent_workspaces": [{"dir": other}]});
    std::fs::write(data.join("ui-prefs.json"), prefs.to_string()).unwrap();

    let (code, text) = run(&data, &["chosen"]);
    assert!(code == Some(2) && text.contains("Approve for command line"), "{text}");
    for (root, name) in [(&chosen, "chosen"), (&other, "other")] {
        let ws = Workspace::open(root).unwrap().with_data_dir(&data);
        prepare_approval(&ws, &JobId::CommandLine { path: name.into(), environment: None }).unwrap().commit(&ws).unwrap();
    }
    let (code, text) = run(&data, &["chosen"]);
    assert!(code == Some(1) && text.contains("ERROR chosen/ping"), "{text}");
    let (code, text) = run(&data, &["other"]);
    assert!(code == Some(2) && text.contains("not found"), "{text}");
    let (code, text) = run(&data, &["other", "--workspace", &other.to_string_lossy()]);
    assert!(code == Some(1) && text.contains("ERROR other/ping"), "{text}");
    let (code, text) = run(&data, &["--help"]);
    assert!(code == Some(0) && text.contains("the project open in the app; needed when several are open") && text.contains("not the one chosen in a panel"), "{text}");

    // Two panels of one project, then of two.
    let panels = |second: &Path| {
        let prefs = serde_json::json!({"workspace_dir": chosen, "panels": {"focused": 1, "panels": [{"id": 1, "project": {"dir": chosen}}, {"id": 2, "project": {"dir": second}}]}});
        std::fs::write(data.join("ui-prefs.json"), prefs.to_string()).unwrap();
    };
    panels(&chosen);
    let (code, text) = run(&data, &["chosen"]);
    assert!(code == Some(1) && text.contains("ERROR chosen/ping"), "{text}");
    panels(&other);
    let (code, text) = run(&data, &["chosen"]);
    assert!(code == Some(2) && text.contains("Several projects are open; add --workspace <folder>"), "{text}");
    let (code, text) = run(&data, &["chosen", "--workspace", &chosen.to_string_lossy()]);
    assert!(code == Some(1) && text.contains("ERROR chosen/ping"), "{text}");
}
