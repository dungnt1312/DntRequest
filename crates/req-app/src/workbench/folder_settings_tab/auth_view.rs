//! "Auth" of a folder: what requests set to "Inherit from parent" are sent with.

use super::super::inherited_view::auth_name;
use super::super::request_tab::AuthKind;
use super::super::settings_page::{caption, section};
use super::FolderSettingsView;
use super::view::variable_cell;
use crate::design_tokens::{FORM_LABEL_W, space, text_size, tokens};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

fn labelled(label: &'static str, input: &Entity<InputState>, cx: &mut App) -> Div {
    h_flex().gap(space::XL).items_center().child(div().flex_none().w(px(FORM_LABEL_W)).child(label)).child(div().flex_1().min_w_0().child(variable_cell(input, cx)))
}

impl FolderSettingsView {
    pub(super) fn render_auth(&self, cx: &mut Context<Self>) -> Div {
        let i = &self.inputs;
        let muted = tokens(cx).text_secondary;
        // Nothing is above a collection.
        let first = if self.is_collection() { None } else { Some((AuthKind::Inherit, "Inherit from parent")) };
        let kinds = first.into_iter().chain([(AuthKind::None, "None"), (AuthKind::Bearer, "Bearer"), (AuthKind::Basic, "Basic"), (AuthKind::ApiKey, "API key"), (AuthKind::Oauth2, "OAuth 2.0")]);
        let buttons: Vec<_> = kinds
            .map(|(kind, label)| {
                let active = i.auth == kind || (self.is_collection() && kind == AuthKind::None && i.auth == AuthKind::Inherit);
                segment(SharedString::from(format!("folder-auth-{kind:?}")), label, active, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.inputs.auth = kind;
                    this.save_now(cx);
                    cx.notify();
                }))
            })
            .collect();
        let fields = match i.auth {
            AuthKind::Inherit if self.is_collection() => None,
            AuthKind::Inherit => Some(v_flex().child(match &self.inherited.auth {
                Some(auth) => caption(format!("{} from folder {}", auth_name(&auth.value), auth.folder), muted),
                None => caption("No parent folder sets authentication.", muted),
            })),
            AuthKind::None => None,
            AuthKind::Bearer => Some(v_flex().child(labelled("Token", &i.token, cx))),
            AuthKind::Basic => Some(v_flex().gap(space::MD).child(labelled("Username", &i.username, cx)).child(labelled("Password", &i.password, cx))),
            AuthKind::Oauth2 => Some(v_flex().child(caption("Each environment has its own token. Set it up in the Auth section of any request in here.", muted))),
            AuthKind::ApiKey => Some(v_flex().gap(space::MD).child(labelled("Name", &i.api_key, cx)).child(labelled("Value", &i.api_value, cx)).child(
                Checkbox::new("folder-auth-in-query").label("Send in the query string instead of a header").text_size(px(text_size::body())).checked(i.in_query).on_click(cx.listener(|this, on: &bool, _, cx| {
                    this.inputs.in_query = *on;
                    this.save_now(cx);
                    cx.notify();
                })),
            )),
        };
        section("Auth", "For requests set to \"Inherit from parent\". Write a secret as {{name}} and keep its value in an environment.", cx).child(wrapping_segments(buttons, cx)).children(fields)
    }
}