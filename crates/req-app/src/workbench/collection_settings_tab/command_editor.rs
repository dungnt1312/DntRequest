//! The command of a variable: its fields, "Save command", "Test" and "Forget value". Pressing Save is the user's
//! approval, so nothing here is saved while typing, and no other file of the app changes a definition.

use super::command_editor_fields::{CommandEditor, field};
use super::variable_editor::Row;
use super::super::settings_saved::SaveState;
use super::{CollectionSettingsView, SettingsEvent, report};
use gpui_kit::*;
use req_core::capture_approvals::change_environments;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::command_secret::CommandSecret;
use req_core::environment_store::{EnvVar, VariableSource};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The name of the program of each variable that has a command on this computer; the arguments may hold a password.
pub(super) fn programs(store: &CollectionEnvironments, environment: &str, variables: &[EnvVar]) -> BTreeMap<String, String> {
    let file = |program: &str| Path::new(program).file_name().map_or_else(|| program.to_string(), |name| name.to_string_lossy().into_owned());
    let program = |var: &EnvVar| Some((var.key.trim().to_string(), file(&store.command_of(environment, &var.key).ok()??.program)));
    variables.iter().filter(|var| var.source == VariableSource::Command).filter_map(program).collect()
}

impl CollectionSettingsView {
    /// Also while the command of a variable is typed for the first time.
    pub(super) fn shows_command(&self, id: u64) -> bool {
        let is_command = |row: &Row| row.id == id && row.source == VariableSource::Command;
        self.command.as_ref().is_some_and(|command| command.row == id) || self.editor.as_ref().is_some_and(|editor| editor.rows.iter().any(is_command))
    }

    /// Environment and name of the row's variable.
    fn variable_of(&self, id: u64, cx: &App) -> Option<(String, String)> {
        let editor = self.editor.as_ref()?;
        let row = editor.rows.iter().find(|row| row.id == id)?;
        Some((editor.name.clone(), row.key.read(cx).value().trim().to_string()))
    }

    pub(super) fn open_command(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.command.as_ref().is_some_and(|command| command.row == id) {
            return;
        }
        let Some((environment, name)) = self.variable_of(id, cx) else { return };
        let Some(known) = report(self.store().and_then(|store| store.command_of(&environment, &name)), cx) else { return };
        self.command = Some(CommandEditor::new(id, known, window, cx));
        cx.notify();
    }

    pub(super) fn close_command(&mut self, id: u64, cx: &mut Context<Self>) {
        self.command.take_if(|command| command.row == id);
        cx.notify();
    }

    pub(super) fn add_argument(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = field("", "Argument", window, cx);
        input.update(cx, |state, cx| state.focus(window, cx));
        self.command.iter_mut().for_each(|command| command.arguments.push(input.clone()));
        cx.notify();
    }

    fn notice(&mut self, notice: Result<String, String>, cx: &mut Context<Self>) {
        if let Some(command) = &mut self.command {
            (command.notice, command.busy) = (Some(notice.map(Into::into).map_err(Into::into)), None);
        }
        cx.notify();
    }

    /// The typed command with where it belongs, and the flag that stops it. Tells the user when something is missing.
    fn start_command(&mut self, cx: &mut Context<Self>) -> Option<(u64, String, String, CommandSecret, Arc<AtomicBool>)> {
        let editor = self.command.as_ref().filter(|command| command.busy.is_none())?;
        let row = editor.row;
        let command = editor.command(cx);
        let (environment, name) = self.variable_of(row, cx)?;
        let command = match command {
            Ok(_) if name.is_empty() => Err("Give the variable a name first".to_string()),
            command => command.map_err(|error| format!("{error:#}")),
        };
        match command {
            Ok(command) => {
                let busy = Arc::new(AtomicBool::new(false));
                let editor = self.command.as_mut()?;
                (editor.busy, editor.notice) = (Some(busy.clone()), None);
                cx.notify();
                Some((row, environment, name, command, busy))
            }
            Err(error) => {
                self.notice(Err(error), cx);
                None
            }
        }
    }

