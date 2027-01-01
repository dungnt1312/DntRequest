//! The one line above the response: status chip, time, size, HTTP version and the actions on the whole response:
//! copy, save and AI as icons, the rest in a menu (`response_actions_menu`).

use crate::design_tokens::{icon, space, tokens};
use super::super::response_state::ResponsePanel;
use super::response_actions_menu::CopyAs;
use super::{fmt_size, note};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::app_commands::{CommandId, with_shortcut};
use crate::ui::ui_button::{ButtonSize, button_icon};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::{more_button, tip, toolbar_button};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::name_match::same_name;

/// Narrower than this, warnings are one icon with a tooltip.
const WARNINGS_MIN_W: f32 = 536.;

pub(super) fn status_tone(status: u16) -> Tone {
    match status {
        200..=299 => Tone::Success,
        300..=399 => Tone::Info,
        400..=499 => Tone::Warning,
        _ => Tone::Danger,
    }
}

/// Says so when the panel has moved on to another environment since the send.
fn sent_with(sent: Option<&str>, now: Option<&str>) -> Option<String> {
    let same = match (sent, now) {
        (Some(sent), Some(now)) => same_name(sent, now),
        (sent, now) => sent.is_none() && now.is_none(),
    };
    (!same).then(|| sent.map_or_else(|| "Sent without environment".to_string(), |sent| format!("Sent with {sent}")))
}

impl ResponsePanel {
    fn sent_with_another_environment(&self, cx: &Context<Self>) -> Option<String> {
        let record = &self.shown.as_ref()?.record;
        let workbench = self.workbench.upgrade()?;
        let now = workbench.read(cx).shown_environment_of(record.collection.as_deref()?)?;
        sent_with(record.environment.as_deref(), now)
    }

    fn save_to_file(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.shown.as_ref().map(|s| s.data.clone()) else { return };
        let picked = cx.prompt_for_new_path(&req_core::app_paths::default_workspace_dir(), Some("response.bin"));
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(path))) = picked.await {
                let target = path.clone();
                let result = cx.background_spawn(async move { data.save_to(&target) }).await;
                cx.update(|cx| match result {
                    Ok(()) => ui_toast::show(Toast::success(format!("Saved {}", path.display())), cx),
                    Err(err) => ui_toast::show(Toast::error(format!("Couldn't save: {err}")), cx),
                });
            }
        })
        .detach();
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let Some(shown) = &self.shown else { return div() };
        let data = &shown.data;
        let size = match data.wire_bytes {
            Some(wire) => format!("{} ({} compressed)", fmt_size(data.body_len()), fmt_size(wire)),
            None => fmt_size(data.body_len()),
        };
        let mut facts = format!("{} ms · {size} · {}", data.elapsed_ms, data.http_version);
        if !data.redirects.is_empty() {
            facts.push_str(&format!(" · {} redirect(s)", data.redirects.len()));
        }
        if data.stream.is_some() {
            facts = format!("{} ms · {} · {}", data.elapsed_ms, self.stream_facts().unwrap_or_default(), data.http_version);
        }
        if let Some(charset) = self.analyzed().and_then(|body| body.charset.clone()) {
            facts.push_str(&format!(" · decoded from {charset}"));
        }
        h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(ui_badge(format!("{} {}", data.status, data.status_text), status_tone(data.status), cx))
            .children(self.render_warnings(data.tls_unverified, cx))
            .child(note(facts.clone(), cx).id("response-facts").flex_1().min_w_0().truncate().tooltip(tip(facts)))
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::XS)
                    .child(toolbar_button("response-copy", "copy", with_shortcut("Copy response body", CommandId::CopyResponseBody), ButtonSize::Sm, cx).on_click(cx.listener(|this, _, _, cx| this.copy_as(CopyAs::Body, cx))))
                    .child(toolbar_button("response-save", "download", "Save to file", ButtonSize::Sm, cx).on_click(cx.listener(|this, _, _, cx| this.save_to_file(cx))))
                    .child(toolbar_button("response-example", "file-text", with_shortcut("Save as example", CommandId::SaveAsExample), ButtonSize::Sm, cx).on_click(cx.listener(|this, _, window, cx| this.ask_example_name(window, cx))))
                    .child(self.render_ask_ai(data.status, cx))
                    .child(more_button("response-more", self.menu.is_some(), ButtonSize::Sm, cx).on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.open_actions_menu(event.position(), window, cx)))),
            )
    }

    /// Certificate checks that were off, another environment than the one shown now.
    fn render_warnings(&self, tls_unverified: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        const TLS: &str = "Certificate checks are off for this request (Settings section)";
        let environment = self.sent_with_another_environment(cx);
        if self.width < WARNINGS_MIN_W {
            let texts: Vec<_> = tls_unverified.then(|| format!("TLS not verified. {TLS}")).into_iter().chain(environment).collect();
            let warning = |text: String| div().id("response-warnings").flex_none().text_color(tokens(cx).warning).child(button_icon("alert-circle", icon::MD)).tooltip(tip(text));
            return (!texts.is_empty()).then(|| warning(texts.join(" · ")).into_any_element()).into_iter().collect();
        }
        let tls = tls_unverified.then(|| ui_badge("TLS not verified", Tone::Warning, cx).id("response-tls").tooltip(tip(TLS)).into_any_element());
        tls.into_iter().chain(environment.map(|text| ui_badge(text, Tone::Warning, cx).into_any_element())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::sent_with;

    #[test]
    fn another_environment_than_the_one_shown_is_named() {
        assert_eq!(sent_with(Some("dev"), Some("Dev")), None);
        assert_eq!(sent_with(None, None), None);
        assert_eq!(sent_with(Some("dev"), Some("production")).as_deref(), Some("Sent with dev"));
        assert_eq!(sent_with(Some("dev"), None).as_deref(), Some("Sent with dev"));
        assert_eq!(sent_with(None, Some("dev")).as_deref(), Some("Sent without environment"));
    }
}