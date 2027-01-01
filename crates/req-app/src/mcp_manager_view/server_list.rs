//! Settings > MCP connections: the external servers as a table, each with its state and switch. A row opens the server.

use super::McpManagerView;
use super::manager_widgets::{caption, status_line};
use crate::design_tokens::{DOT, EDITOR_PANEL_NARROW_W, icon, space, text_size, tokens};
use crate::mcp_runtime::McpRuntime;
use crate::settings_view::settings_table::{button_cell, table_cell, table_head, table_line};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::mcp_client_hub::ServerState;
use req_core::mcp_server_config_store::{McpServerConfig, McpTransport};

/// Shares of the width: server, type, status, switch. Without room the type is left out; it is on the page of the server.
const WIDE: [f32; 4] = [34., 20., 28., 12.];
const NARROW: [f32; 4] = [42., 0., 38., 20.];

pub(super) fn transport_name(server: &McpServerConfig) -> &'static str {
    match server.transport {
        McpTransport::Stdio { .. } => "Program",
        McpTransport::Http { .. } => "URL",
    }
}

/// Dot colour and state in words.
pub(super) fn server_status(server: &McpServerConfig, cx: &App) -> (Hsla, String) {
    let tk = tokens(cx);
    let runtime = cx.global::<McpRuntime>();
    if !server.enabled {
        return (tk.track, "Off".into());
    }
    if runtime.connecting.contains(&server.name) {
        return (tk.warning, "Connecting…".into());
    }
    match runtime.hub.state(&server.name) {
        Some(ServerState::Connected) => {
            let tools = runtime.hub.tools_of(&server.name).len();
            (tk.success, format!("Connected, {tools} tool{}", if tools == 1 { "" } else { "s" }))
        }
        Some(ServerState::Failed(_)) => (tk.danger, "Failed to connect".into()),
        _ => (tk.track, "Not connected".into()),
    }
}

impl McpManagerView {
    fn server_line(&self, index: usize, server: &McpServerConfig, shares: [f32; 4], cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (dot, state) = server_status(server, cx);
        let (opened, by_button, toggled) = (server.name.clone(), server.name.clone(), server.name.clone());
        let name = h_flex().gap(space::MD).child(div().flex_none().size(px(DOT)).rounded_full().bg(dot)).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(server.name.clone()));
        let switch = Switch::new(("mcp-server-on", index)).checked(server.enabled).on_click(cx.listener(move |this, on: &bool, _, cx| {
            let on = *on;
            this.change_server(&toggled, |s| s.enabled = on, cx);
        }));
        let open = toolbar_button(("mcp-server-open", index), "chevron-right", format!("Open {}", server.name), ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.select(by_button.clone(), cx);
        }));
        table_line(("mcp-server", index), cx)
            .cursor_pointer()
            .hover(|s| s.bg(tk.fill_secondary))
            .child(table_cell(shares[0]).child(name))
            .when(shares[1] > 0., |d| d.child(table_cell(shares[1]).text_color(tk.text_secondary).child(transport_name(server))))
            .child(table_cell(shares[2]).text_color(tk.text_secondary).child(state))
            .child(table_cell(shares[3]).child(h_flex().child(switch)))
            .child(button_cell().child(open))
            .on_click(cx.listener(move |this, _, _, cx| this.select(opened.clone(), cx)))
    }

    pub(super) fn server_list(&self, cx: &mut Context<Self>) -> Div {
        let shares = if self.width < EDITOR_PANEL_NARROW_W { NARROW } else { WIDE };
        let json = ui_button("mcp-json", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("terminal", icon::MD)).child("Edit as JSON").on_click(cx.listener(|this, _, window, cx| this.edit_json(window, cx)));
        let add = ui_button("mcp-add", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("Add server").on_click(cx.listener(|this, _, window, cx| this.edit_server(None, window, cx)));
        let bar = h_flex().flex_wrap().gap(space::MD).child(caption("Their tools are added to the AI chat.", cx).flex_1().min_w(px(180.))).child(h_flex().ml_auto().gap(space::MD).child(json).child(add));
        let lines: Vec<_> = self.servers.iter().enumerate().map(|(index, server)| self.server_line(index, server, shares, cx)).collect();
        let table = if lines.is_empty() {
            v_flex().child(caption("No servers yet. Add one, or paste an {\"mcpServers\": …} config with Edit as JSON.", cx))
        } else {
            let columns: Vec<_> = [("SERVER", shares[0]), ("TYPE", shares[1]), ("STATUS", shares[2]), ("ON", shares[3])].into_iter().filter(|(_, share)| *share > 0.).collect();
            v_flex().w_full().text_size(px(text_size::body())).child(table_head(&columns, cx)).children(lines)
        };
        v_flex().w_full().gap(px(24.)).child(bar).children(self.problem.clone().map(|why| status_line(why, false, cx))).child(table)
    }
}
