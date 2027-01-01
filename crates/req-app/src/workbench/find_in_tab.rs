//! "Find in request / response" (Ctrl+F, F3): the code editor's own search bar (match count,
//! Enter / Shift+Enter, Esc) over the response body, or over the request body when that has the
//! keyboard. Added here: F3 / Shift+F3, the current match scrolls into view while typing, and Esc
//! gives the keyboard back to where it was.

use super::Workbench;
use super::request_tab::{BodyKind, RequestTab, ResponseState, Section};
use super::response_state::{BodyView, MetaTab};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::EditorState;
use gpui_kit::*;

/// The response's code view, when its text is in the editor.
fn response_editor(tab: &RequestTab, cx: &App) -> Option<Entity<EditorState>> {
    let panel = tab.response_panel.read(cx);
    let text = panel.analyzed().is_some_and(|body| !body.raw.is_empty());
    (matches!(tab.response, ResponseState::Done) && text && panel.rows.is_none() && panel.aside.is_none()).then(|| panel.editor.clone())
}

impl Workbench {
    /// Follows the search of one editor.
    pub(crate) fn watch_find(editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        let mut shown = String::new();
        cx.observe_in(editor, window, move |this, editor, window, cx| {
            let id = editor.entity_id();
            let session = editor.read(cx).search_session();
            let (active, query) = (session.is_active(), session.query.clone());
            if !active {
                shown.clear();
                // Only the editor whose search was opened from outside hands the keyboard back.
                if let Some((_, back)) = this.find_return.take_if(|(owner, _)| *owner == id) {
                    window.focus(&back, cx);
                }
            } else if query != shown {
                shown = query;
                // There and back: the current match is revealed and stays current.
                editor.update(cx, |editor, cx| {
                    editor.next_search_match(cx);
                    editor.previous_search_match(cx);
                });
            }
        })
    }

    pub(crate) fn find_in_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let Some(tab) = self.tab_mut(id) else { return };
        let panel = tab.response_panel.clone();
        let editor = if let Some(editor) = response_editor(tab, cx) {
            panel.update(cx, |panel, cx| {
                panel.meta = MetaTab::Body;
                if matches!(panel.view, BodyView::Tree | BodyView::Preview) {
                    panel.set_view(BodyView::Pretty, window, cx);
                }
                cx.notify();
            });
            editor
        } else if matches!(tab.response, ResponseState::Done) && panel.read(cx).rows.is_some() {
            // Too large for the editor's search: the filter box finds text there.
            return self.focus_response_filter(window, cx);
        } else if tab.section == Section::Body && tab.body_kind == BodyKind::Raw {
            tab.body.clone()
        } else {
            return ui_toast::show(Toast::info("Nothing to search yet: send the request, or show a raw body"), cx);
        };
        // Pressed again inside the find bar, the first place to return to is kept.
        if !editor.read(cx).search_session().is_active() {
            self.find_return = window.focused(cx).map(|back| (editor.entity_id(), back));
        }
        editor.update(cx, |editor, cx| editor.open_search(false, cx));
        cx.notify();
    }

    /// F3 / Shift+F3: the next match of the open search; opens one when there is none.
    pub(crate) fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let response = tab.response_panel.read(cx).editor.clone();
        let searching: Vec<_> = [&tab.body, &response].into_iter().filter(|e| e.read(cx).search_session().is_active()).cloned().collect();
        // With both open, the one holding the keyboard.
        let focused = searching.iter().find(|e| e.focus_handle(cx).contains_focused(window, cx));
        let Some(editor) = focused.or(searching.last()).cloned() else { return self.find_in_tab(window, cx) };
        editor.update(cx, |editor, cx| {
            if forward {
                editor.next_search_match(cx);
            } else {
                editor.previous_search_match(cx);
            }
        });
    }
}
