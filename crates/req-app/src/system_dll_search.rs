//! DLLs loaded by name while the program runs come from the Windows folder, never from the folder of the exe: that
//! may be Downloads, where a web site can leave a file called like a system DLL. The DLLs the exe imports are
//! loaded before `main`; for those `build.rs` sets a linker flag.

/// Call first in `main`. Windows 8 or newer always has it:
/// <https://learn.microsoft.com/windows/win32/api/libloaderapi/nf-libloaderapi-setdefaultdlldirectories>.
/// Folders that a driver or a library adds with `AddDllDirectory` stay allowed; loading by full path is not affected.
#[cfg(windows)]
pub fn leave_out_the_exe_folder() {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories};
    // SAFETY: takes flags only.
    if let Err(err) = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS) } {
        req_core::error_log::note_error("couldn't restrict where DLLs are loaded from", &err);
    }
}

#[cfg(not(windows))]
pub fn leave_out_the_exe_folder() {}

#[cfg(all(test, windows))]
mod tests {
    use super::leave_out_the_exe_folder;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::LoadLibraryW;
    use windows::core::{HSTRING, w};

    #[test]
    fn a_dll_beside_the_exe_is_not_found_by_name() {
        let name = format!("req-planted-{}.dll", std::process::id());
        let planted = std::env::current_exe().unwrap().with_file_name(&name);
        let windows_folder = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        std::fs::copy(windows_folder.join("System32\\version.dll"), &planted).unwrap();
        // SAFETY: the file is a copy of a system DLL.
        let load = |name: &HSTRING| unsafe { LoadLibraryW(name).map(|dll| FreeLibrary(dll).unwrap()).is_ok() };
        let name = HSTRING::from(&name);
        let before = load(&name);
        leave_out_the_exe_folder();
        let after = load(&name);
        std::fs::remove_file(&planted).unwrap();
        assert_eq!((before, after), (true, false));
        // SAFETY: a system DLL.
        assert!(unsafe { LoadLibraryW(w!("winmm.dll")) }.is_ok());
    }
}