//! How the OAuth 2 panel looks: the token's state, the fields and the buttons.

use crate::ui::ui_text_field::ui_text_field;
use super::OAuthPanel;
use crate::design_tokens::{FORM_LABEL_W, icon, space, text_size, tokens};
use crate::monitor_view::row_time;
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::app_paths::now_ms;
use req_core::oauth2_settings::{ACCESS_TOKEN, OAuthGrant};

impl OAuthPanel {
    fn render_state(&self, cx: &App) -> Div {
        let now = now_ms();
        let (tone, text) = match (self.has_token, self.expires_at_ms) {
            (false, _) => (Tone::Neutral, "No token yet".to_string()),
            (true, Some(at)) if at <= now => (Tone::Warning, "Token expired".to_string()),
            (true, Some(at)) => (Tone::Success, format!("Token valid until {}", row_time(at, now))),
            (true, None) => (Tone::Success, "Token stored".to_string()),
        };
        let note = format!("Environment {}. Requests send it as {{{{{ACCESS_TOKEN}}}}}, to allowed hosts only.", self.scope.environment);
        h_flex().gap(space::MD).child(ui_badge(text, tone, cx)).child(div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(note))
    }
}

impl Render for OAuthPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let field = |label: &'static str, input: &Entity<InputState>, cx: &App| {
            h_flex().gap(space::MD).items_center().child(div().flex_none().w(px(FORM_LABEL_W)).text_color(tk.text_secondary).child(label)).child(div().flex_1().min_w_0().max_w(px(560.)).child(ui_text_field(Input::new(input), ButtonSize::Md, cx)))
        };
        let by_browser = self.grant == OAuthGrant::AuthorizationCode;
        let grants = [(OAuthGrant::AuthorizationCode, "Sign in with the browser"), (OAuthGrant::ClientCredentials, "Client credentials")].map(|(grant, label)| {
            segment(SharedString::from(format!("oauth-grant-{grant:?}")), label, self.grant == grant, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.grant = grant;
                cx.notify();
            }))
        });
        let running = self.running.is_some();
        let button = |id: &'static str, label: &'static str, variant: ButtonVariant, enabled: bool, cx: &mut Context<Self>, run: fn(&mut Self, &mut Context<Self>)| ui_button(id, variant, ButtonSize::Md, false, !enabled, cx).child(label).when(enabled, |b| b.on_click(cx.listener(move |this, _, _, cx| run(this, cx))));
        let get = if running {
            h_flex()
                .gap(space::MD)
                .child(div().text_color(tk.text_secondary).child(if by_browser { "Waiting for the browser…" } else { "Asking for a token…" }))
                .child(ui_button("oauth-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("stop", icon::MD)).child("Cancel").on_click(cx.listener(|this, _, _, cx| this.cancel(cx))))
        } else {
            h_flex()
                .gap(space::MD)
                .child(button("oauth-get", if by_browser { "Sign in…" } else { "Get token" }, ButtonVariant::Primary, true, cx, Self::get_token))
                .child(button("oauth-refresh", "Refresh", ButtonVariant::Secondary, self.can_refresh, cx, Self::refresh))
                .child(button("oauth-forget", "Forget token", ButtonVariant::Secondary, self.has_token || self.can_refresh, cx, Self::forget))
                .child(button("oauth-save", "Save", ButtonVariant::Secondary, true, cx, |this, cx| {
                    this.save(cx);
                }))
        };
        let help = if by_browser {
            "Kept encrypted, outside the workspace. AI agents can use the token, never see it, and cannot sign in or change these fields. Register http://127.0.0.1/callback (any port) as the redirect address of the client."
        } else {
            "Kept encrypted, outside the workspace. AI agents can use the token, never see it, and cannot get one or change these fields."
        };
        v_flex()
            .gap(space::MD)
            .child(self.render_state(cx))
            .child(wrapping_segments(grants, cx))
            .when(by_browser, |d| d.child(field("Authorization URL", &self.authorization_url, cx)))
            .child(field("Token URL", &self.token_url, cx))
            .child(field("Client ID", &self.client_id, cx))
            .child(field("Client secret", &self.client_secret, cx))
            .child(field("Scopes", &self.scopes, cx))
            .children(self.error.clone().map(|error| ui_feedback(Tone::Danger, None, error, None, cx)))
            .child(get)
            .child(div().max_w(px(720.)).text_size(px(text_size::caption())).text_color(tk.text_tertiary).child(help))
    }
}
