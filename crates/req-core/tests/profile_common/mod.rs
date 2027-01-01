//! Temp folders that stand for `%APPDATA%` in the tests of profiles. Nothing here looks at the real one.

#![allow(dead_code)]

use req_core::data_root::AppDirs;
use req_core::profile_registry::{Profile, ProfileColor};
use req_core::profile_store::ProfileStore;
use req_core::windows_dpapi_secret::unprotect;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct AppData {
    pub base: PathBuf,
    pub store: ProfileStore,
}

impl AppData {
    pub fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("req-profiles-{}-{n}-{}", std::process::id(), env!("CARGO_CRATE_NAME")));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        Self { store: ProfileStore::new(AppDirs::at(&base)), base }
    }

    pub fn registry_file(&self) -> PathBuf {
        self.base.join("ReqStudio").join("profiles.json")
    }

    pub fn write_registry(&self, text: &str) {
        std::fs::create_dir_all(self.base.join("ReqStudio")).unwrap();
        std::fs::write(self.registry_file(), text).unwrap();
    }

    pub fn create(&self, name: &str) -> Profile {
        self.store.create(name, ProfileColor::Teal, &|_| true).unwrap()
    }

    pub fn root(&self, profile: &Profile) -> PathBuf {
        self.base.join("ReqStudio-profiles").join(profile.id.as_str())
    }
}

impl Drop for AppData {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// Every file below `dir` with its content.
pub fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().unwrap().is_dir() {
            found.extend(files(&entry.path()));
        } else {
            found.insert(entry.path(), std::fs::read(entry.path()).unwrap());
        }
    }
    found
}

/// Files that hold `value`, in the clear or behind DPAPI.
pub fn holding(dir: &Path, value: &str) -> Vec<PathBuf> {
    let has = |bytes: &[u8]| bytes.windows(value.len()).any(|w| w == value.as_bytes());
    files(dir).into_iter().filter(|(_, bytes)| has(bytes) || unprotect(bytes).is_ok_and(|plain| has(&plain))).map(|(path, _)| path).collect()
}
