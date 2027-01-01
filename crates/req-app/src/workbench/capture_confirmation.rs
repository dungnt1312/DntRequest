//! Captures of a request that somebody else wrote (an agent, a copied folder), or that are older than
//! this question: they do nothing until the user says yes here (`req_core::capture_approvals`). What
//! the user writes in a tab is the user's own, so only what came from the file can wait.

use super::Workbench;
use super::request_tab::{RequestTab, Section};
use super::rules_sections::CAPTURE_LINE_W;
use crate::design_tokens::{icon, radius, text_size, tokens};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::capture_approvals::{captures_let_through, confirm_captures, pending_captures, pending_destinations};
use req_core::item_path::ItemPath;
use req_core::request_captures::Capture;
use req_core::request_model::RequestDoc;
use req_core::workspace_store::Workspace;

/// When the vault cannot be asked, all of them wait.
fn pending(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Vec<Capture> {
    pending_captures(ws, path, doc).unwrap_or_else(|_| doc.captures.clone())
}

/// Every address the captures wait for; `None` when it is not known, and then no yes is taken.
fn destinations(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Option<Vec<String>> {
    pending_destinations(ws, path, doc).ok()
}

/// `waiting` after the file `saved` was looked at again. One that is no longer in the file still
/// waits: the tab, or its undo history, may hold it.
fn merged(waiting: &[Capture], saved: &RequestDoc, pending: Vec<Capture>) -> Vec<Capture> {
    let mut all: Vec<Capture> = waiting.iter().filter(|c| !saved.captures.contains(c)).cloned().collect();
    all.extend(pending);
    all
}

impl RequestTab {
    /// `rule` stores nothing until the user says yes.
    pub(super) fn holds_back(&self, rule: &Capture) -> bool {
        !self.captures_let_through && self.waiting.contains(rule)
    }
}

impl Workbench {
    pub(super) fn find_waiting_captures(&self, tab: &mut RequestTab) {
        if let (Some(ws), Some(path)) = (&self.workspace, &tab.path) {
            tab.waiting = merged(&tab.waiting, &tab.saved, pending(ws, path, &tab.saved));
            tab.waiting_for = destinations(ws, path, &tab.saved);
            tab.captures_let_through = captures_let_through(ws, path);
        }
    }

    pub(super) fn refresh_waiting_captures(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else { return };
        let mut tab = self.tabs.remove(index);
        self.find_waiting_captures(&mut tab);
        self.tabs.insert(index, tab);
    }

    /// Those of `doc`, an older content of the file.
    pub(super) fn add_waiting_captures(&mut self, id: u64, path: &ItemPath, doc: &RequestDoc) {
        let Some(found) = self.workspace.as_ref().map(|ws| pending(ws, path, doc)) else { return };
        if let Some(tab) = self.tab_mut(id) {
            let new: Vec<Capture> = found.into_iter().filter(|capture| !tab.waiting.contains(capture)).collect();
            tab.waiting.extend(new);
        }
    }

    /// After the user saved the tab: everything in it but what waits is the user's.
    pub(super) fn confirm_own_captures(&mut self, id: u64) -> anyhow::Result<()> {
        let (Some(ws), Some(tab)) = (&self.workspace, self.tab(id)) else { return Ok(()) };
        let Some(path) = &tab.path else { return Ok(()) };
        confirm_captures(ws, path, &tab.saved, &tab.waiting)
    }

    fn confirm_waiting_captures(&mut self, id: u64, cx: &mut Context<Self>) {
        // The yes is to the addresses on screen; they may have moved since they were drawn.
        let shown = self.tab(id).and_then(|tab| tab.waiting_for.clone());
        self.refresh_waiting_captures(id);
        let Some(tab) = self.tab_mut(id) else { return };
        if shown.is_none() || tab.waiting_for != shown {
            ui_toast::show(Toast::error("Where this request goes changed just now, so nothing was confirmed. Look at the address again."), cx);
            return cx.notify();
        }
        let waiting = std::mem::take(&mut tab.waiting);
        if let Err(err) = self.confirm_own_captures(id) {
            if let Some(tab) = self.tab_mut(id) {
                tab.waiting = waiting;
            }
            ui_toast::show(Toast::error(format!("Couldn't confirm: {err:#}")), cx);
        }
        cx.notify();
    }

    /// "Review" in Approvals: the request with its Captures section in front.
    pub(crate) fn review_captures(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request(path, false, window, cx);
        if self.active_tab().is_some_and(|tab| tab.path.as_ref() == Some(path)) {
            self.show_section(Section::Captures, window, cx);
        }
    }

    /// Above the rows while some of them wait.
    pub(super) fn render_waiting_captures(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Option<Div> {
        let rules = tab.capture_rules(cx);
        let names: Vec<String> = rules.iter().filter(|rule| tab.holds_back(rule)).map(|rule| rule.into.trim().to_string()).collect();
        if names.is_empty() {
            return None;
        }
        let tk = tokens(cx);
        let id = tab.id;
        // Beside a badge and a button the text would be a few words wide.
        let narrow = self.pane_widths().0 < CAPTURE_LINE_W;
        let text = format!(
            "Not written by you, from an older version, or the request or its address changed since you confirmed. Until you confirm, nothing is stored in {}. Check the address and the rows first: after a yes, every send replaces the secret with what the server answers.",
            names.join(", ")
        );
        let goes = match &tab.waiting_for {
            Some(places) if !places.is_empty() => format!("Goes to {}", places.join(" · ")),
            Some(_) => String::new(),
            None => "Where it goes is not known: the environments of the collection cannot be read.".to_string(),
        };
        Some(
            h_flex()
                .gap(px(10.))
                .items_center()
                .when(narrow, |d| d.flex_col().items_start())
                .p(px(8.))
                .mb(px(4.))
                .rounded(px(radius::MD))
                .bg(tk.fill_secondary)
                .child(ui_badge("Needs confirmation", Tone::Warning, cx))
                .child(
                    v_flex()
                        .min_w_0()
                        .when(!narrow, |d| d.flex_1())
                        .when(narrow, |d| d.w_full())
                        .text_size(px(text_size::caption()))
                        .text_color(tk.text_secondary)
                        .when(!goes.is_empty(), |d| d.child(div().font_weight(FontWeight::SEMIBOLD).text_color(tk.text).child(goes)))
                        .child(text),
                )
                .child(
                    ui_button("captures-confirm", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                        .flex_none()
                        .child(button_icon("check", icon::SM))
                        .child("Confirm captures")
                        .on_click(cx.listener(move |this, _, _, cx| this.confirm_waiting_captures(id, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::merged;
    use req_core::request_captures::Capture;
    use req_core::request_model::RequestDoc;

    #[test]
    fn a_capture_waits_until_the_file_that_holds_it_is_confirmed() {
        let capture = |into: &str| Capture { into: into.into(), ..Default::default() };
        let (gone, kept, new) = (capture("gone"), capture("kept"), capture("new"));
        let saved = RequestDoc { captures: vec![kept.clone(), new.clone()], ..Default::default() };
        let waiting = [gone.clone(), kept];
        assert_eq!(merged(&waiting, &saved, vec![new.clone()]), [gone.clone(), new], "one was confirmed elsewhere");
        assert_eq!(merged(&waiting, &saved, Vec::new()), [gone]);
    }
}
