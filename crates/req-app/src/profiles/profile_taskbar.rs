//! The taskbar button of a profile: an AppUserModelID of its own, and what Windows needs to start this profile again from
//! a pinned button. Default keeps the identity it always had, so pinned buttons of before stay valid.

#[cfg(windows)]
use req_core::error_log::note_error;
use req_core::profile_registry::ProfileKey;

/// `None` for Default.
pub fn app_id(key: &ProfileKey) -> Option<String> {
    match key {
        ProfileKey::Default => None,
        ProfileKey::Other(id) => Some(format!("DntRequest.Profile.{}", id.as_str())),
    }
}

/// Name on the button's menu. Never begins with `@`, which Windows would read as the place of a text.
fn shown_name(profile: &str) -> String {
    format!("{} ({profile})", crate::single_instance_guard::APP_TITLE)
}

/// For the whole process, before its first window.
#[cfg(windows)]
pub fn identify_process(key: &ProfileKey) {
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let Some(id) = app_id(key) else { return };
    // SAFETY: the text lives through the call.
    if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(&windows::core::HSTRING::from(id)) } {
        note_error("couldn't give the profile its own taskbar button", &error);
    }
}

/// For the main window; again when the profile was renamed.
#[cfg(windows)]
pub fn identify_window(window: &gpui_kit::Window, key: &ProfileKey, name: &str) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
    let Some(id) = app_id(key) else { return };
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else { return };
    let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
    // SAFETY: a live window of this thread.
    let written = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd) }.and_then(|store| write_properties(&store, &id, key, name));
    if let Err(error) = written {
        note_error("couldn't describe the profile to the taskbar", &error);
    }
}

#[cfg(windows)]
fn write_properties(store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, id: &str, key: &ProfileKey, name: &str) -> windows::core::Result<()> {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    let exe = std::env::current_exe().map(|exe| exe.display().to_string()).unwrap_or_default();
    let command = format!("\"{exe}\" --profile {}", key.as_str());
    // The id last: with it Windows reads the others.
    let values = [(PKEY_AppUserModel_RelaunchCommand, command), (PKEY_AppUserModel_RelaunchDisplayNameResource, shown_name(name)), (PKEY_AppUserModel_ID, id.to_string())];
    for (property, value) in values {
        // SAFETY: both live through the call, which copies the value.
        unsafe { store.SetValue(&property, &PROPVARIANT::from(value.as_str()))? };
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn identify_process(_: &ProfileKey) {}

#[cfg(not(windows))]
pub fn identify_window(_: &gpui_kit::Window, _: &ProfileKey, _: &str) {}

#[cfg(test)]
mod tests {
    use super::{app_id, shown_name};
    use req_core::profile_registry::{ProfileId, ProfileKey};

    #[test]
    fn each_profile_has_an_identity_and_default_the_one_of_before() {
        let other = |id: &str| ProfileKey::Other(ProfileId::parse(id).unwrap());
        assert_eq!(app_id(&ProfileKey::Default), None);
        assert_ne!(app_id(&other("abcdefabcdef")), app_id(&other("abcdefabcdeg")));
        assert_eq!(shown_name("@evil.dll,-1"), "DntRequest (@evil.dll,-1)");
    }
}
