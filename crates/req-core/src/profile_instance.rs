//! The names under which the processes of the app find each other. They are made from the folder the profiles are in, so
//! that a test with folders of its own never meets the app of the user.

use crate::data_root::AppDirs;
use crate::named_mutex::exists;
use crate::profile_registry::ProfileKey;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The lock of the versions before profiles, which know the default data only.
pub const FIRST_INSTANCE_NAME: &str = "Local\\ReqStudio.SingleInstance";

/// Sixteen hex digits that stand for a path, whatever its letter case.
pub(crate) fn path_mark(path: &Path) -> String {
    let hash = Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes());
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

impl AppDirs {
    /// For something the processes of these profiles share.
    pub(crate) fn object_name(&self, what: &str) -> String {
        format!("Local\\ReqStudio.{what}.{}", path_mark(self.base()))
    }

    /// Exists while a window of the profile is open. Default keeps its old name, so an old version and a new one still
    /// exclude each other; not when `%APPDATA%` was pointed elsewhere, for that is not the data of the old version.
    pub fn instance_name(&self, key: &ProfileKey) -> String {
        if *key == ProfileKey::Default && roaming_folder().is_some_and(|real| path_mark(&real) == path_mark(self.base())) {
            return FIRST_INSTANCE_NAME.into();
        }
        format!("{}.{}", self.object_name("SingleInstance"), key.as_str())
    }

    /// Exists while `run --profile` works with the profile.
    pub fn run_name(&self, key: &ProfileKey) -> String {
        format!("{}.{}", self.object_name("CommandLineRun"), key.as_str())
    }

    pub fn is_open(&self, key: &ProfileKey) -> bool {
        exists(&self.instance_name(key))
    }
}

/// The roaming folder as Windows knows it, whatever the environment variable says.
#[cfg(windows)]
fn roaming_folder() -> Option<PathBuf> {
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const ROAMING_APP_DATA: Guid = Guid(0x3EB685DB, 0x65F9, 0x4CF6, [0xA0, 0x3A, 0xE3, 0xEF, 0x65, 0x72, 0x9F, 0x3D]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(memory: *mut c_void);
    }
    let mut path: *mut u16 = std::ptr::null_mut();
    // SAFETY: on success `path` is a text that ends with a zero; it is ours to free, also after a failure.
    unsafe {
        let found = SHGetKnownFolderPath(&ROAMING_APP_DATA, 0, std::ptr::null_mut(), &mut path) >= 0 && !path.is_null();
        let folder = found.then(|| {
            let len = (0..).take_while(|at| *path.add(*at) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(path, len)).into()
        });
        CoTaskMemFree(path.cast());
        folder
    }
}

#[cfg(not(windows))]
fn roaming_folder() -> Option<PathBuf> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::{FIRST_INSTANCE_NAME, roaming_folder};
    use crate::data_root::AppDirs;
    use crate::profile_registry::ProfileKey;
    use std::path::Path;

    /// Names only: nothing with the real folder is opened or created.
    #[test]
    fn the_old_lock_is_for_the_real_default_data_only() {
        let real = AppDirs::at(&roaming_folder().unwrap());
        assert_eq!(real.instance_name(&ProfileKey::Default), FIRST_INSTANCE_NAME);
        let (one, other) = (AppDirs::at(Path::new(r"C:\temp\one")), AppDirs::at(Path::new(r"C:\temp\other")));
        let names = [&one, &other].map(|dirs| dirs.instance_name(&ProfileKey::Default));
        assert!(names[0] != names[1] && !names.contains(&FIRST_INSTANCE_NAME.to_string()));
        assert_eq!(names[0], AppDirs::at(Path::new(r"c:\TEMP\one")).instance_name(&ProfileKey::Default));
        assert_ne!(names[0], one.run_name(&ProfileKey::Default));
    }
}
