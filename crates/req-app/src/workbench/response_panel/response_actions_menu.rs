//! The "more" menu of a response: history, save as example, and copies of the sent request as cURL / a Markdown
//! snippet with secrets as `{{name}}`. Also the clipboard half of the response commands.

use super::super::response_state::ResponsePanel;
use crate::app_commands::CommandId;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::curl_command::to_curl;
use req_core::http_request_sender::ResolvedRequest;
use req_core::response_markdown_snippet::markdown_snippet;

#[derive(Clone, Copy)]
pub(crate) enum CopyAs {
    Body,
    Curl,
    Markdown,
}

impl ResponsePanel {
    pub(crate) fn copy_as(&mut self, what: CopyAs, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else { return ui_toast::show(Toast::info("Send the request first"), cx) };
        let (text, done) = match what {
            CopyAs::Body => match self.analyzed().filter(|b| !b.raw.is_empty()) {
                Some(body) => (body.raw.to_string(), "Body copied"),
                None => return ui_toast::show(Toast::info("The body is not text; use Save to file"), cx),
            },
            CopyAs::Curl => {
                // The record, not the Sent view: the app's own `accept-encoding` would make curl
                // print compressed bytes.
                let record = &shown.record;
                let request = ResolvedRequest {
                    method: record.method.clone(),
                    url: record.url.clone(),
                    headers: record.request_headers.clone(),
                    // Files and multipart fields stay what they are; the log text only describes them.
                    body: shown.echo.as_ref().map_or_else(|| record.request_body.clone().map(|b| b.into_bytes().into()), |echo| echo.masked_body().cloned()),
                    unresolved: Vec::new(),
                    settings: Default::default(),
                };
                match to_curl(&request) {
                    Ok(curl) => (curl, "cURL copied, secrets as {{name}}"),
                    Err(error) => return ui_toast::show(Toast::error(format!("{error:#}")), cx),
                }
            }
            CopyAs::Markdown => (markdown_snippet(&shown.record), "Markdown copied, secrets as {{name}}"),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        ui_toast::show(Toast::success(done), cx);
    }

    pub(super) fn open_actions_menu(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        let mut items = Vec::new();
        // Both belong to a saved request.
        if self.request_path(cx).is_some() {
            items.push(MenuItem::of(&panel, "History", |this, _, cx| this.open_history(cx)).icon("clock").shortcut(CommandId::ResponseHistory));
            items.push(MenuItem::of(&panel, "Examples", |this, _, cx| this.open_examples(cx)).icon("file-text"));
            items.push(MenuItem::of(&panel, "Save as example…", |this, window, cx| this.ask_example_name(window, cx)).icon("plus").shortcut(CommandId::SaveAsExample));
            items.push(MenuItem::Separator);
        }
        items.push(MenuItem::of(&panel, "Copy sent request as cURL", |this, _, cx| this.copy_as(CopyAs::Curl, cx)).icon("code").shortcut(CommandId::CopySentAsCurl));
        items.push(MenuItem::of(&panel, "Copy request and response as Markdown", |this, _, cx| this.copy_as(CopyAs::Markdown, cx)).icon("file-text").shortcut(CommandId::CopyAsMarkdown));
        open_menu(|this: &mut Self| &mut this.menu, self, MenuPlace::ending_at(position), items, window, cx);
    }
}
