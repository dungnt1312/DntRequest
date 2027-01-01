//! Finding the main windows of the app's processes. Each carries window properties: one that says it is a main window, one named
//! after its profile's instance name. A title can say anything, since names and requests are in it; it is looked at only
//! to find windows of versions that set no property.

use req_core::profile_store::ProfileStore;

#[cfg(windows)]
pub use imp::{bring_to_front_of, exe_of, mark, others_of_this_exe, profile_of_process};

/// Ends every title of the app; the former name is that of older versions.
pub const APP_TITLE: &str = "DntRequest";
const FORMER_TITLE: &str = "Req Studio";
pub const TITLE_SEPARATOR: &str = " · ";
/// GPUI's window class: a browser or an editor with such a title is not taken for the app.
const WINDOW_CLASS: &str = "Zed::Window";

fn has_title_of_the_app(title: &str) -> bool {
    [APP_TITLE, FORMER_TITLE].iter().filter_map(|name| title.strip_suffix(name)).any(|before| before.is_empty() || before.ends_with(TITLE_SEPARATOR))
}

/// The name of the profile a window is marked for, if it is one of the list.
fn marked_profile(store: &ProfileStore, has_mark: impl Fn(&str) -> bool) -> Option<String> {
    let registry = store.load().registry;
    let key = registry.keys().into_iter().find(|key| has_mark(&store.dirs().instance_name(key)))?;
    registry.name_of(&key).map(String::from)
}

#[cfg(windows)]
mod imp {
    use super::{WINDOW_CLASS, has_title_of_the_app, marked_profile};
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use req_core::profile_instance::FIRST_INSTANCE_NAME;
    use req_core::profile_store::ProfileStore;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetPropW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, SetPropW, ShowWindow,
    };
    use windows::core::{BOOL, HSTRING, PWSTR, w};

    const MAIN_WINDOW: windows::core::PCWSTR = w!("DntRequest.MainWindow");
    /// Set instead of taking the focus while the app is captured off-screen: tests must not disturb who is at the computer.
    const ASKED_TO_FRONT: windows::core::PCWSTR = w!("DntRequest.AskedToFront");

    fn handle_of(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(raw) = handle.as_raw() else { return None };
        Some(HWND(raw.hwnd.get() as *mut core::ffi::c_void))
    }

    fn set(hwnd: HWND, name: &HSTRING, count: isize) {
        // SAFETY: the name lives through the call; the value is a number, not a pointer. Windows drops it with the window.
        let _ = unsafe { SetPropW(hwnd, name, Some(HANDLE(count as *mut core::ffi::c_void))) };
    }

    fn has(hwnd: HWND, name: &HSTRING) -> bool {
        // SAFETY: the name lives through the call.
        !unsafe { GetPropW(hwnd, name) }.is_invalid()
    }

    /// `instance`: that of the profile; `None` for a custom folder.
    pub fn mark(window: &Window, instance: Option<&str>) {
        let Some(hwnd) = handle_of(window) else { return };
        // SAFETY: a constant name.
        set(hwnd, &unsafe { MAIN_WINDOW.to_hstring() }, 1);
        if let Some(instance) = instance {
            set(hwnd, &HSTRING::from(instance), 1);
        }
    }

    struct Found {
        hwnd: HWND,
        pid: u32,
        /// Of a version that marks its windows.
        marked: bool,
    }

    fn main_windows() -> Vec<Found> {
        unsafe extern "system" fn collect(hwnd: HWND, all: LPARAM) -> BOOL {
            // SAFETY: `all` is the vector below, alive for the whole enumeration.
            unsafe { (*(all.0 as *mut Vec<HWND>)).push(hwnd) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: see `collect`.
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) };
        let text = |buffer: &[u16], len: i32| String::from_utf16_lossy(&buffer[..len.max(0) as usize]);
        // SAFETY: a constant name.
        let main = unsafe { MAIN_WINDOW.to_hstring() };
        let of_the_app = |hwnd: HWND| {
            let (mut class, mut title, mut pid) = ([0u16; 64], [0u16; 1024], 0);
            // SAFETY: the buffers live through the calls, which know their lengths.
            let (class_len, title_len) = unsafe { (GetClassNameW(hwnd, &mut class), GetWindowTextW(hwnd, &mut title)) };
            if text(&class, class_len) != WINDOW_CLASS {
                return None;
            }
            let marked = has(hwnd, &main);
            // SAFETY: `pid` lives through the call.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            (marked || has_title_of_the_app(&text(&title, title_len))).then_some(Found { hwnd, pid, marked })
        };
        all.into_iter().filter_map(of_the_app).collect()
    }

    /// The program file a process runs. `None` when Windows does not tell.
    pub fn exe_of(pid: u32) -> Option<String> {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        // SAFETY: the handle is closed below; the buffer lives through the call, which knows its length.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
            let _ = CloseHandle(process);
            named.ok()?;
        }
        Some(String::from_utf16_lossy(&path[..len as usize]))
    }

    pub fn profile_of_process(store: &ProfileStore, pid: u32) -> Option<String> {
        let window = main_windows().into_iter().find(|found| found.pid == pid)?;
        marked_profile(store, |name| has(window.hwnd, &HSTRING::from(name)))
    }

    /// The other windows of this very program file, by the names of their profiles: replacing the file concerns them.
    pub fn others_of_this_exe(store: &ProfileStore) -> Vec<String> {
        let own = std::env::current_exe().map(|exe| exe.to_string_lossy().to_lowercase()).unwrap_or_default();
        let same_exe = |pid: u32| exe_of(pid).is_none_or(|exe| exe.to_lowercase() == own);
        let others = main_windows().into_iter().filter(|found| found.pid != std::process::id() && same_exe(found.pid));
        others.map(|found| marked_profile(store, |name| has(found.hwnd, &HSTRING::from(name))).unwrap_or_else(|| "another window".into())).collect()
    }

    /// Restores the window of a profile if it is minimized and fronts it. Returns whether there is one.
    pub fn bring_to_front_of(instance: &str) -> bool {
        let name = HSTRING::from(instance);
        // The versions before profiles mark nothing and only ever have the default data.
        let older = |found: &Found| instance == FIRST_INSTANCE_NAME && !found.marked;
        let Some(found) = main_windows().into_iter().find(|found| has(found.hwnd, &name) || older(found)) else { return false };
        if crate::offscreen_capture_mode::enabled() {
            // SAFETY: a constant name.
            set(found.hwnd, &unsafe { ASKED_TO_FRONT.to_hstring() }, 1);
            return true;
        }
        // SAFETY: plain calls on a window that may be gone by now; then they fail.
        unsafe {
            let _ = ShowWindow(found.hwnd, if IsIconic(found.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(found.hwnd);
        }
        true
    }
}

#[cfg(not(windows))]
pub fn mark(_: &gpui_kit::Window, _: Option<&str>) {}

#[cfg(not(windows))]
pub fn exe_of(_: u32) -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn profile_of_process(_: &ProfileStore, _: u32) -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn others_of_this_exe(_: &ProfileStore) -> Vec<String> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn bring_to_front_of(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::has_title_of_the_app;

    #[test]
    fn titles_of_older_versions_are_recognised_and_others_are_not() {
        for title in ["DntRequest", "Get user · DntRequest", "Get user · Req Studio", "Req Studio"] {
            assert!(has_title_of_the_app(title), "{title}");
        }
        for title in ["main.rs - DntRequest", "", "DntRequest - Chrome"] {
            assert!(!has_title_of_the_app(title), "{title}");
        }
    }
}
