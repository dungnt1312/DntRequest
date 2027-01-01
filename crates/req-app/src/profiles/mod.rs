//! Profiles: several data roots, each with a process and a window of its own. The rules (the list, names, deleting) are in
//! `req_core::profile_*`; here is what belongs to starting, to windows and to the screen.

pub(crate) mod mcp_port_holder;
pub(crate) mod profile_actions;
pub(crate) mod profile_chooser;
mod profile_delete_dialog;
mod profile_dialog;
pub(crate) mod profile_menu;
mod profile_shortcut;
pub(crate) mod profile_start;
pub(crate) mod profile_taskbar;
pub(crate) mod profile_windows;
pub(crate) mod profiles_state;

use gpui_kit::{App, Window};

/// Said wherever profiles are made or listed.
pub(crate) const NOT_A_BOUNDARY: &str = "Profiles keep your work apart. They are not a security boundary: all profiles of this Windows user are protected by the same Windows account.";

/// How other processes and the taskbar know the main window. Again when the profile was renamed.
pub(crate) fn identify_main_window(window: &Window, cx: &App) {
    let profiles = profiles_state::get(cx);
    let instance = profiles.own.as_ref().map(|key| profiles.store.dirs().instance_name(key));
    profile_windows::mark(window, instance.as_deref());
    if let Some(key) = &profiles.own {
        profile_taskbar::identify_window(window, key, &profiles.name_of(key));
    }
}
