//! The editable rows of one environment: loading them into inputs, adding and removing them.

use super::command_editor::programs;
use super::super::settings_saved::SaveState;
use super::{CollectionSettingsView, report};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::environment_store::{EnvVar, VariableSource};
use req_core::secret_mask::MIN_MASKED_SECRET;

pub(super) struct Row {
    /// Stable for element ids.
    pub id: u64,
    pub key: Entity<InputState>,
    pub value: Entity<InputState>,
    pub secret: bool,
    pub enabled: bool,
    pub source: VariableSource,
    /// What its command runs; `None` = it has none on this computer.
    pub program: Option<String>,
    pub revealed: bool,
    /// "Turn Secret off?" is showing under the row.
    pub confirm_visible: bool,
    /// "Delete this secret?" is showing under the row.
    pub confirm_delete: bool,
    /// "Delete its command?" is showing under the row; `true` = it is to become text then.
    pub confirm_value: Option<bool>,
    _subs: [Subscription; 2],
}

impl Row {
    /// Nothing was typed in it: the row at the end that waits for the next variable.
    pub fn is_empty(&self, cx: &App) -> bool {
        self.source == VariableSource::Value && self.key.read(cx).value().is_empty() && self.value.read(cx).value().is_empty()
    }
}

pub(super) struct Editor {
    pub name: String,
    pub rows: Vec<Row>,
    /// The variables as last loaded or saved: what the rows are compared with.
    pub base: Vec<EnvVar>,
    next_row: u64,
    /// Set while an edit waits to be saved.
    pub pending: Option<Task<()>>,
    /// Of these rows only: something else that was saved says nothing about them.
    pub save: SaveState,
}

impl Editor {
    /// Every row with something in it.
    pub fn typed(&self, cx: &App) -> Vec<EnvVar> {
        self.rows
            .iter()
            .map(|r| EnvVar { secret: r.secret, enabled: r.enabled, source: r.source, ..EnvVar::new(r.key.read(cx).value().trim(), r.value.read(cx).value().to_string()) })
            .filter(|v| !v.key.is_empty() || !v.value.is_empty())
            .collect()
    }

    /// Rows with a name, as they would be saved.
    pub fn variables(&self, cx: &App) -> Vec<EnvVar> {
        self.typed(cx).into_iter().filter(|v| !v.key.is_empty()).collect()
    }

    /// One of them cannot be saved, and the others wait with it. Its row says why.
    pub fn is_held_back(&self, cx: &App) -> bool {
        self.variables(cx).iter().any(|var| too_short(var) && !self.base.contains(var))
    }

    /// A value was typed that cannot be saved before it has a name.
    pub fn has_unnamed(&self, cx: &App) -> bool {
        self.rows.iter().any(|row| row.key.read(cx).value().trim().is_empty() && !row.value.read(cx).value().is_empty())
    }
}

/// Such a value could not be recognised in a response, so it cannot be a secret.
fn too_short(var: &EnvVar) -> bool {
    var.secret && !var.value.is_empty() && var.value.chars().count() < MIN_MASKED_SECRET
}

impl CollectionSettingsView {
    fn row(&mut self, var: &EnvVar, id: u64, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let mut make = |text: &str, placeholder: &'static str, masked: bool| {
            let text = text.to_string();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder).masked(masked);
                state.set_value(text, window, cx);
                state
            });
            let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.add_empty_row(window, cx);
                    this.schedule_save(window, cx);
                }
            });
            (input, sub)
        };
        let (key, key_sub) = make(&var.key, "New variable", false);
        let (value, value_sub) = make(&var.value, "Value", var.secret);
        Row { id, key, value, secret: var.secret, enabled: var.enabled, source: var.source, program: None, revealed: false, confirm_visible: false, confirm_delete: false, confirm_value: None, _subs: [key_sub, value_sub] }
    }

    /// Shows the rows of `name` (values masked again), saving the previous one first. What cannot be saved is put away.
    pub(super) fn edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
        self.put_away(cx);
        (self.command, self.adding, self.all) = (None, None, false);
        let loaded = self.store().and_then(|store| {
            let variables = store.load(name)?.variables;
            Ok((programs(&store, name, &variables), variables))
        });
        let Some((mut programs, variables)) = report(loaded, cx) else {
            return cx.notify();
        };
        let shown = self.take_unsaved(name, &variables, cx);
        let mut rows: Vec<Row> = shown.iter().enumerate().map(|(id, var)| self.row(var, id as u64, window, cx)).collect();
        rows.iter_mut().zip(&shown).for_each(|(row, var)| row.program = programs.remove(var.key.trim()));
        let next_row = rows.len() as u64;
        let save = if shown == variables { SaveState::Untouched } else { SaveState::Waiting };
        self.editor = Some(Editor { name: name.to_string(), rows, base: variables, next_row, pending: None, save });
        self.add_empty_row(window, cx);
        self.reload_meta();
        self.refresh_preview();
        cx.notify();
    }

    /// The row at the end where the next variable is typed. It is a secret until the user says otherwise.
    fn add_empty_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut().filter(|editor| editor.rows.last().is_none_or(|row| !row.is_empty(cx))) else { return };
        editor.next_row += 1;
        let id = editor.next_row;
        let row = self.row(&EnvVar::new("", ""), id, window, cx);
        if let Some(editor) = &mut self.editor {
            editor.rows.push(row);
        }
        self.adding = None;
        cx.notify();
    }

    /// "Add variable" of a narrow panel, which does not show that row by itself.
    pub(super) fn show_empty_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, key)) = self.editor.as_ref().and_then(|editor| editor.rows.last()).map(|row| (row.id, row.key.clone())) else { return };
        self.adding = Some(id);
        key.update(cx, |key, cx| key.focus(window, cx));
        cx.notify();
    }

    pub(super) fn row_mut(&mut self, id: u64) -> Option<&mut Row> {
        self.editor.as_mut()?.rows.iter_mut().find(|r| r.id == id)
    }

    /// The first press on a filled-in secret only asks: its value is stored nowhere else.
    pub(super) fn remove_row(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.row_mut(id)
            && row.secret
            && !row.confirm_delete
            && (row.program.is_some() || !row.value.read(cx).value().is_empty())
        {
            row.confirm_delete = true;
            return cx.notify();
        }
        if let Some(editor) = &mut self.editor {
            editor.rows.retain(|r| r.id != id);
        }
        self.add_empty_row(window, cx);
        self.save_and_refresh(window, cx);
    }
}
