//! A cURL command pasted into the URL field fills the open request instead of standing there as
//! text. Only the paste itself is looked at, so typing never triggers it, and nothing is sent.

use super::Workbench;
use super::request_tab::{BodyKind, Section};
use super::tree_events::UNDO_STAYS;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::curl_paste::fill_from_curl;
use req_core::request_model::RequestDoc;

impl Workbench {
    /// `true` = the paste is dealt with. `false` = the text goes into the field as usual, also after
    /// a command that could not be read.
    pub(super) fn paste_into_url(&mut self, id: u64, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(tab), Some(text)) = (self.tab(id), item.text()) else { return false };
        let before = tab.to_doc(cx);
        let fill = match fill_from_curl(&before, &text) {
            None => return false,
            Some(Err(err)) => {
                ui_toast::show(Toast::info(format!("Couldn't read the cURL command: {err:#}")).lasting(UNDO_STAYS), cx);
                return false;
            }
            Some(Ok(fill)) => fill,
        };
        let (message, tls_off) = (fill.message(), fill.turns_tls_off());
        self.push_undo(id, cx);
        self.show_filled(id, fill.request, window, cx);
        if let Some(tab) = self.tab_mut(id).filter(|t| t.body_kind != BodyKind::None) {
            tab.section = Section::Body;
        }
        self.keep_tab(id, cx);
        let this = cx.entity().downgrade();
        let toast = if tls_off { Toast::info(message) } else { Toast::success(message) };
        let toast = toast.lasting(UNDO_STAYS).action("Undo", move |window, cx| {
            this.update(cx, |this, cx| this.undo_curl_paste(id, before, window, cx)).ok();
        });
        ui_toast::show(toast, cx);
        true
    }

    fn undo_curl_paste(&mut self, id: u64, before: RequestDoc, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab(id).is_none() {
            return ui_toast::show(Toast::info("That request tab is closed"), cx);
        }
        // Ctrl+Z brings back what this takes away, edits made since the paste included.
        self.push_undo(id, cx);
        self.show_filled(id, before, window, cx);
    }

    /// The inputs are built anew, so the keyboard moves to the new URL field.
    fn show_filled(&mut self, id: u64, doc: RequestDoc, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_tab_doc(id, doc, window, cx);
        if self.active == Some(id)
            && let Some(url) = self.tab(id).map(|t| t.url.clone())
        {
            url.update(cx, |url, cx| url.focus(window, cx));
        }
    }
}