    /// The search in PATH and the files it remembers may be on a slow drive.
    pub(super) fn save_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed in the table, the name included, comes first.
        if self.save_now(cx) {
            self.rebuild(window, cx);
        }
        let Some((_, environment, name, command, _)) = self.start_command(cx) else { return };
        let (workspace, collection) = (self.workspace.clone(), self.collection.clone());
        let saved_for = (environment.clone(), name.clone());
        let task = cx.background_spawn(async move {
            change_environments(&workspace, &collection, || CollectionEnvironments::open(&workspace, &collection)?.save_command(&environment, &name, command))
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = task.await;
            this.update_in(cx, |this, window, cx| {
                this.save = SaveState::of(&saved);
                if let Err(error) = saved {
                    return this.notice(Err(format!("Not saved: {error:#}")), cx);
                }
                cx.emit(SettingsEvent::Changed);
                if this.editor.as_ref().is_some_and(|editor| editor.name == saved_for.0) {
                    this.command = None;
                    this.editor.iter_mut().for_each(|editor| editor.forget(&saved_for.1, cx));
                    this.rebuild(window, cx);
                    let row = this.editor.as_ref().and_then(|editor| editor.rows.iter().find(|row| *row.key.read(cx).value() == *saved_for.1).map(|row| row.id));
                    if let Some(row) = row {
                        this.open_command(row, window, cx);
                        this.notice(Ok("Command saved".into()), cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Runs what is typed, saved or not. The value itself is never shown.
    pub(super) fn test_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, environment, name, command, cancel)) = self.start_command(cx) else { return };
        let (store, own, typed) = (self.store(), cancel.clone(), command.program.clone());
        let task = cx.background_spawn(async move { store?.test_command(&environment, &name, command, &cancel) });
        cx.spawn_in(window, async move |this, cx| {
            let tested = task.await;
            this.update(cx, |this, cx| {
                // Another editor may be open by now.
                if this.command.as_ref().and_then(|command| command.busy.as_ref()).is_some_and(|busy| Arc::ptr_eq(busy, &own)) {
                    if let (Ok(tested), Some(command)) = (&tested, &mut this.command) {
                        command.resolved = Some((typed, tested.program.clone()));
                        command.interprets_project_file = tested.interprets_project_file;
                    }
                    this.notice(tested.map(|tested| format!("Got a value of {} characters", tested.characters)).map_err(|error| format!("{error:#}")), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn forget_value(&mut self, cx: &mut Context<Self>) {
        let Some((environment, name)) = self.command.as_ref().and_then(|command| self.variable_of(command.row, cx)) else { return };
        let forgotten = self.store().and_then(|store| store.forget_command(&environment, &name));
        self.notice(forgotten.map(|()| "The next send runs the command again".to_string()).map_err(|error| format!("{error:#}")), cx);
    }

    /// The variable is an ordinary secret again, without a value. `then_show`: it is to be text, which is asked first.
    pub(super) fn remove_command(&mut self, id: u64, then_show: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((environment, name)) = self.variable_of(id, cx) else { return };
        if self.save_now(cx) {
            self.rebuild(window, cx);
        }
        let deleted = self.store().and_then(|store| change_environments(&self.workspace, &self.collection, || store.delete_command(&environment, &name)));
        let deleted = self.kept(deleted, cx).is_some();
        if deleted {
            self.editor.iter_mut().for_each(|editor| editor.forget(&name, cx));
            cx.emit(SettingsEvent::Changed);
        }
        self.rebuild(window, cx);
        if deleted && then_show {
            self.editor.iter_mut().flat_map(|editor| &mut editor.rows).filter(|row| row.key.read(cx).value().trim() == name).for_each(|row| row.confirm_visible = true);
        }
    }
}