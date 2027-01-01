//! What the open request takes from its folders, shown where it matters: under "Inherit from
//! parent" in Auth and below the Headers table.

use super::Workbench;
use super::request_tab::RequestTab;
use super::settings_part::SettingsPart;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::request_model::AuthConfig;

pub(super) fn auth_name(auth: &AuthConfig) -> &'static str {
    match auth {
        AuthConfig::None => "No authentication",
        AuthConfig::Inherit => "Inherit from parent",
        AuthConfig::Bearer { .. } => "Bearer token",
        AuthConfig::Basic { .. } => "Basic",
        AuthConfig::ApiKey { .. } => "API key",
        AuthConfig::Oauth2 => "OAuth 2.0",
    }
}

impl Workbench {
    fn open_folder_button(&self, id: &'static str, folder: &str, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let folder = ItemPath::parse(folder).ok()?;
        Some(
            ui_button(id, ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                .child(button_icon("folder", icon::SM))
                .child(if folder.parent().is_none() { "Open collection settings" } else { "Open folder settings" })
                .on_click(cx.listener(move |this, _, window, cx| this.open_settings(&folder, Some(SettingsPart::Defaults), window, cx))),
        )
    }

    pub(super) fn render_inherited_auth(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let line = |text: String, color: Hsla| div().text_color(color).child(text);
        let Some(parent) = tab.path.as_ref().and_then(ItemPath::parent) else {
            return v_flex().child(line("Save the request into a collection to inherit its authentication. Until then none is sent.".into(), tk.text_tertiary));
        };
        if let Some(error) = &self.vars.inherit_error {
            return v_flex().child(line(error.clone(), tk.danger));
        }
        let (text, folder) = match &self.vars.inherited.auth {
            Some(auth) => (format!("{} from folder {}", auth_name(&auth.value), auth.folder), auth.folder.clone()),
            None => ("No parent folder sets authentication, so none is sent.".to_string(), parent.as_str().to_string()),
        };
        let color = if self.vars.inherited.auth.is_some() { tk.text } else { tk.text_tertiary };
        v_flex().gap(space::MD).child(line(text, color)).child(h_flex().children(self.open_folder_button("inherit-open", &folder, cx)))
    }

    /// Headers the folders add: those the request does not set itself.
    pub(super) fn render_inherited_headers(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Option<Div> {
        let tk = tokens(cx);
        let own = tab.headers.to_pairs(cx);
        let added: Vec<_> = self.vars.inherited.headers.iter().filter(|h| !own.iter().any(|o| o.enabled && o.key.trim().eq_ignore_ascii_case(h.value.key.trim()))).collect();
        (!added.is_empty()).then(|| {
            v_flex()
                .pt(space::LG)
                .gap(space::XS)
                .text_size(px(text_size::caption()))
                .text_color(tk.text_secondary)
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Also sent, from folders"))
                .children(added.into_iter().map(|h| {
                    h_flex()
                        .gap(space::MD)
                        .child(div().min_w_0().truncate().text_color(tk.text).child(format!("{}: {}", h.value.key, h.value.value)))
                        .child(div().flex_none().text_color(tk.text_tertiary).child(format!("from {}", h.folder)))
                }))
        })
    }
}
