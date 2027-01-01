//! The response commands of the command table, applied to the active tab's response.

use super::Workbench;
use super::request_tab::ResponseState;
use super::response_state::{BodyView, MetaTab, ResponsePanel};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::response_body_analysis::BodyShape;

impl Workbench {
    /// Runs `run` on the active tab's response area. Deferred, because the panel reads the
    /// workbench, which is busy while a command is handled.
    pub(crate) fn on_response(&mut self, window: &mut Window, cx: &mut Context<Self>, run: impl FnOnce(&mut ResponsePanel, &mut Window, &mut Context<ResponsePanel>) + 'static) {
        let Some(tab) = self.active_tab() else { return };
        if !matches!(tab.response, ResponseState::Empty | ResponseState::Done) {
            return ui_toast::show(Toast::info("There is no response to work on"), cx);
        }
        let panel = tab.response_panel.clone();
        window.defer(cx, move |window, cx| panel.update(cx, |panel, cx| run(panel, window, cx)));
    }

    /// An example picked in the tree: its request's tab, showing the example.
    pub(crate) fn open_example(&mut self, path: &ItemPath, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_request(path, false, window, cx);
        let label = label.to_string();
        self.on_response(window, cx, move |panel, _, cx| panel.show_example(&label, cx));
    }

    pub(crate) fn focus_response_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_response(window, cx, |panel, window, cx| {
            if panel.shown.is_none() {
                return ui_toast::show(Toast::info("Send the request first"), cx);
            }
            panel.aside = None;
            panel.meta = MetaTab::Body;
            if matches!(panel.view, BodyView::Raw | BodyView::Preview) {
                panel.set_view(BodyView::Pretty, window, cx);
            }
            panel.open_search(window, cx);
        });
    }

    pub(crate) fn toggle_response_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.on_response(window, cx, |panel, window, cx| {
            if !panel.analyzed().is_some_and(|body| body.shape == BodyShape::Json) {
                return ui_toast::show(Toast::info("The tree view needs a JSON response"), cx);
            }
            panel.aside = None;
            panel.meta = MetaTab::Body;
            let view = if panel.view == BodyView::Tree { BodyView::Pretty } else { BodyView::Tree };
            panel.set_view(view, window, cx);
        });
    }
}
