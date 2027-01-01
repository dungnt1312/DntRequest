//! A settings file that is missing, damaged or locked: real files, several threads.

use SettingsProblem::{Damaged, Missing};
use req_core::settings_file_recovery::{SettingsNotice, SettingsProblem, load_settings, peek_settings, save_settings, take_settings_notices};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Rights {
    agents_may_write: bool,
    name: String,
}

fn strict() -> Rights {
    Rights { agents_may_write: false, name: "strict".into() }
}

/// The notices are those of the process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Folder(PathBuf, #[allow(dead_code)] MutexGuard<'static, ()>);

impl Folder {
    fn new(name: &str) -> Self {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("req-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        take_settings_notices();
        Self(dir, turn)
    }

    fn file(&self) -> PathBuf {
        self.0.join("prefs.json")
    }

    fn copy(&self) -> PathBuf {
        self.0.join("prefs.last-good.json")
    }

    fn damaged(&self) -> Vec<Vec<u8>> {
        let names = std::fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().path());
        names.filter(|path| path.to_string_lossy().contains("prefs.damaged-")).map(|path| std::fs::read(path).unwrap()).collect()
    }

    fn save(&self, name: &str) -> Rights {
        let rights = Rights { agents_may_write: true, name: name.into() };
        save_settings(&self.file(), &rights).unwrap();
        rights
    }

