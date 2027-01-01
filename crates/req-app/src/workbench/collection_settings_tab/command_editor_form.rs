//! How a command secret looks in the variables table: what stands in place of a value, and the form under the row.

use super::CollectionSettingsView;
use super::command_editor_fields::CommandEditor;
use super::variable_editor::Row;
use crate::design_tokens::{FORM_LABEL_W, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toolbar::{segment, segments, toolbar_button};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::environment_store::VariableSource;

const NOTE: &str = "It runs with your rights and your environment variables, and tools may read settings from the working folder. It is kept on this computer only; agents see that there is a command, not which one.";
/// For an interpreter with a script of the project.
const SCRIPT_NOTE: &str = "The script lies in the project. It is not run any more once it changed, but the files beside it, such as modules it loads, are not checked: a git pull can change those.";
/// Fields for a number or a few of them.
const SHORT_FIELD_W: f32 = 90.;

fn labelled(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .gap(space::MD)
        .items_center()
        .child(div().flex_none().w(px(FORM_LABEL_W)).text_color(tokens(cx).text_secondary).child(label))
        .child(div().flex_1().min_w_0().child(control))
}

fn text_input(input: &Entity<InputState>, cx: &App) -> Input {
    ui_text_field(Input::new(input), ButtonSize::Md, cx)
}

fn short_field(input: &Entity<InputState>, unit: &'static str, cx: &App) -> Div {
    let unit = div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(unit);
    h_flex().gap(space::MD).items_center().child(div().flex_none().w(px(SHORT_FIELD_W)).child(text_input(input, cx))).child(unit)
}

impl CollectionSettingsView {
    /// In place of the value field, with its colour; `None` = the variable has a value of its own. Only the program is
    /// named: its arguments may hold a password.
    pub(super) fn command_summary(&self, row: &Row, cx: &App) -> Option<(String, Hsla)> {
        let tk = tokens(cx);
        self.shows_command(row.id).then(|| row.program.as_ref().map_or_else(|| ("Not set yet".into(), tk.text_tertiary), |program| (format!("From {program}"), tk.text)))
    }

    pub(super) fn render_command_edit(&self, id: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        toolbar_button(("command-edit", id as usize), "settings", "Edit the command", ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, window, cx| this.open_command(id, window, cx)))
    }

    /// The file says that a command gives the value, as after a pull, and there is none here.
    pub(super) fn render_command_missing(&self, row: &Row, cx: &App) -> Option<Div> {
        let missing = row.source == VariableSource::Command && row.program.is_none();
        missing.then(|| div().text_size(px(text_size::caption())).text_color(tokens(cx).warning).child("Command not set on this computer. Requests that need it are not sent; the gear lets you set one."))
    }

    fn render_arguments(&self, command: &CommandEditor, cx: &mut Context<Self>) -> Div {
        let rows = command.arguments.iter().enumerate().map(|(at, input)| {
            let remove = toolbar_button(("argument-remove", at), "close", "Remove the argument", ButtonSize::Md, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.command.iter_mut().for_each(|command| drop(command.arguments.remove(at)));
                cx.notify();
            }));
            h_flex().gap(space::SM).child(div().flex_1().min_w_0().child(text_input(input, cx))).child(remove)
        });
        let rows: Vec<_> = rows.collect();
        let add = ui_button("argument-add", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("plus", icon::SM)).child("Add argument").on_click(cx.listener(|this, _, window, cx| this.add_argument(window, cx)));
        v_flex().gap(space::XS).children(rows).child(h_flex().child(add))
    }

    fn render_take(&self, command: &CommandEditor, cx: &mut Context<Self>) -> Div {
        let part = |label: &'static str, whole: bool, cx: &mut Context<Self>| {
            segment(label, label, command.whole_output == whole, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.command.iter_mut().for_each(|command| command.whole_output = whole);
                cx.notify();
            }))
        };
        let choice = segments(cx).child(part("Whole output, trimmed", true, cx)).child(part("JSONPath", false, cx));
        let path = (!command.whole_output).then(|| div().flex_1().min_w(px(SHORT_FIELD_W)).child(text_input(&command.json_path, cx)));
        h_flex().gap(space::MD).items_center().child(choice).children(path)
    }

    fn render_command_buttons(&self, command: &CommandEditor, is_set: bool, cx: &mut Context<Self>) -> Div {
        let (id, busy) = (command.row, command.busy.is_some());
        let button = |name: &'static str, label: &'static str, variant: ButtonVariant| ui_button(name, variant, ButtonSize::Md, false, busy, cx).child(label);
        let save = button("command-save", "Save command", ButtonVariant::Primary).on_click(cx.listener(|this, _, window, cx| this.save_pressed(window, cx)));
        let test = button("command-test", if busy { "Running…" } else { "Test" }, ButtonVariant::Secondary).on_click(cx.listener(|this, _, window, cx| this.test_pressed(window, cx)));
        let forget = button("command-forget", "Forget value", ButtonVariant::Secondary).on_click(cx.listener(|this, _, _, cx| this.forget_value(cx)));
        let stop = ui_button("command-stop", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Stop").on_click(cx.listener(|this, _, _, _| this.command.iter().for_each(CommandEditor::stop)));
        let close = ui_button("command-close", ButtonVariant::Ghost, ButtonSize::Md, false, false, cx).child("Close").on_click(cx.listener(move |this, _, _, cx| this.close_command(id, cx)));
        h_flex().flex_wrap().gap(space::MD).child(close).child(div().flex_1()).children(busy.then_some(stop)).children(is_set.then_some(forget)).child(test).child(save)
    }

    pub(super) fn render_command_form(&self, row: &Row, cx: &mut Context<Self>) -> Option<Div> {
        let command = self.command.as_ref().filter(|command| command.row == row.id)?;
        let tk = tokens(cx);
        let caption = |text: String, color: Hsla| div().text_size(px(text_size::caption())).text_color(color).child(text);
        let replaces = row.source == VariableSource::Value && !row.value.read(cx).value().is_empty();
        let notice = command.notice.as_ref().map(|notice| match notice {
            Ok(text) => div().id("command-notice").text_color(tk.success).child(text.clone()),
            // What the command said may be long.
            Err(text) => div().id("command-notice").max_h(px(140.)).overflow_y_scroll().text_color(tk.danger).child(text.clone()),
        });
        Some(
            v_flex()
                .gap(space::MD)
                .p(space::LG)
                .rounded(px(radius::MD))
                .border_1()
                .border_color(tk.border)
                .child(labelled("Program", text_input(&command.program, cx), cx))
                .children(command.runs(cx).map(|file| labelled("Runs", caption(file.to_string(), tk.text_secondary), cx)))
                .child(labelled("Arguments", self.render_arguments(command, cx), cx).items_start())
                .child(labelled("Working folder", text_input(&command.folder, cx), cx))
                .child(labelled("Take", self.render_take(command, cx), cx))
                .child(labelled("Keep for", short_field(&command.keep_minutes, "minutes, in memory", cx), cx))
                .child(labelled("Time limit", short_field(&command.time_limit, "seconds", cx), cx))
                .child(labelled("Refresh on", short_field(&command.refresh_on, "status: get a new value, at most every 30 s, and send again", cx), cx))
                .child(caption("After other statuses than 401 and 403 only GET, HEAD, OPTIONS and TRACE are sent again.".into(), tk.text_secondary))
                .when(command.interprets_project_file, |d| d.child(caption(SCRIPT_NOTE.into(), tk.warning)))
                .child(caption(NOTE.to_string(), tk.text_secondary))
                .when(replaces, |d| d.child(caption("Saving removes the value this variable has now.".into(), tk.warning)))
                .children(notice)
                .child(self.render_command_buttons(command, row.program.is_some(), cx)),
        )
    }
}