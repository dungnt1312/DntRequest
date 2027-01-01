//! Saving what changed in the rows of an environment (a short pause after typing), and picking up what an agent or another
//! program wrote meanwhile.

use super::super::settings_saved::SaveState;
use super::variable_editor::Row;
use super::{CollectionSettingsView, SettingsEvent, report};
use gpui_kit::*;
use req_core::capture_approvals::change_environments;
use req_core::environment_store::Environment;
use std::time::Duration;

const TYPING_PAUSE: Duration = Duration::from_millis(500);

impl CollectionSettingsView {
    pub(super) fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            this.update_in(cx, |this, window, cx| this.save_and_refresh(window, cx)).ok();
        });
        if let Some(editor) = &mut self.editor {
            (editor.pending, editor.save) = (Some(task), SaveState::Waiting);
        }
        cx.notify();
    }

    /// Saves the rows if they differ from what was loaded. True when somebody else changed the file
    /// too, so the rows no longer show what is on disk.
    pub(crate) fn save_now(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &mut self.editor else { return false };
        editor.pending = None;
        let edited = editor.variables(cx);
        let (name, base) = (editor.name.clone(), editor.base.clone());
        let done = if editor.has_unnamed(cx) { SaveState::Waiting } else { SaveState::Saved };
        if edited == base {
            if editor.save != SaveState::Untouched {
                editor.save = done;
                cx.notify();
            }
            return false;
        }
        if editor.is_held_back(cx) {
            editor.save = SaveState::Waiting;
            cx.notify();
            return self.store().and_then(|store| store.load(&name)).is_ok_and(|disk| disk.variables != base);
        }
        let saved = self.store().and_then(|store| {
            let written = change_environments(&self.workspace, &self.collection, || store.save_edits(&name, &base, edited.clone()))?;
            Ok((written != edited, store.load(&name)?.variables))
        });
        let failed = SaveState::of(&saved);
        let saved = report(saved, cx);
        if let Some(editor) = &mut self.editor {
            editor.save = if saved.is_some() { done } else { failed };
        }
        cx.notify();
        let Some((merged, variables)) = saved else { return false };
        if let Some(editor) = &mut self.editor {
            // Until the merged rows are shown, these are what the next edit is made on.
            editor.base = if merged { edited } else { variables };
        }
        // Still said when other rows are shown.
        self.save = self.save.clone().and(SaveState::Saved);
        self.ignored = req_core::folder_settings::ignored_variables(&self.workspace, &self.collection).unwrap_or_default();
        self.refresh_preview();
        cx.emit(SettingsEvent::Changed);
        cx.notify();
        merged
    }

    pub(super) fn save_and_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.save_now(cx) {
            self.rebuild(window, cx);
        }
    }

    /// Reads the file again. The form of a command stays open under its variable, and what is not saved in its row.
    pub(super) fn rebuild(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let (name, open) = (editor.name.clone(), self.command.take());
        let key = |rows: &[Row], id: u64| rows.iter().find(|row| row.id == id).map(|row| row.key.read(cx).value().trim().to_string());
        let owner = open.as_ref().and_then(|command| key(&editor.rows, command.row));
        // Not saved here: the file may have newer values.
        self.put_away(cx);
        self.edit(&name, window, cx);
        let row = self.editor.as_ref().and_then(|editor| editor.rows.iter().find(|row| owner.as_ref().is_some_and(|owner| row.key.read(cx).value().trim() == owner)).map(|row| row.id));
        self.command = open.zip(row).map(|(mut command, row)| {
            command.row = row;
            command
        });
    }

    /// Something in the workspace changed: follow it without disturbing what is being typed.
    pub(crate) fn reload_if_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shared.update(cx, |shared, cx| shared.reload_if_changed(window, cx));
        self.reload_meta();
        self.reload_repository(cx);
        let current = self.editor.as_ref().map(|e| e.name.clone());
        match current {
            Some(name) if self.names.contains(&name) => {
                let disk = self.store().and_then(|s| s.load(&name)).ok().map(|env: Environment| env.variables);
                let editor = self.editor.as_ref();
                // While a save is pending, that save merges; rebuilding now would drop the typing.
                if editor.is_some_and(|e| e.pending.is_none() && disk.as_ref().is_some_and(|disk| *disk != e.base)) {
                    self.rebuild(window, cx);
                }
            }
            None if self.all => {}
            _ => {
                self.editor = None;
                if let Some(name) = self.names.first().cloned() {
                    self.edit(&name, window, cx);
                }
            }
        }
        self.refresh_preview();
        cx.notify();
    }
}
