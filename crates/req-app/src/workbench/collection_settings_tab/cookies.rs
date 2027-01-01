//! "Cookies": what servers set for the chosen environment. Names and domains are listed; a value is read only when the
//! user asks for it and dropped with the next change. In the view of an agent there is nothing to ask for.

use super::super::settings_page::{Col, caption, cell, mono, table_head, table_line};
use super::{CollectionSettingsView, report};
use crate::design_tokens::{control, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::app_paths::now_ms;
use req_core::cookie_jar_store::{CookieInfo, CookieJarStore};

const NAME: Col = Col::Share(26.);
const SENT_TO: Col = Col::Share(40.);
const EXPIRES: Col = Col::Share(18.);
const TOOLS: Col = Col::Fixed(2. * control::SM);

#[derive(Default)]
pub(super) struct CookieList {
    /// Whose they are. Two environments can have the same names and domains with other values.
    environment: Option<String>,
    cookies: Vec<CookieInfo>,
    /// Index and value of the one shown in clear.
    pub revealed: Option<(usize, SharedString)>,
}

fn lifetime(cookie: &CookieInfo) -> String {
    let Some(at) = cookie.expires_ms else { return "No expiry".into() };
    let minutes = at.saturating_sub(now_ms()) / 60_000;
    match minutes {
        0..=119 => format!("{minutes} min left"),
        120..=2879 => format!("{} h left", minutes / 60),
        _ => format!("{} days left", minutes / 1440),
    }
}

impl CollectionSettingsView {
    fn cookie_environment(&self) -> Option<String> {
        self.editor.as_ref().map(|e| e.name.clone())
    }

    fn cookie_store(&self) -> anyhow::Result<CookieJarStore> {
        CookieJarStore::open(&self.workspace, &self.collection)
    }

    /// A broken cookie file is already reported by the trusted store.
    pub(super) fn reload_cookies(&mut self) {
        let environment = self.cookie_environment();
        let cookies = self.cookie_store().and_then(|store| store.list(environment.as_deref())).unwrap_or_default();
        if environment != self.cookies.environment || cookies != self.cookies.cookies {
            self.cookies = CookieList { environment, cookies, revealed: None };
        }
    }

    fn change_cookies(&mut self, change: impl FnOnce(&CookieJarStore, Option<&str>) -> anyhow::Result<()>, cx: &mut Context<Self>) {
        let environment = self.cookie_environment();
        report(self.cookie_store().and_then(|store| change(&store, environment.as_deref())), cx);
        self.reload_cookies();
        cx.notify();
    }

    fn reveal_cookie(&mut self, index: usize, cx: &mut Context<Self>) {
        let shown = self.cookies.revealed.take().is_some_and(|(at, _)| at == index);
        if let Some(cookie) = self.cookies.cookies.get(index).filter(|_| !shown) {
            let value = self.cookie_store().and_then(|store| store.reveal(self.cookie_environment().as_deref(), cookie));
            self.cookies.revealed = report(value, cx).flatten().map(|value| (index, value.into()));
        }
        cx.notify();
    }

    fn render_cookie(&self, index: usize, cookie: &CookieInfo, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let value = self.cookies.revealed.as_ref().filter(|(at, _)| *at == index && !self.as_agent).map(|(_, value)| value.clone());
        let place = format!("{}{}{}{}", if cookie.subdomains { "*." } else { "" }, cookie.domain, cookie.path, if cookie.secure { ", https only" } else { "" });
        let (glyph, text) = if value.is_some() { ("eye-off", "Hide the value") } else { ("eye", "Show the value") };
        let tools = (!self.as_agent).then(|| {
            h_flex()
                .child(toolbar_button(("cookie-reveal", index), glyph, text, ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, _, cx| this.reveal_cookie(index, cx))))
                .child(toolbar_button(("cookie-delete", index), "close", "Delete the cookie", ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(cookie) = this.cookies.cookies.get(index).cloned() {
                        this.change_cookies(move |store, environment| store.delete(environment, &cookie), cx);
                    }
                })))
        });
        let line = h_flex()
            .w_full()
            .gap(space::LG)
            .items_center()
            .child(mono(cell(NAME), cx).truncate().child(cookie.name.clone()))
            .child(mono(cell(SENT_TO), cx).truncate().child(place))
            .child(cell(EXPIRES).truncate().text_color(tk.text_secondary).child(lifetime(cookie)))
            .child(cell(TOOLS).children(tools));
        table_line(cx).child(v_flex().flex_1().min_w_0().child(line).children(value.map(|value| mono(div(), cx).pb(space::SM).text_color(tk.text_secondary).child(value))))
    }

    pub(super) fn render_cookies(&self, cx: &mut Context<Self>) -> Div {
        let muted = tokens(cx).text_secondary;
        let note = match self.cookie_environment() {
            Some(name) => format!("Sent automatically with {name}. Agents see names and domains only."),
            None => "Sent automatically without an environment.".to_string(),
        };
        let block = v_flex().w_full().gap(space::MD).child(caption(note, muted));
        if self.cookies.cookies.is_empty() {
            return block.child(caption("No cookies yet.", muted));
        }
        let rows: Vec<_> = self.cookies.cookies.iter().enumerate().map(|(index, cookie)| self.render_cookie(index, cookie, cx)).collect();
        let clear = (!self.as_agent).then(|| {
            let clear = ui_button("cookies-clear", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Clear all").on_click(cx.listener(|this, _, _, cx| this.change_cookies(|store, environment| store.clear(environment, None).map(drop), cx)));
            h_flex().justify_end().child(clear)
        });
        block.child(v_flex().w_full().child(table_head(vec![("NAME".into(), NAME), ("SENT TO".into(), SENT_TO), ("EXPIRES".into(), EXPIRES), ("".into(), TOOLS)], cx)).children(rows)).children(clear)
    }
}
