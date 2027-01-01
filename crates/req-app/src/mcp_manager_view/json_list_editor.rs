//! "Edit as JSON": the whole server list, env and header values as dots. A pasted
//! `{"mcpServers": {...}}` config of another client is accepted too.

use super::manager_widgets::{back_row, caption, status_line};
use super::{McpManagerView, Place};
use crate::design_tokens::{icon, radius, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::mcp_server_list_import::{import_server_list, masked};

const EXAMPLE: &str = r#"{
  "mcpServers": {
    "files": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:/projects"] },
    "docs": { "url": "https://example.com/mcp", "headers": {} }
  }
}"#;

pub(super) struct JsonList(Entity<EditorState>);

impl McpManagerView {
    pub(super) fn edit_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = serde_json::to_string_pretty(&masked(&self.servers)).unwrap_or_else(|_| "[]".into());
        let editor = cx.new(|cx| EditorState::new(window, cx).language("json").line_number(true));
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.go(Place::Json(JsonList(editor)), cx);
    }

    fn save_json(&mut self, cx: &mut Context<Self>) {
        let Place::Json(json) = &self.place else { return };
        let text = json.0.read(cx).value().to_string();
        match import_server_list(&text, &self.servers) {
            Ok(servers) => {
                if self.save_servers(servers, cx) {
                    self.go(Place::List, cx);
                }
            }
            Err(err) => self.fail(format!("{err:#}"), cx),
        }
    }

    pub(super) fn json_list(&self, json: &JsonList, cx: &mut Context<Self>) -> Div {
        let editor = json.0.clone();
        let back = back_row("mcp-json-back", "Edit as JSON", cx, |this: &mut Self, _, cx| this.go(Place::List, cx));
        v_flex()
            .w_full()
            .gap(space::LG)
            .child(back)
            .child(caption("The app's own list, or paste the {\"mcpServers\": {...}} form. Dots keep the stored value.", cx))
            .child(div().h(px(360.)).rounded(px(radius::MD)).border_1().border_color(tokens(cx).border).bg(tokens(cx).canvas).overflow_hidden().child(Editor::new(&json.0).h_full().appearance(false)))
            .children(self.problem.clone().map(|why| status_line(why, false, cx)))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(space::MD)
                    .child(ui_button("mcp-json-example", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Insert example").on_click(move |_, window, cx| editor.update(cx, |editor, cx| editor.set_value(EXAMPLE, window, cx))))
                    .child(ui_button("mcp-json-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save and connect").on_click(cx.listener(|this, _, _, cx| this.save_json(cx)))),
            )
    }
}
