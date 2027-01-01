//! The Settings section of a request: how it is sent. Everything here is saved with the request
//! only when it differs from the defaults.

use super::Workbench;
use super::request_tab::RequestTab;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use crate::ui::ui_toolbar::{segment, segments};
use gpui_kit::component::input::InputState;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::request_settings::{DEFAULT_MAX_REDIRECTS, HttpVersion, ProxySetting, RequestSettings};

const SETTINGS_W: f32 = 640.;
const GROUP_GAP: f32 = 28.;
const NUMBER_W: f32 = 110.;

fn number(input: &Entity<InputState>, cx: &App) -> Option<u32> {
    input.read(cx).value().trim().parse().ok()
}

impl RequestTab {
    /// The switches plus what is typed; a number that cannot be read counts as the default.
    pub fn sending_settings(&self, cx: &App) -> RequestSettings {
        let mut settings = self.settings.clone();
        settings.timeout_seconds = number(&self.timeout, cx).filter(|s| *s > 0);
        settings.max_redirects = number(&self.max_redirects, cx).unwrap_or(DEFAULT_MAX_REDIRECTS);
        if let ProxySetting::Url { url } = &mut settings.proxy {
            *url = self.proxy_url.read(cx).value().trim().to_string();
        }
        settings
    }
}

impl Workbench {
    fn edit_settings(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>, edit: impl FnOnce(&mut RequestSettings)) {
        self.push_undo(id, cx);
        if let Some(tab) = self.tab_mut(id) {
            edit(&mut tab.settings);
        }
        self.on_tab_edited(id, window, cx);
    }

    pub(super) fn render_settings_section(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let groups = [self.render_sending(tab, cx), self.render_connection(tab, cx), self.render_run_rules(tab, cx)];
        v_flex().w_full().max_w(px(SETTINGS_W)).pt(space::MD).pb(space::XL).gap(px(GROUP_GAP)).children(groups)
    }

    fn setting_switch(&self, id: u64, name: &'static str, on: bool, set: fn(&mut RequestSettings, bool), cx: &mut Context<Self>) -> Switch {
        Switch::new(name).checked(on).on_click(cx.listener(move |this, on: &bool, window, cx| {
            let on = *on;
            this.edit_settings(id, window, cx, |settings| set(settings, on))
        }))
    }

    /// A number; the border says that it cannot be read.
    fn setting_number(&self, input: &Entity<InputState>, unit: Option<&'static str>, cx: &mut Context<Self>) -> Div {
        let bad = !input.read(cx).value().trim().is_empty() && number(input, cx).is_none();
        let field = self.var_input(input, cx);
        let muted = tokens(cx).text_secondary;
        let field = match unit {
            Some(unit) => field.suffix(div().text_color(muted).child(unit)),
            None => field,
        };
        div().w(px(NUMBER_W)).child(ui_field_refused(ui_text_field(field, ButtonSize::Md, cx), bad, cx))
    }

    fn render_sending(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let (id, settings) = (tab.id, &tab.settings);
        let timeout = self.setting_number(&tab.timeout, Some("s"), cx);
        let redirects = self.setting_switch(id, "setting-redirects", settings.follow_redirects, |s, on| s.follow_redirects = on, cx);
        let limit = settings.follow_redirects.then(|| self.setting_number(&tab.max_redirects, None, cx));
        let cookies = self.setting_switch(id, "setting-cookies", settings.cookies, |s, on| s.cookies = on, cx);
        let encode = self.setting_switch(id, "setting-encode", settings.encode_url, |s, on| s.encode_url = on, cx);
        let stream = self.setting_switch(id, "setting-stream", settings.stream, |s, on| s.stream = on, cx);
        let as_typed = (!settings.encode_url).then(|| "They go into the URL as typed.".into());
        let rows = [
            Some(ui_setting_row("Timeout", Some("Empty: 120 s for you, 30 s for agents.".into()), timeout, cx)),
            Some(ui_setting_row("Follow redirects", None, redirects, cx)),
            limit.map(|limit| ui_setting_row("Redirect limit", None, limit, cx)),
            Some(ui_setting_row("Cookies", Some("Send and keep those of the selected environment.".into()), cookies, cx)),
            Some(ui_setting_row("Encode query parameters", as_typed, encode, cx)),
            Some(ui_setting_row("Stream the answer", Some("Show it line by line. Event streams always are.".into()), stream, cx)),
        ];
        ui_setting_group(Some("Sending"), rows.into_iter().flatten().map(IntoElement::into_any_element).collect(), cx)
    }

    fn render_connection(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let (id, settings) = (tab.id, &tab.settings);
        let choice = |name: String, label: &'static str, active: bool, set: fn(&mut RequestSettings), cx: &mut Context<Self>| {
            segment(SharedString::from(name), label, active, cx).on_click(cx.listener(move |this, _, window, cx| this.edit_settings(id, window, cx, set)))
        };
        let versions: [(&'static str, HttpVersion, fn(&mut RequestSettings)); 3] = [
            ("Automatic", HttpVersion::Auto, |s| s.http_version = HttpVersion::Auto),
            ("HTTP/1.1", HttpVersion::Http11, |s| s.http_version = HttpVersion::Http11),
            ("HTTP/2", HttpVersion::Http2, |s| s.http_version = HttpVersion::Http2),
        ];
        let versions = versions.map(|(label, version, set)| choice(format!("setting-version-{label}"), label, settings.http_version == version, set, cx));
        let by_url = matches!(settings.proxy, ProxySetting::Url { .. });
        let proxies = [
            choice("setting-proxy-system".into(), "System", settings.proxy == ProxySetting::System, |s| s.proxy = ProxySetting::System, cx),
            choice("setting-proxy-none".into(), "None", settings.proxy == ProxySetting::None, |s| s.proxy = ProxySetting::None, cx),
            choice("setting-proxy-url".into(), "Custom", by_url, |s| s.proxy = ProxySetting::Url { url: String::new() }, cx),
        ];
        let below = |text: &'static str, color: Hsla| div().w_full().text_size(px(text_size::caption())).text_color(color).child(text);
        let (muted, warning) = (tokens(cx).text_secondary, tokens(cx).warning);
        let tls = self.setting_switch(id, "setting-tls", settings.verify_tls, |s, on| s.verify_tls = on, cx);
        let risk = (!settings.verify_tls).then(|| below("Any certificate is accepted: somebody on the network could read this request.", warning));
        let address = by_url.then(|| {
            let field = ui_text_field(self.var_input(&tab.proxy_url, cx), ButtonSize::Md, cx);
            v_flex().w_full().gap(space::XS).child(field).child(below("Requests with secrets or cookies only pass a proxy that is one of the collection's allowed hosts.", muted))
        });
        let rows = [
            ui_setting_row("Verify TLS certificate", None, tls, cx).children(risk),
            ui_setting_row("HTTP version", None, segments(cx).children(versions), cx),
            ui_setting_row("Proxy", None, segments(cx).children(proxies), cx).children(address),
        ];
        ui_setting_group(Some("Connection"), rows.map(IntoElement::into_any_element).into(), cx)
    }
}
