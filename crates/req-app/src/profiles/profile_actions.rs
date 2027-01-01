//! What the chip, its menu, the dialogs and Settings > Profiles ask for, carried out by the root view.

use super::profile_delete_dialog::ProfileDeleteDialog;
use super::profile_dialog::ProfileDialog;
use super::profile_shortcut::{desktop_folder, write_shortcut};
use super::{identify_main_window, profile_start, profiles_state};
use crate::app_root::AppRoot;
use crate::settings_view::SettingsSection;
use crate::ui::ui_context_menu::OpenMenu;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::data_root::{location_warning, synced_folders};
use req_core::profile_registry::ProfileKey;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum ProfileRequest {
    /// In a window of its own, or to the front.
    Open(ProfileKey),
    /// The same, and this window closes.
    Switch(ProfileKey),
    New,
    Edit(ProfileKey),
    Delete(ProfileKey),
    Shortcut(ProfileKey),
    /// Settings > Profiles.
    Manage,
}

/// How a dialog about a profile ended.
pub enum DialogEnd {
    Cancelled,
    Created(ProfileKey),
    Changed,
    /// The text says what became of it.
    Deleted(SharedString),
}

/// What `AppRoot` keeps for the profiles.
#[derive(Default)]
pub struct ProfileUi {
    pub menu: OpenMenu,
    dialog: Option<(AnyView, Subscription)>,
    /// Opened when this window has agreed to close.
    switch_to: Option<ProfileKey>,
    /// The name the taskbar was told.
    known_as: SharedString,
}

impl AppRoot {
    pub(crate) fn on_profile_request(&mut self, request: &ProfileRequest, window: &mut Window, cx: &mut Context<Self>) {
        match request {
            ProfileRequest::Open(key) => self.open_profile(key, cx),
            ProfileRequest::Switch(key) => {
                self.profiles.switch_to = Some(key.clone());
                crate::send_question_queue::entity(cx).update(cx, |prompts, cx| prompts.deny_all(cx));
                if self.may_quit(None, window, cx) {
                    self.finish_quit(cx);
                }
            }
            ProfileRequest::New => self.open_profile_dialog(None, window, cx),
            ProfileRequest::Edit(key) => self.open_profile_dialog(Some(key.clone()), window, cx),
            ProfileRequest::Delete(key) => {
                let dialog = cx.new(|cx| ProfileDeleteDialog::new(key.clone(), window, cx));
                self.show_profile_dialog(dialog, window, cx);
            }
            ProfileRequest::Shortcut(key) => self.create_profile_shortcut(key, cx),
            ProfileRequest::Manage => self.open_settings(SettingsSection::Profiles, window, cx),
        }
    }

    fn open_profile(&mut self, key: &ProfileKey, cx: &mut Context<Self>) {
        if let Err(error) = profile_start::open_profile(&profiles_state::get(cx).store, key) {
            ui_toast::show(Toast::error(format!("{error:#}")), cx);
        }
    }

    /// The window has agreed to close (`may_quit`). With a profile to switch to, that one is started first; if it
    /// cannot be, this window stays.
    pub(crate) fn finish_quit(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.profiles.switch_to.take()
            && let Err(error) = profile_start::open_profile(&profiles_state::get(cx).store, &key)
        {
            return ui_toast::show(Toast::error(format!("{error:#}")), cx);
        }
        cx.quit();
    }

    /// The window is closed by its button: a switch that was given up before must not happen now.
    pub(crate) fn forget_profile_switch(&mut self) {
        self.profiles.switch_to = None;
    }

    fn open_profile_dialog(&mut self, edited: Option<ProfileKey>, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| ProfileDialog::new(edited, window, cx));
        self.show_profile_dialog(dialog, window, cx);
    }

    /// Also those of Settings > Storage > "Secrets backup", which stand in the same place.
    pub(crate) fn show_profile_dialog<V: Render + EventEmitter<DialogEnd>>(&mut self, dialog: Entity<V>, window: &mut Window, cx: &mut Context<Self>) {
        let ended = cx.subscribe_in(&dialog, window, |root, _, end: &DialogEnd, window, cx| {
            root.close_profile_dialog(window, cx);
            profiles_state::refresh(cx);
            match end {
                DialogEnd::Created(key) => root.open_profile(key, cx),
                DialogEnd::Deleted(text) => ui_toast::show(Toast::info(text.clone()), cx),
                DialogEnd::Cancelled | DialogEnd::Changed => {}
            }
            root.settings.update(cx, |settings, cx| settings.measure_profiles(cx));
        });
        self.profiles.dialog = Some((dialog.into(), ended));
        cx.notify();
    }

    pub(crate) fn has_profile_dialog(&self) -> bool {
        self.profiles.dialog.is_some()
    }

    pub(crate) fn close_profile_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.dialog.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// With its scrim, over Settings.
    pub(crate) fn render_profile_dialog(&self) -> Option<AnyView> {
        self.profiles.dialog.as_ref().map(|(dialog, _)| dialog.clone())
    }

    fn create_profile_shortcut(&mut self, key: &ProfileKey, cx: &mut Context<Self>) {
        let profiles = profiles_state::get(cx);
        let slug = profiles.slug_of(key);
        let made = desktop_folder().and_then(|folder| write_shortcut(&folder, &std::env::current_exe()?, key, &slug));
        let toast = match made {
            Ok(file) => Toast::success(format!("Shortcut created: {}", file.file_name().unwrap_or_default().to_string_lossy())),
            Err(error) => Toast::error(format!("Couldn't create the shortcut: {error:#}")),
        };
        ui_toast::show(toast, cx);
    }

    /// Once at start: what the user should know about this data folder.
    pub(crate) fn greet_profile(cx: &mut Context<Self>) {
        let profiles = profiles_state::get(cx);
        let dir = profiles.root().dir.clone();
        let place = profiles.own.is_none().then(|| location_warning(&dir, &synced_folders())).flatten();
        for text in place.map(String::from).into_iter().chain(profiles.listing.problem.clone()) {
            ui_toast::show(Toast::info(text).lasting(Duration::from_secs(30)), cx);
        }
        let unreadable = cx.background_spawn(async move { req_core::vault_readability::has_unreadable_secrets(&dir) });
        cx.spawn(async move |_, cx| {
            if unreadable.await {
                cx.update(|cx| ui_toast::show(Toast::error("Secrets of this profile cannot be read here. They were saved by another Windows user or on another computer; restore a backup in Settings > Storage, or type them again in the collection settings."), cx));
            }
        })
        .detach();
    }

    /// Another window may have renamed this profile.
    pub(crate) fn follow_profile_name(&mut self, window: &Window, cx: &App) {
        let profiles = profiles_state::get(cx);
        let Some(name) = profiles.own.as_ref().map(|key| profiles.name_of(key)) else { return };
        if name != self.profiles.known_as {
            self.profiles.known_as = name;
            identify_main_window(window, cx);
        }
    }
}
