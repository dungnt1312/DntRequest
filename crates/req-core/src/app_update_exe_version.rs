//! Self-update: which version a downloaded exe says it is. Windows reads the version resource of the file
//! (`crates/req-app/build.rs` puts it in); the file is not run. A release tag alone could name any exe.

use crate::app_update_check::parse_version;
use anyhow::Result;
use std::path::Path;

/// `exe` must say it is `offered`, and that must be newer than `current` (the running version).
pub fn require_version(exe: &Path, offered: &str, current: &str) -> Result<()> {
    let Some([major, minor, patch, build]) = file_version(exe) else {
        anyhow::bail!("the downloaded program doesn't say which version it is, so it wasn't installed");
    };
    let embedded = (u64::from(major), u64::from(minor), u64::from(patch));
    anyhow::ensure!(
        build == 0 && parse_version(offered) == Some(embedded),
        "the downloaded program is version {major}.{minor}.{patch}.{build}, but its release says {offered}, so it wasn't installed"
    );
    anyhow::ensure!(
        parse_version(current).is_some_and(|running| embedded > running),
        "the downloaded program is version {major}.{minor}.{patch}, not newer than the running {current}, so it wasn't installed"
    );
    Ok(())
}

/// The four numbers of the file version, `None` without a version resource.
#[cfg(windows)]
pub fn file_version(exe: &Path) -> Option<[u16; 4]> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    /// The resource of the file itself, not one of a language file (`.mui`) beside it.
    const FILE_VER_GET_NEUTRAL: u32 = 2;
    const SIGNATURE: u32 = 0xFEEF_04BD;
    #[link(name = "version")]
    unsafe extern "system" {
        fn GetFileVersionInfoSizeExW(flags: u32, file: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoExW(flags: u32, file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
        fn VerQueryValueW(block: *const c_void, sub_block: *const u16, value: *mut *mut c_void, len: *mut u32) -> i32;
    }
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let root = [u16::from(b'\\'), 0];
    // SAFETY: the strings end with a zero, `data` has the size Windows asked for, and `value` points into `data` with
    // the length that is checked before the read.
    unsafe {
        let size = GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, path.as_ptr(), &mut 0);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        if GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL, path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut value, mut len) = (std::ptr::null_mut(), 0u32);
        // VS_FIXEDFILEINFO: signature, structure version, file version (high, low), ...
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut value, &mut len) == 0 || value.is_null() || len < 16 {
            return None;
        }
        let [signature, _, high, low] = value.cast::<[u32; 4]>().read_unaligned();
        (signature == SIGNATURE).then_some([(high >> 16) as u16, high as u16, (low >> 16) as u16, low as u16])
    }
}

#[cfg(not(windows))]
pub fn file_version(_exe: &Path) -> Option<[u16; 4]> {
    None
}
