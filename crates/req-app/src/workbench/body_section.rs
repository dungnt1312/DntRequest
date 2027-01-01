//! The Body section: None / JSON / Text / XML / Form / Multipart / Binary / GraphQL, the editor with variable marks, JSON
//! validation and "Format".

use super::request_choice_row::Choice;
use super::request_tab::{BodyKind, RAW_TYPES, RequestTab};
use super::{TableKind, Workbench};
use crate::app_commands::{CommandId, with_shortcut};
use crate::design_tokens::{control, radius, space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::input::Editor;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::json_body_text::{check_json, format_json};

pub(super) fn is_json_body(tab: &RequestTab) -> bool {
    tab.body_kind == BodyKind::Raw && tab.content_type.contains("json")
}

impl Workbench {
    /// Shift+Alt+F and the button: indents a JSON body; variables and key order stay.
    pub(crate) fn format_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().filter(|t| is_json_body(t)) else {
            return ui_toast::show(Toast::info("Only a JSON body can be formatted"), cx);
        };
        let body = tab.body.clone();
        match format_json(&body.read(cx).value()) {
            // `replace_all` keeps the undo history of the editor.
            Ok(pretty) => body.update(cx, |body, cx| body.replace_all(pretty, window, cx)),
            Err(p) => ui_toast::show(Toast::error(format!("Not valid JSON at line {}, column {}: {}", p.line, p.column, p.message)), cx),
        }
    }

    fn set_body_kind(&mut self, id: u64, kind: BodyKind, raw: Option<(&'static str, &'static str)>, window: &mut Window, cx: &mut Context<Self>) {
        self.push_undo(id, cx);
        if let Some(tab) = self.tab_mut(id) {
            tab.body_kind = kind;
            if kind == BodyKind::Graphql && tab.method == "GET" {
                tab.method = "POST".into();
            }
            if let Some((content_type, language)) = raw {
                tab.content_type = content_type.to_string();
                tab.body.update(cx, |body, cx| body.set_highlighter(language, cx));
            }
        }
        self.on_tab_edited(id, window, cx);
    }

    pub(super) fn render_body_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let id = tab.id;
        let choice = |label: &'static str, active: bool, kind: BodyKind, raw: Option<(&'static str, &'static str)>| Choice::new(label, active, move |this, window, cx| this.set_body_kind(id, kind, raw, window, cx));
        let mut modes = vec![choice("None", tab.body_kind == BodyKind::None, BodyKind::None, None)];
        for (label, content_type, language) in RAW_TYPES {
            let active = tab.body_kind == BodyKind::Raw && tab.content_type == content_type;
            modes.push(choice(label, active, BodyKind::Raw, Some((content_type, language))));
        }
        for (label, kind) in [("Form", BodyKind::Form), ("Multipart", BodyKind::Multipart), ("Binary", BodyKind::Binary), ("GraphQL", BodyKind::Graphql)] {
            modes.push(choice(label, tab.body_kind == kind, kind, None));
        }
        // Room for "Format" is kept with every kind, so that the row looks the same.
        let modes = self.render_choices("body-mode", modes, control::SM + f32::from(space::MD), cx);
        let format = is_json_body(tab)
            .then(|| toolbar_button("body-format", "sparkles", with_shortcut("Format body", CommandId::FormatBody), ButtonSize::Sm, cx).on_click(cx.listener(|this, _, window, cx| this.format_body(window, cx))));
        let problem = is_json_body(tab).then(|| check_json(&tab.body.read(cx).value()).err()).flatten();
        let content = match tab.body_kind {
            BodyKind::Multipart => self.render_multipart_table(tab, cx).into_any_element(),
            BodyKind::Binary => self.render_binary_body(tab, cx).into_any_element(),
            BodyKind::None => div().text_color(tk.text_tertiary).child("This request sends no body.").into_any_element(),
            BodyKind::Raw => {
                let body = tab.body.clone();
                div()
                    .id("body-editor")
                    .flex_1()
                    .min_h(px(60.))
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(if problem.is_some() { tk.danger } else { tk.border })
                    .overflow_hidden()
                    .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| this.hover_body(&body, event.position, window, cx)))
                    .child(Editor::new(&tab.body).h_full().appearance(false))
                    .into_any_element()
            }
            BodyKind::Graphql => self.render_graphql_body(tab, cx).into_any_element(),
            BodyKind::Form => self.render_kv_table(id, TableKind::Form, &tab.form, cx).into_any_element(),
        };
        v_flex()
            .when(matches!(tab.body_kind, BodyKind::Raw | BodyKind::Graphql), |d| d.size_full())
            .gap(space::MD)
            .child(h_flex().flex_none().gap(space::MD).justify_between().child(modes).children(format))
            .child(content)
            .children(problem.map(|p| div().flex_none().text_size(px(text_size::caption())).text_color(tk.danger).child(format!("Line {}, column {}: {}", p.line, p.column, p.message))))
    }
}
