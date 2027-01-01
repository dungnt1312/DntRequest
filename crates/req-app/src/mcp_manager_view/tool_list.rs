//! The tools of the selected server: per tool "Available to AI", "Ask before calling" and "Try".

use super::McpManagerView;
use super::manager_widgets::{MONO, caption};
use crate::design_tokens::{icon, radius, space, tokens};
use crate::mcp_runtime::McpRuntime;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::mcp_server_config_store::McpServerConfig;

const MAX_DESCRIPTION_CHARS: usize = 240;

impl McpManagerView {
    pub(super) fn tool_list(&self, server: &McpServerConfig, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let tools = cx.global::<McpRuntime>().hub.tools_of(&server.name);
        if tools.is_empty() {
            return v_flex().child(caption("No tools to show. They appear once the server is connected.", cx));
        }
        let all: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
        let rows: Vec<_> = tools
            .into_iter()
            .enumerate()
            .map(|(index, tool)| {
                let description: String = tool.description.chars().take(MAX_DESCRIPTION_CHARS).collect();
                let (server_a, server_b, server_c) = (server.name.clone(), server.name.clone(), server.name.clone());
                let (tool_a, tool_b, tool_c, all) = (tool.name.clone(), tool.name.clone(), tool.clone(), all.clone());
                v_flex()
                    .gap(space::SM)
                    .p(space::LG)
                    .rounded(px(radius::MD))
                    .border_1()
                    .border_color(tk.border)
                    .child(
                        h_flex()
                            .gap(space::MD)
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().font_family(MONO).font_weight(FontWeight::SEMIBOLD).child(tool.name.clone()))
                            .child(
                                ui_button(("mcp-try", index), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx)
                                    .child(button_icon("send", icon::SM))
                                    .child("Try tool")
                                    .on_click(cx.listener(move |this, _, window, cx| this.open_try(server_c.clone(), tool_c.clone(), window, cx))),
                            ),
                    )
                    .child(caption(description, cx))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap(space::XL)
                            .child(Switch::new(("mcp-tool-ai", index)).label("Available to AI").checked(server.allows(&tool.name)).on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let on = *on;
                                this.change_server(&server_a, |s| s.set_allowed(&tool_a, on, &all), cx);
                            })))
                            .child(Switch::new(("mcp-tool-ask", index)).label("Ask before calling").checked(server.asks_before(&tool.name)).on_click(cx.listener(move |this, on: &bool, _, cx| {
                                let on = *on;
                                this.change_server(&server_b, |s| s.set_asks_before(&tool_b, on), cx);
                            }))),
                    )
            })
            .collect();
        v_flex().w_full().gap(space::MD).children(rows)
    }
}
