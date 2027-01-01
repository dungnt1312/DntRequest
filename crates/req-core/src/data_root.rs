//! Where the data of this process is. Decided once, before anything is read (`DataRoot::fix`), and the same until the
//! process ends: every store asks `app_paths::app_data_dir`, which answers from here. This is the only file that knows
//! the folders of the app under `%APPDATA%` and Documents.

use crate::app_paths::now_ms;
use crate::profile_registry::{ProfileId, ProfileKey};
use anyhow::{Result, bail, ensure};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::OnceLock;

pub const DATA_DIR_VARIABLE: &str = "REQ_STUDIO_DATA_DIR";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootKind {
    Default,
    /// `folder`: the name of its own folder for collections.
    Profile { id: ProfileId, folder: String },
    /// `--data-dir` or `REQ_STUDIO_DATA_DIR`: in no list, and it knows of none.
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRoot {
    pub dir: PathBuf,
    pub kind: RootKind,
}

static FIXED: OnceLock<DataRoot> = OnceLock::new();

impl DataRoot {
    /// For the rest of the process. A second call is a mistake of the program.
    pub fn fix(self) -> Result<()> {
        ensure!(FIXED.set(self).is_ok(), "the data folder is decided already");
        Ok(())
    }

    /// The decided one. Without a decision (tests of the core): what the environment says now.
    pub fn current() -> DataRoot {
        FIXED.get().cloned().unwrap_or_else(|| {
            let custom = std::env::var_os(DATA_DIR_VARIABLE).map(|dir| checked_data_dir(dir, DATA_DIR_VARIABLE));
            match custom {
                Some(Ok(dir)) => DataRoot { dir, kind: RootKind::Custom },
                // Going on with the real folder would write where the person who set it did not want anything written.
                Some(Err(error)) => {
                    eprintln!("{error:#}");
                    std::process::exit(2)
                }
                None => DataRoot { dir: AppDirs::of_user().default_root(), kind: RootKind::Default },
            }
        })
    }

    /// `None` for a custom folder.
    pub fn profile(&self) -> Option<ProfileKey> {
        match &self.kind {
            RootKind::Default => Some(ProfileKey::Default),
            RootKind::Profile { id, .. } => Some(ProfileKey::Other(id.clone())),
            RootKind::Custom => None,
        }
    }

    /// Where the collections of this profile are unless its user picks another folder. Those of other profiles are beside
    /// the default one, not in it: a folder in a workspace is one of its collections.
    pub fn workspace_folder(&self, documents: &Path) -> PathBuf {
        match &self.kind {
            RootKind::Profile { folder, .. } => documents.join("ReqStudio-profiles").join(folder),
            RootKind::Default | RootKind::Custom => documents.join("ReqStudio"),
        }
    }

    /// What all profiles share besides their list: the settings of the updater. A custom folder has its own.
    pub fn shared_dir(&self) -> PathBuf {
        match self.kind {
            RootKind::Custom => self.dir.clone(),
            _ => AppDirs::of_user().default_root(),
        }
    }
}

/// The folders of the app below one `%APPDATA%`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDirs {
    base: PathBuf,
}

impl AppDirs {
    pub fn at(base: &Path) -> Self {
        Self { base: base.to_path_buf() }
    }

    pub fn of_user() -> Self {
        Self { base: std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")) }
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn default_root(&self) -> PathBuf {
        self.base.join("ReqStudio")
    }

    /// Holds the roots of all other profiles and nothing else.
    pub fn profiles_dir(&self) -> PathBuf {
        self.base.join("ReqStudio-profiles")
    }

    pub fn profile_root(&self, id: &ProfileId) -> PathBuf {
        self.profiles_dir().join(id.as_str())
    }

    /// A free name below `profiles_dir` for a root that is being deleted. No id has a dot.
    pub(crate) fn parked_root(&self, id: &ProfileId) -> PathBuf {
        self.profiles_dir().join(format!("{}.deleted-{}", id.as_str(), now_ms()))
    }

    /// The root of a profile as it may be opened or deleted: it lies directly below `profiles_dir` and no link leads
    /// anywhere else. It may not exist.
    pub fn checked_profile_root(&self, id: &ProfileId) -> Result<PathBuf> {
        let (profiles, root) = (self.profiles_dir(), self.profile_root(id));
        for dir in [&profiles, &root] {
            match std::fs::symlink_metadata(dir) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(self.profile_root(id)),
                Err(error) => bail!("couldn't look at {}: {error}", dir.display()),
                Ok(found) if is_link(&found) => bail!("{} is a link to another place; the app does not follow it", dir.display()),
                Ok(found) if !found.is_dir() => bail!("{} is not a folder", dir.display()),
                Ok(_) => {}
            }
        }
        ensure!(root.canonicalize()?.parent() == Some(profiles.canonicalize()?.as_path()), "{} is not in the folder of the profiles", root.display());
        Ok(root)
    }
}

/// Symbolic links, junctions and every other kind of reparse point.
#[cfg(windows)]
fn is_link(found: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    found.file_attributes() & REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(found: &std::fs::Metadata) -> bool {
    found.file_type().is_symlink()
}

/// A data folder somebody named (`said_by`): everything the app trusts lives there, so only a full path on a drive is
/// taken. A share or device path could be another computer's, and a relative one depends on who starts the app.
pub fn checked_data_dir(dir: OsString, said_by: &str) -> Result<PathBuf> {
    let dir = PathBuf::from(dir);
    let mut parts = dir.components();
    let on_drive = if cfg!(windows) { matches!(parts.next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))) } else { true };
    let plain = on_drive && parts.next() == Some(Component::RootDir) && parts.all(|part| matches!(part, Component::Normal(_)));
    ensure!(plain, "{said_by} must be a full path on a local drive, without \"..\": {}", dir.display());
    Ok(dir)
}

/// Why a custom data folder is in a bad place. `synced`: the folders OneDrive says it keeps.
pub fn location_warning(dir: &Path, synced: &[PathBuf]) -> Option<&'static str> {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let dir = lower(dir);
    let service = |name: &str| ["onedrive", "dropbox", "google drive", "my drive"].iter().any(|known| name == *known || name.starts_with(&format!("{known} -")));
    if synced.iter().any(|folder| dir.starts_with(lower(folder))) || dir.components().any(|part| service(&part.as_os_str().to_string_lossy())) {
        return Some("This data folder is in a synced folder. The request log can be damaged when it is synced while the app is open, and secrets cannot be read on another computer or by another Windows user.");
    }
    is_network_drive(&dir).then_some("This data folder is on a network drive. The request log can be damaged there, and secrets cannot be read on another computer or by another Windows user.")
}

/// The folders OneDrive keeps, as it tells every program.
pub fn synced_folders() -> Vec<PathBuf> {
    ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"].iter().filter_map(std::env::var_os).filter(|dir| !dir.is_empty()).map(PathBuf::from).collect()
}

#[cfg(windows)]
fn is_network_drive(dir: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const REMOTE: u32 = 4;
    let Some(Component::Prefix(drive)) = dir.components().next() else { return false };
    let root: Vec<u16> = drive.as_os_str().encode_wide().chain([u16::from(b'\\'), 0]).collect();
    // SAFETY: `root` ends with a zero and lives through the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == REMOTE }
}

#[cfg(not(windows))]
fn is_network_drive(_: &Path) -> bool {
    false
}
