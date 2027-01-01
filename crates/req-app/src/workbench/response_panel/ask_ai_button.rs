//! "Explain" or "Fix with AI": hands the request and its response to the chat. An icon over a response, a labelled
//! button where no response came.

use crate::design_tokens::icon;
use super::super::response_state::ResponsePanel;
use super::super::{Workbench, WorkbenchEvent};
use crate::ai_ready_gate::gate_ask_button;
use crate::chat_sidebar::QuickAction;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::toolbar_icon;
use gpui_kit::*;

const FIX_TIP: &str = "Ask AI to fix this request";

impl ResponsePanel {
    pub(super) fn render_ask_ai(&self, status: u16, cx: &mut Context<Self>) -> Stateful<Div> {
        let (action, tip) = if status >= 400 { (QuickAction::FixRequest, FIX_TIP) } else { (QuickAction::ExplainResponse, "Ask AI to explain this response") };
        let workspace = self.workbench.upgrade().and_then(|workbench| workbench.read(cx).workspace());
        gate_ask_button(toolbar_icon("response-ask-ai", "chat", ButtonSize::Sm, cx), tip, workspace.as_ref(), cx).on_click(cx.listener(move |this, _, _, cx| {
            // The event is handled after this update, so the chat can read this panel.
            this.workbench.update(cx, |_, cx| cx.emit(WorkbenchEvent::QuickAction(action))).ok();
        }))
    }
}

impl Workbench {
    /// For a send that got no response.
    pub(super) fn render_fix_with_ai(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let button = ui_button("response-ask-ai", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("chat", icon::SM)).child("Fix with AI");
        gate_ask_button(button, FIX_TIP, self.workspace.as_ref(), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(WorkbenchEvent::QuickAction(QuickAction::FixRequest))))
    }
}
