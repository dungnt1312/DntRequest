//! The updater with several processes: one of them at a time, and settings none of them loses.

use req_core::app_update_state::UpdateState;
use req_core::app_update_turn::UpdateTurn;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXE: &str = "REQ_TEST_UPDATED_EXE";

/// Not a test of its own: the other window, which is updating until it is ended.
#[test]
#[ignore = "started by only_one_process_updates_an_exe"]
fn child_that_updates() {
    let exe = PathBuf::from(std::env::var_os(EXE).unwrap());
    let _turn = UpdateTurn::take(&exe).unwrap().unwrap();
    println!("\nupdating");
    let _ = std::io::stdin().read(&mut [0]);
}

#[test]
fn only_one_process_updates_an_exe() {
    let exe = std::env::temp_dir().join(format!("req-turn-{}", std::process::id())).join("ReqStudio.exe");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_that_updates", "--ignored", "--nocapture"])
        .env(EXE, &exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|line| line.unwrap() == "updating"));
    assert!(UpdateTurn::take(&exe).unwrap().is_none());
    // The same file, written in another way.
    assert!(UpdateTurn::take(Path::new(&exe.to_string_lossy().to_uppercase())).unwrap().is_none());
    assert!(UpdateTurn::take(&exe.with_file_name("Other.exe")).unwrap().is_some());
    // However it ends, the next one can begin.
    child.kill().unwrap();
    child.wait().unwrap();
    let mine = UpdateTurn::take(&exe).unwrap().unwrap();
    assert!(UpdateTurn::take(&exe).unwrap().is_none());
    drop(mine);
    UpdateTurn::take(&exe).unwrap().unwrap().keep_until_exit();
    assert!(UpdateTurn::take(&exe).unwrap().is_none());
}

#[test]
fn windows_that_share_the_settings_lose_no_change() {
    let dir = std::env::temp_dir().join(format!("req-update-shared-{}", std::process::id()));
    let file = dir.join("update-state.json");
    let edit = |change: fn(&mut UpdateState)| {
        let file = file.clone();
        std::thread::spawn(move || (0..40).for_each(|_| drop(UpdateState::change_at(&file, change))))
    };
    let both = [edit(|state| state.last_check_ms += 1), edit(|state| state.last_manual_check_ms += 1)];
    both.into_iter().for_each(|thread| thread.join().unwrap());
    let state = UpdateState::from_file(std::fs::read(&file), "");
    assert_eq!((state.last_check_ms, state.last_manual_check_ms), (40, 40));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