    fn on_disk(&self) -> Rights {
        serde_json::from_slice(&std::fs::read(self.file()).unwrap()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(file: &Path) -> Option<Rights> {
    load_settings(file, strict)
}

/// (problem, from the copy, damaged file kept, saving stopped) of each notice.
fn told() -> Vec<(SettingsProblem, bool, bool, bool)> {
    let short = |notice: SettingsNotice| (notice.problem, notice.from_copy, notice.kept_as.is_some(), notice.saving_stopped);
    take_settings_notices().into_iter().map(short).collect()
}

#[test]
fn where_nothing_ever_was_there_is_nothing_to_tell() {
    let f = Folder::new("none");
    assert_eq!((load(&f.file()), peek_settings(&f.file(), strict)), (None, None));
    assert!(told().is_empty() && std::fs::read_dir(&f.0).unwrap().count() == 0);
}

#[test]
fn a_missing_file_comes_back_from_its_copy() {
    let f = Folder::new("missing");
    let saved = f.save("mine");
    std::fs::remove_file(f.file()).unwrap();
    assert_eq!(peek_settings(&f.file(), strict), Some(saved.clone()));
    assert!(!f.file().exists(), "a peek changes nothing");
    assert_eq!(load(&f.file()), Some(saved.clone()));
    assert_eq!((f.on_disk(), told()), (saved, vec![(Missing, true, false, false)]));
    f.save("later");

    // A copy that says nothing is no permission for the defaults.
    std::fs::remove_file(f.file()).unwrap();
    std::fs::write(f.copy(), [0u8; 40]).unwrap();
    assert_eq!(load(&f.file()), Some(strict()));
    assert_eq!(told(), [(Missing, false, false, false)]);

    // To start anew both are deleted.
    std::fs::remove_file(f.file()).unwrap();
    std::fs::remove_file(f.copy()).unwrap();
    assert_eq!(load(&f.file()), None);
    assert!(told().is_empty());
}

#[test]
fn a_damaged_file_gives_the_last_good_copy_and_is_kept() {
    let f = Folder::new("copy");
    // Half a file, what a power cut leaves, and an empty one.
    for (n, damage) in [&b"{\"name\": \"ha"[..], &[0u8; 300], b""].into_iter().enumerate() {
        let saved = f.save(&format!("mine {n}"));
        std::fs::write(f.file(), damage).unwrap();
        assert_eq!(peek_settings(&f.file(), strict), Some(saved.clone()));
        assert!(std::fs::read(f.file()).unwrap() == damage && f.damaged().len() == n, "a peek changes nothing");
        assert_eq!(load(&f.file()), Some(saved.clone()));
        assert!(f.damaged().iter().any(|kept| kept == damage));
        // Repaired: the next one reads a good file, and nothing is told again.
        assert_eq!((f.on_disk(), load(&f.file())), (saved.clone(), Some(saved)));
        assert_eq!(told(), [(Damaged, true, true, false)], "each time it happens");
    }
}

#[test]
fn without_a_copy_the_strictest_choice_is_used_and_stored() {
    let f = Folder::new("lost");
    std::fs::write(f.file(), "{ broken").unwrap();
    std::fs::write(f.copy(), "also broken").unwrap();
    assert_eq!(load(&f.file()), Some(strict()));
    assert_eq!(load(&f.file()), Some(strict()));
    assert_eq!(f.damaged(), [b"{ broken"]);
    assert_eq!(told(), [(Damaged, false, true, false)]);
    // The user goes on from there.
    let mine = f.save("mine");
    assert_eq!(load(&f.file()), Some(mine));
}

#[test]
fn damaged_files_do_not_pile_up() {
    let f = Folder::new("pile");
    for n in 0..6 {
        f.save("mine");
        std::fs::write(f.file(), format!("broken {n}")).unwrap();
        load(&f.file()).unwrap();
        std::thread::sleep(Duration::from_millis(3));
    }
    let mut kept = f.damaged();
    kept.sort();
    assert_eq!(kept, [b"broken 3", b"broken 4", b"broken 5"]);
}

#[test]
fn a_file_edited_by_hand_becomes_the_copy() {
    let f = Folder::new("hand");
    f.save("mine");
    // Windows editors may put a mark in front.
    std::fs::write(f.file(), "\u{feff}{\"agents_may_write\": false, \"name\": \"by hand\"}").unwrap();
    let by_hand = Rights { agents_may_write: false, name: "by hand".into() };
    assert_eq!(load(&f.file()), Some(by_hand.clone()));
    std::fs::write(f.file(), "broken").unwrap();
    assert_eq!(load(&f.file()), Some(by_hand), "not the looser one of before");
}

#[test]
fn many_threads_get_the_same_answer_and_one_notice() {
    let f = Folder::new("threads");
    let saved = f.save("mine");
    std::fs::write(f.file(), "broken").unwrap();
    std::thread::scope(|scope| {
        let loads: Vec<_> = (0..16).map(|_| scope.spawn(|| load(&f.file()))).collect();
        loads.into_iter().for_each(|load| assert_eq!(load.join().unwrap(), Some(saved.clone())));
    });
    assert_eq!((f.damaged().len(), told().len()), (1, 1));
}

#[cfg(windows)]
mod locked_files {
    use super::{Folder, load, strict, told};
    use req_core::settings_file_recovery::SettingsProblem::{Locked, Missing};
    use req_core::settings_file_recovery::{peek_settings, save_settings};
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn lock(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(file).unwrap()
    }

    #[test]
    fn one_without_a_copy_is_never_replaced() {
        let f = Folder::new("locked");
        let good = br#"{"agents_may_write": true, "name": "mine"}"#;
        std::fs::write(f.file(), good).unwrap();
        let held = lock(&f.file());
        assert_eq!(load(&f.file()), Some(strict()));
        drop(held);
        let error = save_settings(&f.file(), &strict()).unwrap_err().to_string();
        assert_eq!(error, "prefs.json could not be read, so changes are not saved to it until you restart the app.");
        assert!(std::fs::read(f.file()).unwrap() == good && f.damaged().is_empty());
        assert_eq!(told(), [(Locked, false, false, true)]);
    }

    #[test]
    fn one_locked_for_a_moment_is_waited_for() {
        let f = Folder::new("moment");
        let saved = f.save("mine");
        let held = lock(&f.file());
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            drop(held);
        });
        assert_eq!(load(&f.file()), Some(saved));
        release.join().unwrap();
        assert!(told().is_empty());
        f.save("later");
    }

    /// What the toast says stays true until the restart, and nothing in memory gets over the real file.
    #[test]
    fn with_a_copy_nothing_is_saved_or_read_again_either() {
        let f = Folder::new("frozen");
        // Saved twice with the same content: the copy is as new as the file all the same.
        f.save("mine");
        std::thread::sleep(Duration::from_millis(30));
        let saved = f.save("mine");
        let held = lock(&f.file());
        assert_eq!(load(&f.file()), Some(saved.clone()));
        let started = Instant::now();
        assert_eq!(load(&f.file()), Some(saved.clone()));
        assert!(started.elapsed() < Duration::from_millis(100), "it does not wait again");
        drop(held);
        std::fs::write(f.file(), r#"{"name": "changed elsewhere"}"#).unwrap();
        assert_eq!(load(&f.file()), Some(saved.clone()));
        assert!(save_settings(&f.file(), &saved).is_err() && f.on_disk().name == "changed elsewhere");
        assert_eq!(told(), [(Locked, true, false, true)]);
    }

    /// The file may forbid by now what the copy still allows.
    #[test]
    fn a_copy_that_is_older_than_the_file_is_not_used() {
        let f = Folder::new("older");
        f.save("looser");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(f.file(), r#"{"agents_may_write": false}"#).unwrap();
        let held = lock(&f.file());
        assert_eq!((peek_settings(&f.file(), strict), load(&f.file())), (Some(strict()), Some(strict())));
        drop(held);
        assert_eq!(told(), [(Locked, false, false, true)]);
    }

    #[test]
    fn a_locked_copy_of_a_missing_file_is_not_replaced() {
        let f = Folder::new("locked-copy");
        let saved = f.save("mine");
        std::fs::remove_file(f.file()).unwrap();
        let held = lock(&f.copy());
        assert_eq!(load(&f.file()), Some(strict()));
        drop(held);
        assert!(save_settings(&f.file(), &strict()).is_err() && !f.file().exists());
        assert_eq!((peek_settings(&f.file(), strict), told()), (Some(saved), vec![(Missing, false, false, true)]));
    }
}
