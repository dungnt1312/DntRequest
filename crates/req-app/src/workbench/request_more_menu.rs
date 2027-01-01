//! The "more" menu of the request line in a narrow panel: every button that a wide one shows beside Send.

use super::request_tab::RequestTab;
use super::{Workbench, WorkbenchEvent};
use crate::ai_ready_gate::gate_ask_item;
use crate::app_commands::CommandId;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use gpui_kit::*;

impl Workbench {
    /// How a question about the request begins; a draft has no name to ask about.
    pub(super) fn about_request(tab: &RequestTab) -> Option<String> {
        tab.path.as_ref().map(|path| format!("About request `{path}`: "))
    }

    pub(super) fn open_request_menu(&mut self, id: u64, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let this = cx.entity().downgrade();
        let mut items = vec![
            MenuItem::of(&this, "Save", move |this, window, cx| this.save_tab(id, window, cx)).icon("check").shortcut(CommandId::SaveRequest),
            MenuItem::Separator,
            MenuItem::of(&this, "Copy as cURL", move |this, _, cx| this.copy_as_curl(id, cx)).icon("copy").shortcut(CommandId::CopyAsCurl),
            MenuItem::of(&this, "Copy as code…", |this, window, cx| this.open_copy_as_code(window, cx)).icon("code").shortcut(CommandId::CopyAsCode),
        ];
        if let Some(path) = tab.path.clone().filter(|path| path.parent().is_some()) {
            items.push(MenuItem::of(&this, "Run every N minutes…", move |this, window, cx| this.open_check_dialog(path.clone(), false, window, cx)).icon("clock"));
        }
        if let Some(about) = Self::about_request(tab) {
            let ask = MenuItem::of(&this, "Ask AI about this request", move |_, _, cx| cx.emit(WorkbenchEvent::AskAi(about.clone()))).icon("chat");
            items.push(gate_ask_item(ask, self.workspace.as_ref(), cx));
        }
        open_menu(|this: &mut Self| &mut this.tab_menu, self, MenuPlace::ending_at(position), items, window, cx);
    }
}
