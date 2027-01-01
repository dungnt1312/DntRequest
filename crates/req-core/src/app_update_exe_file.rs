//! Self-update: the files beside the running exe, `<exe>.new`, `.old` and `.bad`, and the hold on `<exe>.new` between
//! its check and its installation. While a [`VerifiedExe`] is alive Windows lets nobody write, replace, rename or delete
//! the file, and the file that is renamed into place is the open one, whatever its path names by then.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek};
use std::path::{Path, PathBuf};

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "ReqStudio.exe".into());
    exe.with_file_name(format!("{name}{suffix}"))
}

/// Where the previous exe is kept until the next start.
pub fn old_path(exe: &Path) -> PathBuf {
    sibling(exe, ".old")
}

/// Where the downloaded exe waits before the swap.
pub fn new_path(exe: &Path) -> PathBuf {
    sibling(exe, ".new")
}

/// Where a new exe that failed to start is parked during `roll_back`.
pub fn bad_path(exe: &Path) -> PathBuf {
    sibling(exe, ".bad")
}

/// Removes what an earlier run left at `path`. A link or a folder is not from the updater: it stays and is an error.
pub fn remove_leftover(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("couldn't look at {}", path.display())),
        Ok(entry) if !entry.file_type().is_file() => anyhow::bail!("{} is not a regular file, remove it first", path.display()),
        Ok(_) => std::fs::remove_file(path).with_context(|| format!("couldn't delete {}", path.display())),
    }
}

/// A new, empty file that only this process can write. Fails if there is anything at `path`, a link included.
pub fn create_exclusive(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, windows::FILE_SHARE_READ);
    options.open(path).with_context(|| format!("couldn't create {}", path.display()))
}

/// SHA-256 of everything in `file`, lower-case hex.
pub fn sha256_of(file: &mut File) -> Result<String> {
    file.rewind()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A downloaded exe whose content was compared with the release's checksum, held open so that it stays that way.
#[derive(Debug)]
pub struct VerifiedExe {
    path: PathBuf,
    file: File,
    sha256: String,
}

impl VerifiedExe {
    /// Opens `path`, keeps others from changing it, then hashes it. `sha256` is hex in any case.
    pub fn open(path: &Path, sha256: &str) -> Result<Self> {
        let file = open_held(path).with_context(|| format!("couldn't open {}", path.display()))?;
        anyhow::ensure!(file.metadata()?.file_type().is_file(), "{} is not a regular file", path.display());
        let mut exe = Self { path: path.to_owned(), file, sha256: sha256.to_ascii_lowercase() };
        exe.verify()?;
        Ok(exe)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Hashes the open file again.
    pub fn verify(&mut self) -> Result<()> {
        anyhow::ensure!(sha256_of(&mut self.file)? == self.sha256, "SHA-256 mismatch (broken download or altered file)");
        Ok(())
    }

    /// Renames the open file itself. Fails if there is something at `to`.
    pub fn rename_to(&self, to: &Path) -> std::io::Result<()> {
        #[cfg(windows)]
        return windows::rename_open_file(&self.file, to);
        #[cfg(not(windows))]
        std::fs::rename(&self.path, to)
    }
}

/// A virus scanner may hold a file that was just written for a moment.
fn open_held(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.access_mode(windows::GENERIC_READ | windows::DELETE).share_mode(windows::FILE_SHARE_READ).custom_flags(windows::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut tries = 0;
    loop {
        match options.open(path) {
            Err(err) if tries < 20 && err.raw_os_error() == Some(32) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use std::path::Path;

    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const DELETE: u32 = 0x0001_0000;
    pub const FILE_SHARE_READ: u32 = 1;
    pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_RENAME_INFO: i32 = 3;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(file: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
    }

    /// `FILE_RENAME_INFO` without its name, which follows directly after `name_bytes`.
    #[repr(C)]
    struct RenameHead {
        replace: u32,
        root: *mut c_void,
        name_bytes: u32,
    }

    pub fn rename_open_file(file: &File, to: &Path) -> std::io::Result<()> {
        let name: Vec<u16> = std::path::absolute(to)?.as_os_str().encode_wide().collect();
        let name_at = std::mem::offset_of!(RenameHead, name_bytes) + 4;
        let size = (name_at + (name.len() + 1) * 2).max(size_of::<RenameHead>());
        // Of u64 for the alignment the struct needs; zeroed, so the name ends with a zero.
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let start = buffer.as_mut_ptr().cast::<u8>();
        // SAFETY: `buffer` is large enough for the head and the name, and lives until the call is over.
        let ok = unsafe {
            start.cast::<RenameHead>().write(RenameHead { replace: 0, root: std::ptr::null_mut(), name_bytes: (name.len() * 2) as u32 });
            std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), start.add(name_at), name.len() * 2);
            SetFileInformationByHandle(file.as_raw_handle(), FILE_RENAME_INFO, start.cast(), size as u32)
        };
        if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }
}
