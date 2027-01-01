//! The desktop shortcut of a profile: starts this program with `--profile <id>`. Written only when the user presses the button.
//! The file is named after the profile's slug, since a name may hold what no file name can.

use anyhow::{Context, Result};
use req_core::profile_registry::ProfileKey;
use std::path::{Path, PathBuf};

/// The user's Desktop. While the app is captured off-screen: the folder of `REQ_STUDIO_DEV_SAVE_DIR`, never the Desktop.
pub fn desktop_folder() -> Result<PathBuf> {
    if crate::offscreen_capture_mode::enabled() {
        return std::env::var_os("REQ_STUDIO_DEV_SAVE_DIR").map(PathBuf::from).context("no folder for exports is set");
    }
    known_desktop()
}

#[cfg(windows)]
fn known_desktop() -> Result<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the text is copied before it is freed.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).context("Windows names no Desktop folder")?;
        let folder = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(PathBuf::from(folder?))
    }
}

/// Replaces an earlier shortcut to the same profile.
#[cfg(windows)]
pub fn write_shortcut(folder: &Path, exe: &Path, key: &ProfileKey, slug: &str) -> Result<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface as _};
    let file = folder.join(format!("DntRequest - {slug}.lnk"));
    let _com = Com::start();
    // SAFETY: COM runs on this thread until `_com` is dropped, after the objects; every text lives through its call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe))?;
        link.SetArguments(&HSTRING::from(format!("--profile {}", key.as_str())))?;
        link.SetIconLocation(&HSTRING::from(exe), 0)?;
        if let Some(home) = exe.parent() {
            link.SetWorkingDirectory(&HSTRING::from(home))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(file.as_path()), true)?;
    }
    Ok(file)
}

/// COM on this thread, as long as it is needed.
#[cfg(windows)]
struct Com(bool);

#[cfg(windows)]
impl Com {
    fn start() -> Self {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: a plain call. It fails when the thread runs COM in another way; then that one is used.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

#[cfg(windows)]
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: pairs the successful start.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(not(windows))]
fn known_desktop() -> Result<PathBuf> {
    anyhow::bail!("only on Windows")
}

#[cfg(not(windows))]
pub fn write_shortcut(_: &Path, _: &Path, _: &ProfileKey, _: &str) -> Result<PathBuf> {
    anyhow::bail!("only on Windows")
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Com, write_shortcut};
    use req_core::profile_registry::{ProfileId, ProfileKey};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface as _};

    /// Into a temp folder, never the Desktop.
    #[test]
    fn the_shortcut_starts_this_program_with_the_id() {
        let folder = std::env::temp_dir().join(format!("req-shortcut-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let exe = std::env::current_exe().unwrap();
        let key = ProfileKey::Other(ProfileId::parse("abcdefabcdef").unwrap());
        let file = write_shortcut(&folder, &exe, &key, "work").unwrap();
        // Again: replaced.
        assert_eq!(write_shortcut(&folder, &exe, &key, "work").unwrap(), file);
        assert_eq!((std::fs::read_dir(&folder).unwrap().count(), file.file_name().unwrap().to_str()), (1, Some("DntRequest - work.lnk")));
        let _com = Com::start();
        let (mut path, mut arguments) = ([0u16; 1024], [0u16; 256]);
        // SAFETY: the buffers live through the calls, which know their lengths.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(file.as_path()), STGM_READ).unwrap();
            link.GetPath(&mut path, std::ptr::null_mut(), 0).unwrap();
            link.GetArguments(&mut arguments).unwrap();
        }
        let text = |buffer: &[u16]| String::from_utf16_lossy(buffer).trim_end_matches('\0').to_string();
        assert_eq!((text(&path).to_lowercase(), text(&arguments).as_str()), (exe.to_string_lossy().to_lowercase(), "--profile abcdefabcdef"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
