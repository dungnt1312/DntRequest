//! Settings > MCP connections > one server: command or URL, hidden env / headers, reconnect, edit,
//! remove, then its tools or the log tail.

use crate::design_tokens::{icon, space};
use super::manager_widgets::{back_row, caption, code_block, segmented, status_line};
use super::server_list::{server_status, transport_name};
use super::{McpManagerView, Place, ServerTab};
use crate::mcp_runtime::McpRuntime;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::mcp_client_hub::ServerState;
use req_core::mcp_server_config_store::McpTransport;
use req_core::mcp_stderr_log::HIDDEN;

impl McpManagerView {
    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_remove {
            self.confirm_remove = true;
            cx.notify();
            return;
        }
        let mut servers = self.servers.clone();
        servers.retain(|s| Some(&s.name) != self.selected.as_ref());
        if self.save_servers(servers, cx) {
            self.selected = None;
            self.go(Place::List, cx);
        }
    }

    pub(super) fn server_detail(&self, cx: &mut Context<Self>) -> Div {
        let Some(server) = self.selected_server().cloned() else {
            // Removed with "Edit as JSON".
            return self.server_list(cx);
        };
        let name = server.name.clone();
        let (_, state) = server_status(&server, cx);
        let failure = match cx.global::<McpRuntime>().hub.state(&name) {
            Some(ServerState::Failed(error)) if server.enabled => Some(error),
            _ => None,
        };
        let (label, line, values, values_label) = match &server.transport {
            McpTransport::Stdio { command, args, env } => ("Command", format!("{command} {}", args.join(" ")), env, "Environment"),
            McpTransport::Http { url, headers } => ("URL", url.clone(), headers, "Headers"),
        };
        let shown: Vec<String> = values.iter().map(|(k, v)| format!("{k} = {}", if self.revealed { v.as_str() } else { HIDDEN })).collect();
        let button = |id: &'static str, icon: &'static str, text: &'static str, cx: &App| ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon(icon, icon::MD)).child(text);
        let actions = h_flex()
            .flex_wrap()
            .ml_auto()
            .gap(space::MD)
            .child(button("mcp-reconnect", "refresh", "Reconnect", cx).on_click(cx.listener({
                let name = name.clone();
                move |_, _, _, cx| crate::mcp_runtime::apply_servers(Some(name.clone()), cx)
            })))
            .child(button("mcp-edit", "settings", "Edit", cx).on_click(cx.listener({
                let name = name.clone();
                move |this, _, window, cx| this.edit_server(Some(name.clone()), window, cx)
            })))
            .child(
                ui_button("mcp-remove", ButtonVariant::Danger, ButtonSize::Md, false, false, cx)
                    .child(button_icon("trash", icon::MD))
                    .child(if self.confirm_remove { "Click again to remove" } else { "Remove" })
                    .on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx))),
            );
        let tab = self.tab;
        let tabs = segmented(
            "mcp-tab",
            vec![("Tools".into(), tab == ServerTab::Tools), ("Log".into(), tab == ServerTab::Log)],
            |this: &mut Self, index, _, cx| {
                this.tab = if index == 0 { ServerTab::Tools } else { ServerTab::Log };
                cx.notify();
            },
            cx,
        );
        let back = back_row("mcp-server-back", name.clone(), cx, |this: &mut Self, _, cx| this.go(Place::List, cx));
        let labelled = |label: Div, block: Div| v_flex().w_full().gap(space::XS).child(label).child(block);
        v_flex()
            .w_full()
            .gap(space::LG)
            .child(back.child(caption(format!("{} · {state}", transport_name(&server)), cx)).child(div().flex_1()).child(actions))
            .children(self.problem.clone().map(|why| status_line(why, false, cx)))
            .children(failure.map(|error| status_line(error, false, cx)))
            .child(labelled(caption(label, cx), code_block(cx).child(line)))
            .when(!shown.is_empty(), |d| {
                d.child(labelled(
                    h_flex().gap(space::MD).items_center().child(caption(values_label, cx)).child(
                        ui_button("mcp-reveal", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                            .child(if self.revealed { "Hide values" } else { "Reveal values" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.revealed = !this.revealed;
                                cx.notify();
                            })),
                    ),
                    code_block(cx).children(shown.into_iter().map(|line| div().child(line))),
                ))
            })
            .child(tabs)
            .map(|d| match tab {
                ServerTab::Tools => d.child(self.tool_list(&server, cx)),
                ServerTab::Log => d.child(self.log_tail(&name, cx)),
            })
    }

    fn log_tail(&self, name: &str, cx: &mut Context<Self>) -> Div {
        let lines = cx.global::<McpRuntime>().hub.log_tail(name);
        if lines.is_empty() {
            return v_flex().child(caption("Nothing on stderr. Only stdio servers write a log; the last 200 lines are kept.", cx));
        }
        // Newest first, so the latest lines are in view without scrolling.
        v_flex()
            .gap(space::XS)
            .child(caption("stderr, newest first", cx))
            .child(code_block(cx).children(lines.into_iter().rev().map(|line| div().child(line))))
    }
}
