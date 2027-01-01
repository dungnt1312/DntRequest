//! The Auth section: kind toggle and its fields.

use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_text_field;
use super::Workbench;
use super::request_choice_row::Choice;
use super::request_tab::{AuthKind, RequestTab};
use crate::design_tokens::{FORM_LABEL_W, space, text_size, tokens};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::request_model::AuthConfig;

impl Workbench {
    fn auth_field(&self, label: &'static str, input: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        h_flex()
            .gap(space::MD)
            .items_center()
            .child(div().flex_none().w(px(FORM_LABEL_W)).text_color(tk.text_secondary).child(label))
            .child(div().flex_1().min_w_0().max_w(px(560.)).child(ui_text_field(self.var_input(input, cx), ButtonSize::Md, cx)))
    }

    pub(super) fn render_auth_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let id = tab.id;
        let kinds = [(AuthKind::Inherit, "Inherit from parent"), (AuthKind::None, "None"), (AuthKind::Bearer, "Bearer token"), (AuthKind::Basic, "Basic"), (AuthKind::ApiKey, "API key"), (AuthKind::Oauth2, "OAuth 2.0")];
        let kinds = kinds.map(|(kind, label)| {
            Choice::new(label, tab.auth_kind == kind, move |this, window, cx| {
                this.push_undo(id, cx);
                if let Some(tab) = this.tab_mut(id) {
                    tab.auth_kind = kind;
                }
                this.on_tab_edited(id, window, cx);
            })
        });
        let kinds = Vec::from(kinds);
        let fields = match tab.auth_kind {
            AuthKind::Inherit => {
                let inherited = self.vars.inherited.auth.as_ref().is_some_and(|auth| auth.value == AuthConfig::Oauth2);
                self.render_inherited_auth(tab, cx).gap(space::MD).children(inherited.then(|| self.render_oauth(cx)))
            }
            AuthKind::Oauth2 => self.render_oauth(cx),
            AuthKind::None => v_flex().child(div().text_color(tokens(cx).text_tertiary).child("This request has no authentication.")),
            AuthKind::Bearer => v_flex().child(self.auth_field("Token", &tab.token, cx)),
            AuthKind::Basic => v_flex().gap(space::MD).child(self.auth_field("Username", &tab.username, cx)).child(self.auth_field("Password", &tab.password, cx)),
            AuthKind::ApiKey => v_flex().gap(space::MD).child(self.auth_field("Name", &tab.api_key, cx)).child(self.auth_field("Value", &tab.api_value, cx)).child(
                Checkbox::new("auth-api-in-query").label("Send in the query string instead of a header").text_size(px(text_size::body())).checked(tab.api_in_query).on_click(cx.listener(move |this, checked: &bool, window, cx| {
                    this.push_undo(id, cx);
                    if let Some(tab) = this.tab_mut(id) {
                        tab.api_in_query = *checked;
                    }
                    this.on_tab_edited(id, window, cx);
                })),
            ),
        };
        v_flex().gap(space::LG).child(h_flex().child(self.render_choices("auth-kind", kinds, 0., cx))).child(fields)
    }
}
