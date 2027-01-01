//! One saved example, opened from the tree or from the list of examples.

use super::super::response_state::{Aside, ResponsePanel};
use super::body_pretty::{code_box, text_list};
use super::headers_tab::header_row;
use super::status_bar::status_tone;
use super::{fmt_size, mono, note};
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_badges::ui_badge;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::response_examples_store::{ResponseExample, read_example};
use req_core::response_text_lines::TextRows;
use std::sync::Arc;

impl ResponsePanel {
    pub(crate) fn show_example(&mut self, label: &str, cx: &mut Context<Self>) {
        let (Some(path), Some(workbench)) = (self.request_path(cx), self.workbench.upgrade()) else { return };
        let Some(workspace) = workbench.read(cx).workspace() else { return };
        match read_example(&workspace, &path, label) {
            Ok(example) => {
                let body = example.response.body.clone().unwrap_or_else(|| "(not a text body)".into());
                let pretty = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
                self.preview = Some(TextRows::new(Arc::from(pretty.unwrap_or(body)), 120));
                self.example_form = None;
                self.aside = Some(Aside::Example(Box::new(example)));
            }
            Err(error) => ui_toast::show(Toast::error(format!("{error:#}")), cx),
        }
        cx.notify();
    }

    pub(super) fn render_example(&self, example: &ResponseExample, cx: &mut Context<Self>) -> Div {
        let response = &example.response;
        let label = example.label.clone();
        // One that was imported or written by an agent was never timed.
        let time = if response.elapsed_ms > 0 { format!("{} ms · ", response.elapsed_ms) } else { String::new() };
        let cut = if response.truncated { " · body was cut" } else { "" };
        let title = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(
                ui_button("example-back", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                    .child(button_icon("arrow-left", icon::SM))
                    .child("Examples")
                    .on_click(cx.listener(|this, _, _, cx| this.open_examples(cx))),
            )
            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(example.label.clone()))
            .child(ui_badge(format!("{} {}", response.status, response.status_text).trim().to_string(), status_tone(response.status), cx))
            .child(note(format!("{time}{} · saved example, secrets masked{cut}", fmt_size(response.size_bytes)), cx).flex_1().min_w_0().truncate())
            .child(toolbar_button("example-delete", "trash", "Delete example", ButtonSize::Sm, cx).text_color(tokens(cx).danger).on_click(cx.listener(move |this, _, _, cx| this.remove_example(&label, cx))));
        let headers: Vec<_> = response.headers.iter().enumerate().map(|(i, (name, value))| header_row("example-header-copy", i, name, value, cx)).collect();
        let count = self.preview.as_ref().map_or(0, TextRows::len);
        let list = text_list("example-body", count, true, |this: &Self, i| this.preview.as_ref()?.row(i).map(|(n, t)| (n, t.to_string())), cx);
        v_flex()
            .size_full()
            .gap(space::SM)
            .child(title)
            .children((!example.note.is_empty()).then(|| div().id("example-note").flex_none().max_h(px(60.)).overflow_y_scroll().child(example.note.clone())))
            .child(note(format!("{} {}", example.request.method, example.request.url), cx))
            .child(v_flex().id("example-headers").flex_none().max_h(px(90.)).overflow_y_scroll().children(headers))
            .child(div().flex_1().min_h_0().child(mono(code_box(cx), cx).p(space::SM).child(list.flex_1().min_h_0())))
    }
}
