//! The type of a variable: Text (agents can read it), Secret, or Command (a secret a program prints). A change that shows
//! a value to agents or drops a command asks first; hiding a value happens at once.

use super::CollectionSettingsView;
use super::variable_editor::Row;
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_toolbar::{choice_field, tip};
use super::super::settings_page::TYPE_W;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::environment_store::VariableSource;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum VariableType {
    Text,
    Secret,
    Command,
}

/// What choosing another type does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Change {
    Nothing,
    /// Of a value that agents could read so far.
    Hide,
    /// "Agents will be able to read this value."
    AskToShow,
    /// The type changes when its command is saved.
    OpenForm,
    /// Its command is stored nowhere else. `true`: and then `AskToShow`.
    AskToDropCommand(bool),
    /// It has none on this computer.
    DropCommand(bool),
}

/// `from`: as it is saved. `has_command`: on this computer.
fn change(from: VariableType, to: VariableType, has_command: bool) -> Change {
    use VariableType::{Command, Secret, Text};
    match (from, to) {
        (_, Command) => Change::OpenForm,
        (Command, _) if has_command => Change::AskToDropCommand(to == Text),
        (Command, _) => Change::DropCommand(to == Text),
        (Text, Secret) => Change::Hide,
        (Secret, Text) => Change::AskToShow,
        (Text, Text) | (Secret, Secret) => Change::Nothing,
    }
}

impl VariableType {
    const ALL: [Self; 3] = [Self::Text, Self::Secret, Self::Command];

    fn look(self) -> (&'static str, &'static str) {
        match self {
            Self::Text => ("text", "Text"),
            Self::Secret => ("lock", "Secret"),
            Self::Command => ("terminal", "Command"),
        }
    }

    fn of(row: &Row) -> Self {
        match (row.source, row.secret) {
            (VariableSource::Command, _) => Self::Command,
            (_, true) => Self::Secret,
            _ => Self::Text,
        }
    }

    /// Where it cannot be changed.
    pub fn element(self, cx: &App) -> Div {
        let (glyph, label) = self.look();
        h_flex().gap(space::SM).items_center().text_color(tokens(cx).text_secondary).child(button_icon(glyph, icon::SM)).child(label)
    }
}

impl CollectionSettingsView {
    pub(super) fn choose_type(&mut self, id: u64, to: VariableType, window: &mut Window, cx: &mut Context<Self>) {
        if to != VariableType::Command {
            self.close_command(id, cx);
        }
        let Some(row) = self.row_mut(id) else { return };
        (row.confirm_visible, row.confirm_delete, row.confirm_value) = (false, false, None);
        match change(VariableType::of(row), to, row.program.is_some()) {
            Change::Nothing => {}
            Change::OpenForm => self.open_command(id, window, cx),
            Change::AskToShow => row.confirm_visible = true,
            Change::AskToDropCommand(show) => row.confirm_value = Some(show),
            Change::DropCommand(show) => self.remove_command(id, show, window, cx),
            Change::Hide => {
                (row.secret, row.revealed) = (true, false);
                let value = row.value.clone();
                value.update(cx, |state, cx| state.set_masked(true, window, cx));
                self.save_and_refresh(window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn render_type(&self, row: &Row, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = row.id;
        // Also while its first command is typed.
        let now = if self.shows_command(id) { VariableType::Command } else { VariableType::of(row) };
        let (glyph, label) = now.look();
        choice_field(("variable-type", id as usize), button_icon(glyph, icon::SM), label, TYPE_W, cx)
            .when(now == VariableType::Secret && self.menu.is_none(), |d| d.tooltip(tip("Encrypted for your Windows user, and never shown to AI agents")))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let view = cx.entity().downgrade();
                let items = VariableType::ALL.map(|kind| {
                    let (glyph, label) = kind.look();
                    MenuItem::of(&view, label, move |this: &mut Self, window, cx| this.choose_type(id, kind, window, cx)).icon(glyph).checked(kind == now)
                });
                open_menu(|this: &mut Self| &mut this.menu, this, event.position(), items.into(), window, cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::VariableType::{Command, Secret, Text};
    use super::{Change, change};

    #[test]
    fn only_hiding_happens_without_a_question() {
        assert_eq!(change(Text, Secret, false), Change::Hide);
        assert_eq!(change(Secret, Text, false), Change::AskToShow);
        assert_eq!([change(Text, Text, false), change(Secret, Secret, false)], [Change::Nothing; 2]);
    }

    #[test]
    fn a_command_that_is_set_is_dropped_only_after_a_question() {
        assert_eq!([change(Command, Secret, true), change(Command, Text, true)], [Change::AskToDropCommand(false), Change::AskToDropCommand(true)]);
        assert_eq!([change(Command, Secret, false), change(Command, Text, false)], [Change::DropCommand(false), Change::DropCommand(true)]);
        assert_eq!([change(Text, Command, false), change(Secret, Command, false), change(Command, Command, true)], [Change::OpenForm; 3]);
    }
}
