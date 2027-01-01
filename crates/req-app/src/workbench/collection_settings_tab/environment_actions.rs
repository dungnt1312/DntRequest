//! What can be done with an environment: add, rename, duplicate, delete, mark it production and
//! make it the collection's default.

use super::super::settings_saved::SaveState;
use super::{CollectionSettingsView, SettingsEvent, report};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::capture_approvals::{change_environments, rename_environment_of_user};
use req_core::collection_settings::CollectionSettings;
use req_core::default_environment_choice::default_to_first_environment;
use req_core::environment_store::Environment;

/// The inline name box of "Add" (`rename` is `None`) or "Rename".
pub(super) struct NamePrompt {
    pub rename: Option<String>,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

impl CollectionSettingsView {
    pub(super) fn open_name_box(&mut self, rename: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let initial = rename.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("local, staging, production");
            state.set_value(initial, window, cx);
            state
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit_name_box(window, cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.prompt = Some(NamePrompt { rename, input, _sub: sub });
        self.confirm_delete = None;
        cx.notify();
    }

    pub(super) fn close_name_box(&mut self, cx: &mut Context<Self>) {
        self.prompt = None;
        cx.notify();
    }

    pub(super) fn submit_name_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &self.prompt else { return };
        let (from, typed) = (prompt.rename.clone(), prompt.input.read(cx).value().trim().to_string());
        self.save_and_refresh(window, cx);
        let done = match &from {
            Some(from) => rename_environment_of_user(&self.workspace, &self.collection, from, &typed),
            None => self.store().and_then(|store| {
                anyhow::ensure!(store.find(&typed)?.is_none(), "environment {typed} already exists");
                change_environments(&self.workspace, &self.collection, || {
                    store.save(&Environment { name: typed.clone(), ..Default::default() })?;
                    default_to_first_environment(&self.workspace, &self.collection, &typed)
                })
            }),
        };
        // The box is still open then, and no setting is lost: not a matter for the row of tabs.
        if report(done, cx).is_none() {
            return;
        }
        (self.prompt, self.save) = (None, self.save.clone().and(SaveState::Saved));
        if from.is_some() && from == self.default_environment {
            self.write_default(Some(typed.clone()), cx);
        }
        if let Some(from) = from.clone() {
            cx.emit(SettingsEvent::Renamed { from, to: typed.clone() });
        }
        self.reload_meta();
        match self.editor.as_mut().filter(|editor| from.as_ref() == Some(&editor.name)) {
            // Its rows stay: one of them may hold what could not be saved yet. From now on it goes to the new name.
            Some(editor) => {
                editor.name = typed;
                self.reload_cookies();
                self.refresh_preview();
                cx.notify();
            }
            None => self.edit(&typed, window, cx),
        }
        cx.emit(SettingsEvent::Changed);
    }

    pub(super) fn duplicate(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
        let copied = self.store().and_then(|store| {
            let mut environment = store.load(name)?;
            let mut number = 1;
            loop {
                let copy = if number == 1 { format!("{name} copy") } else { format!("{name} copy {number}") };
                if store.find(&copy)?.is_none() {
                    environment.name = copy.clone();
                    change_environments(&self.workspace, &self.collection, || {
                        store.save(&environment)?;
                        store.copy_commands(name, &copy)
                    })?;
                    return Ok(copy);
                }
                number += 1;
            }
        });
        if let Some(copy) = self.kept(copied, cx) {
            self.reload_meta();
            self.edit(&copy, window, cx);
            cx.emit(SettingsEvent::Changed);
        }
    }

    pub(super) fn delete_environment(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        let deleted = self.store().and_then(|store| change_environments(&self.workspace, &self.collection, || store.delete(name)));
        if self.kept(deleted, cx).is_none() {
            return cx.notify();
        }
        // With what was not saved in it.
        self.editor.take_if(|editor| editor.name == name);
        if self.default_environment.as_deref() == Some(name) {
            self.write_default(None, cx);
        }
        cx.emit(SettingsEvent::Deleted(name.to_string()));
        self.reload_meta();
        if self.editor.is_none()
            && let Some(next) = self.names.first().cloned()
        {
            self.edit(&next, window, cx);
        }
        self.refresh_preview();
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    /// False when it could not be saved (and the user was told).
    fn write_default(&mut self, name: Option<String>, cx: &mut Context<Self>) -> bool {
        let saved = CollectionSettings::update(&self.workspace, &self.collection, |settings| settings.default_environment = name.clone());
        if self.kept(saved, cx).is_none() {
            return false;
        }
        self.default_environment = name;
        true
    }

    pub(super) fn make_default(&mut self, name: String, cx: &mut Context<Self>) {
        if self.write_default(Some(name.clone()), cx) {
            cx.emit(SettingsEvent::DefaultChosen(name));
        }
        cx.notify();
    }

    pub(super) fn set_production(&mut self, production: bool, cx: &mut Context<Self>) {
        let Some(name) = self.editor.as_ref().map(|e| e.name.clone()) else { return };
        let policy = self.policies.get(&name).copied().unwrap_or_default().1;
        let saved = self.trusted().and_then(|mut trusted| trusted.set_environment_policy(&name, production, policy));
        if self.kept(saved, cx).is_some() {
            self.policies.insert(name, (production, policy));
            cx.emit(SettingsEvent::Changed);
        }
        cx.notify();
    }
}
