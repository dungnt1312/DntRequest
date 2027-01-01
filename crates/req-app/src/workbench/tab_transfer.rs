//! A request tab goes to another panel of the same project. Its inputs and its response panel belong to the workbench
//! that made them, so it is taken apart in one and built again in the other; undo, find bar and scroll position start
//! anew. Its response goes along only when it was sent with what the new panel uses: there it would be taken, copied and
//! saved for one of that environment.

use super::Workbench;
use super::request_tab::{ResponseState, Section};
use super::response_panel::{HooksOfSend, StreamPane};
use super::response_state::Arrived;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::SplitAxis;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;
use req_core::request_captures::Capture;
use req_core::request_model::RequestDoc;
use std::time::Duration;

/// What the menu of a tab offers.
#[derive(Clone, Copy, Debug)]
pub(crate) enum TabMove {
    /// Into a new panel beside this one, or below it.
    Split(SplitAxis),
    Panel(EditorPanelId),
}

pub(crate) struct MovedTab {
    path: Option<ItemPath>,
    /// What the inputs hold.
    doc: RequestDoc,
    saved: RequestDoc,
    changed_on_disk: bool,
    preview: bool,
    section: Section,
    /// Unconfirmed captures stay unconfirmed.
    waiting: Vec<Capture>,
    /// What its hooks were typed over.
    hook_start: HookTexts,
    response: CarriedResponse,
}

struct CarriedResponse {
    state: ResponseState,
    arrived: Option<Arrived>,
    stream: Option<StreamPane>,
    /// Of a send without an answer.
    hooks: HooksOfSend,
    unresolved: Vec<String>,
    sent_from: Option<String>,
    sent_environment: Option<String>,
}

/// (collection, environment) of the send, and what the new panel uses for the request.
fn keeps_response(sent: (Option<&str>, Option<&str>), here: (Option<&str>, Option<&str>)) -> bool {
    sent == here
}

fn cleared_text(sent: (Option<&str>, Option<&str>), here: (Option<&str>, Option<&str>), in_history: bool) -> String {
    let name = |environment: Option<&str>| environment.unwrap_or("no environment").to_string();
    if sent.0 != here.0 {
        return "Response cleared: it was not sent from this collection.".into();
    }
    let place = if in_history { " It is in the history." } else { "" };
    format!("Response cleared: it was sent with {}, this panel uses {}.{place}", name(sent.1), name(here.1))
}

impl Workbench {
    /// Why this tab has to stay for now.
    pub(crate) fn may_move(&self, id: u64) -> Result<(), SharedString> {
        match self.tab(id) {
            Some(tab) if matches!(tab.response, ResponseState::Sending) => Err("Wait for the response or cancel it first.".into()),
            Some(_) => Ok(()),
            None => Err("This tab is closed.".into()),
        }
    }

    /// Out of this panel. The caller puts it into another one, then saves the drafts of both.
    pub(crate) fn take_tab(&mut self, id: u64, cx: &mut Context<Self>) -> Result<MovedTab, SharedString> {
        self.may_move(id)?;
        let index = self.tabs.iter().position(|tab| tab.id == id).ok_or("This tab is closed.")?;
        let tab = self.remove_tab(index);
        self.state_changed(cx);
        let doc = tab.to_doc(cx);
        let hook_start = tab.hook_pane.read(cx).start().clone();
        let hooks = tab.response_panel.read(cx).hooks.read(cx).of_send();
        let (arrived, stream) = tab.response_panel.update(cx, |panel, _| (panel.shown.take(), panel.stream.take()));
        let response = CarriedResponse { state: tab.response, arrived, stream, hooks, unresolved: tab.unresolved, sent_from: tab.sent_from, sent_environment: tab.sent_environment };
        Ok(MovedTab { path: tab.path, doc, saved: tab.saved, changed_on_disk: tab.changed_on_disk, preview: tab.preview, section: tab.section, waiting: tab.waiting, hook_start, response })
    }

    /// At `index` of the strip, or at its end, in front and with the keyboard.
    pub(crate) fn put_tab(&mut self, moved: MovedTab, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut tab = self.build_tab(moved.path, moved.doc, window, cx);
        tab.saved = moved.saved;
        tab.dirty = tab.to_doc(cx) != tab.saved;
        tab.changed_on_disk = moved.changed_on_disk;
        // One preview tab per panel.
        tab.preview = moved.preview && !self.tabs.iter().any(|tab| tab.preview);
        tab.section = moved.section;
        tab.waiting = moved.waiting;
        self.find_waiting_captures(&mut tab);
        tab.hook_pane.update(cx, |pane, cx| pane.go_on_from(moved.hook_start, cx));

        let CarriedResponse { state, arrived, stream, hooks, unresolved, sent_from, sent_environment } = moved.response;
        let collection = tab.collection();
        let environment = collection.as_deref().and_then(|collection| self.selected_environment(collection));
        let (sent, here) = ((sent_from.as_deref(), sent_environment.as_deref()), (collection.as_deref(), environment.as_deref()));
        if keeps_response(sent, here) {
            (tab.response, tab.unresolved, tab.sent_from, tab.sent_environment) = (state, unresolved, sent_from, sent_environment);
            let panel = tab.response_panel.clone();
            // Deferred: the panel reads the workbench, which is being updated here.
            window.defer(cx, move |window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.stream = stream;
                    panel.show_hooks(hooks, cx);
                    if let Some(arrived) = arrived {
                        panel.show(arrived, window, cx);
                    }
                })
            });
        } else if !matches!(state, ResponseState::Empty) {
            let text = cleared_text(sent, here, matches!(state, ResponseState::Done));
            ui_toast::show(Toast::info(text).lasting(Duration::from_secs(8)), cx);
        }
        window.focus(&self.focus, cx);
        self.push_tab(tab, index, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{cleared_text, keeps_response};

    #[test]
    fn a_response_stays_only_with_its_collection_and_environment() {
        let (dev, staging, none) = ((Some("shop"), Some("dev")), (Some("shop"), Some("staging")), (Some("shop"), None));
        assert!(keeps_response(dev, dev) && keeps_response(none, none));
        assert!(!keeps_response(dev, staging));
        assert!(!keeps_response(none, dev) && !keeps_response(dev, none), "none is not any");
        assert!(!keeps_response(dev, (Some("bank"), Some("dev"))), "the same name in another collection");
        // A draft has neither, whatever the panel uses.
        assert!(keeps_response((None, None), (None, None)));
        assert!(!keeps_response((None, None), none), "sent as a draft, saved since");
    }

    #[test]
    fn the_user_is_told_why_it_is_gone() {
        let shop = |environment| (Some("shop"), environment);
        assert_eq!(cleared_text(shop(Some("dev")), shop(Some("staging")), true), "Response cleared: it was sent with dev, this panel uses staging. It is in the history.");
        assert_eq!(cleared_text(shop(None), shop(Some("dev")), false), "Response cleared: it was sent with no environment, this panel uses dev.");
        assert_eq!(cleared_text((None, None), shop(None), true), "Response cleared: it was not sent from this collection.");
    }
}
