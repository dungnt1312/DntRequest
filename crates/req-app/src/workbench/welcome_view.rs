//! What fills the workbench when no tab is open: first steps and the main shortcuts; in one of several panels only the
//! steps, and a way to close it.

use super::{PanelPlace, Workbench, WorkbenchEvent};
use crate::app_commands::{CommandId, command, shortcut};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::sample_collection::create_sample_collection;

const SHORTCUTS: [CommandId; 6] = [CommandId::NewRequest, CommandId::QuickOpen, CommandId::CommandPalette, CommandId::SendRequest, CommandId::ToggleLayout, CommandId::ShowShortcuts];

impl Workbench {
    fn create_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return ui_toast::show(Toast::error("The workspace folder isn't open"), cx) };
        match create_sample_collection(&ws) {
            Ok(path) => {
                self.reload_lists(cx);
                self.open_request(&path, true, window, cx);
            }
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't create the sample: {err:#}")), cx),
        }
    }

    pub(super) fn render_welcome(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let keys = SHORTCUTS.into_iter().filter_map(|id| {
            Some(
                h_flex()
                    .justify_between()
                    .gap(space::XXL)
                    .py(space::XS)
                    .child(div().text_color(tk.text_secondary).child(command(id).title))
                    .child(div().px(space::SM).rounded(px(radius::MD)).bg(tk.fill_secondary).text_size(px(text_size::caption())).child(shortcut(id)?)),
            )
        });
        let only = self.place == PanelPlace::Only;
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(space::LG)
            .p(space::XXL)
            .when(only, |d| d.child(div().text_size(px(text_size::title())).font_weight(FontWeight::SEMIBOLD).child("Welcome to DntRequest")))
            .child(div().text_color(tk.text_secondary).child("Pick a request in the tree, or start here."))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(space::MD)
                    .child(ui_button("empty-new", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("New request").on_click(cx.listener(|this, _, window, cx| this.open_draft(req_core::request_model::RequestDoc::new_inheriting(), window, cx))))
                    .child(ui_button("empty-import", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("import", icon::MD)).child("Import file or cURL").on_click(cx.listener(|this, _, window, cx| this.open_import(window, cx))))
                    .child(ui_button("empty-sample", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("folder", icon::MD)).child("Create sample collection").on_click(cx.listener(|this, _, window, cx| this.create_sample(window, cx))))
                    .when(!only, |d| d.child(ui_button("empty-close", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("close", icon::MD)).child("Close panel").on_click(cx.listener(|_, _, _, cx| cx.emit(WorkbenchEvent::ClosePanel))))),
            )
            .when(only, |d| d.child(v_flex().w(px(320.)).max_w_full().pt(space::MD).border_t_1().border_color(tk.border).children(keys)))
    }
}
