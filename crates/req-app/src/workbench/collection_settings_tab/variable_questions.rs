//! What stands under a variable: why it is not saved, the questions before something is shown or lost, and the form of its
//! command.

use super::super::settings_page::{caption, question};
use super::CollectionSettingsView;
use super::variable_editor::Row;
use crate::design_tokens::tokens;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use gpui_kit::*;
use req_core::secret_mask::MIN_MASKED_SECRET;

impl CollectionSettingsView {
    pub(super) fn render_below(&self, row: &Row, cx: &mut Context<Self>) -> Vec<Div> {
        let length = row.value.read(cx).value().chars().count();
        let short = (row.secret && length > 0 && length < MIN_MASKED_SECRET).then(|| {
            let text = format!("Not saved: too short to protect, minimum {MIN_MASKED_SECRET} characters. Use a longer value or the type Text.");
            caption(text, tokens(cx).warning)
        });
        let missing = self.render_command_missing(row, cx);
        let show = row.confirm_visible.then(|| self.render_show_question(row.id, cx));
        let delete = row.confirm_delete.then(|| self.render_delete_question(row, cx));
        let command = row.confirm_value.map(|then_show| self.render_command_question(row.id, then_show, cx));
        [short, missing, show, delete, command, self.render_command_form(row, cx)].into_iter().flatten().collect()
    }

    /// "Text" was chosen for a secret.
    fn render_show_question(&self, id: u64, cx: &mut Context<Self>) -> Div {
        let keep = ui_button(("variable-keep", id as usize), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Keep secret").on_click(cx.listener(move |this, _, _, cx| {
            this.row_mut(id).into_iter().for_each(|row| row.confirm_visible = false);
            cx.notify();
        }));
        let show = ui_button(("variable-unsecret", id as usize), ButtonVariant::Danger, ButtonSize::Sm, false, false, cx).child("Turn into text").on_click(cx.listener(move |this, _, window, cx| {
            if let Some(row) = this.row_mut(id) {
                (row.confirm_visible, row.secret) = (false, false);
                let value = row.value.clone();
                value.update(cx, |state, cx| state.set_masked(false, window, cx));
            }
            this.save_and_refresh(window, cx);
            cx.notify();
        }));
        question("Agents will be able to read this value.", vec![keep, show], cx)
    }

    fn render_delete_question(&self, row: &Row, cx: &mut Context<Self>) -> Div {
        let id = row.id;
        let name = row.key.read(cx).value().trim().to_string();
        let text = if row.program.is_some() { format!("Delete {name} and its command? Neither can be brought back.") } else { format!("Delete the secret {name}? Its value cannot be brought back.") };
        let keep = ui_button(("variable-delete-no", id as usize), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Keep").on_click(cx.listener(move |this, _, _, cx| {
            this.row_mut(id).into_iter().for_each(|row| row.confirm_delete = false);
            cx.notify();
        }));
        let delete = ui_button(("variable-delete-yes", id as usize), ButtonVariant::Danger, ButtonSize::Sm, false, false, cx).child("Delete secret").on_click(cx.listener(move |this, _, window, cx| this.remove_row(id, window, cx)));
        question(text, vec![keep, delete], cx)
    }

    /// Another type was chosen for a variable whose command is set. `then_show`: it is to become text, which is asked next.
    fn render_command_question(&self, id: u64, then_show: bool, cx: &mut Context<Self>) -> Div {
        let keep = ui_button(("command-keep", id as usize), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Keep").on_click(cx.listener(move |this, _, _, cx| {
            this.row_mut(id).into_iter().for_each(|row| row.confirm_value = None);
            cx.notify();
        }));
        let delete = ui_button(("command-delete", id as usize), ButtonVariant::Danger, ButtonSize::Sm, false, false, cx).child("Delete command").on_click(cx.listener(move |this, _, window, cx| this.remove_command(id, then_show, window, cx)));
        question("Its command is deleted from this computer, and the variable is empty until you type a value.", vec![keep, delete], cx)
    }
}
