//! The environments offered by the keyboard picker (Ctrl+E, "#" in quick open): the same list as
//! the menu of the context bar, i.e. those of the active tab's collection.

use super::settings_part::SettingsPart;
use super::Workbench;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;

impl Workbench {
    /// (names, the active one). Empty when the active tab has no collection.
    pub(crate) fn environment_choices(&mut self, cx: &mut Context<Self>) -> (Vec<String>, Option<String>) {
        self.refresh_environment(cx);
        (self.env_view.names.clone(), self.env_view.selected.clone())
    }

    pub(crate) fn choose_environment(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.env_menu_open = false;
        match self.active_collection() {
            Some(collection) => self.select_environment(&collection, name, cx),
            None => ui_toast::show(Toast::info("Open a request inside a collection to pick an environment."), cx),
        }
    }

    /// "Edit environments": those in the settings of the active tab's collection.
    pub(crate) fn open_environments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_collection() {
            Some(collection) => self.open_collection_settings(&collection, Some(SettingsPart::Environments), window, cx),
            None => ui_toast::show(Toast::info("Open a request inside a collection to edit its environments."), cx),
        }
    }
}
