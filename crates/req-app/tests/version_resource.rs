//! The compiled exe says the version of Cargo.toml in its Windows version resource: the updater refuses one without it.
#![cfg(windows)]

use req_core::app_update_exe_file::{VerifiedExe, new_path, sha256_of};
use req_core::app_update_exe_version::{file_version, require_version};
use req_core::app_update_install::{self_check, swap_in};
use std::path::Path;

#[test]
fn the_exe_carries_the_version_of_cargo_toml() {
    let exe = Path::new(env!("CARGO_BIN_EXE_ReqStudio"));
    let number = |text: &str| text.parse::<u16>().unwrap();
    let expected = [number(env!("CARGO_PKG_VERSION_MAJOR")), number(env!("CARGO_PKG_VERSION_MINOR")), number(env!("CARGO_PKG_VERSION_PATCH")), 0];
    assert_eq!(file_version(exe), Some(expected));
    // An installed 0.0.0 would take it as the update it is, and as no other.
    require_version(exe, env!("CARGO_PKG_VERSION"), "0.0.0").unwrap();
    assert!(require_version(exe, "99.0.0", "0.0.0").is_err());
    assert!(require_version(exe, env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_VERSION")).is_err());
}

/// The steps after a download, with the real program as `<exe>.new`. `--self-check` opens no window.
#[test]
fn the_real_exe_starts_while_it_is_held_and_is_swapped_in() {
    let dir = std::env::temp_dir().join(format!("req-update-real-exe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("ReqStudio.exe");
    std::fs::write(&exe, b"running build").unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_ReqStudio"), new_path(&exe)).unwrap();
    let hash = sha256_of(&mut std::fs::File::open(new_path(&exe)).unwrap()).unwrap();
    let held = VerifiedExe::open(&new_path(&exe), &hash).unwrap();
    require_version(held.path(), env!("CARGO_PKG_VERSION"), "0.0.0").unwrap();
    self_check(held.path()).unwrap();
    swap_in(&exe, held).unwrap();
    assert_eq!(sha256_of(&mut std::fs::File::open(&exe).unwrap()).unwrap(), hash);
    let _ = std::fs::remove_dir_all(&dir);
}