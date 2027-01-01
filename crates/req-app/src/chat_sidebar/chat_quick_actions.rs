//! Prepared prompts behind the editor's and response's AI buttons: the request (and its last
//! response where it helps) is attached, the text waits in the input for the user to send.

use super::ChatSidebar;
use super::chat_mentions::ContextChip;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::chat_context_attach::Mention;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QuickAction {
    ExplainResponse,
    FixRequest,
    FromCurl,
}

impl QuickAction {
    fn prompt(self) -> &'static str {
        match self {
            QuickAction::ExplainResponse => "Explain this response: what it says, and anything that looks wrong.",
            QuickAction::FixRequest => "This request does not work. Find out why from the last response and fix the request.",
            QuickAction::FromCurl => "Write a request from the following cURL command or description, and save it:\n",
        }
    }
}

impl ChatSidebar {
    /// The buttons of a panel look locked then; this is for a click all the same.
    fn refuses_elsewhere(&self, cx: &mut Context<Self>) -> bool {
        let elsewhere = self.elsewhere(cx);
        if let Some(elsewhere) = &elsewhere {
            ui_toast::show(Toast::info(format!("{} Start a new chat to ask about it.", elsewhere.reason())), cx);
        }
        elsewhere.is_some()
    }

    /// "Ask AI about this request" of the focused panel.
    pub fn ask_about(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.refuses_elsewhere(cx) {
            self.draft_prompt(text, window, cx);
        }
    }

    pub fn quick_action(&mut self, action: QuickAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.refuses_elsewhere(cx) {
            return;
        }
        let request = self.focused_panel_of_project(cx).and_then(|panel| panel.read(cx).active_request_path());
        self.conversation.chips.clear();
        if action != QuickAction::FromCurl {
            self.conversation.chips.extend(request.map(|path| ContextChip::Mention(Mention::Request(path))));
            self.attach_last_response(cx);
        }
        self.draft_prompt(action.prompt(), window, cx);
    }
}
