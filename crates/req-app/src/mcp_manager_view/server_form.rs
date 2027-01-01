//! Add / edit one server with fields instead of JSON. Stored env and header values show as dots
//! and are kept unless retyped.

use crate::design_tokens::{icon, space};
use super::manager_widgets::{area_input, back_row, caption, line_input, segmented, status_line};
use super::{McpManagerView, Place};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::mcp_server_config_store::{McpServerConfig, McpTransport};
use req_core::mcp_server_list_import::{check_names, masked, parse_pairs, restore_hidden};

pub(super) struct ServerForm {
    /// `None` = a new server.
    original: Option<McpServerConfig>,
    http: bool,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    env: Entity<TextareaState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
}

impl ServerForm {
    fn config(&self, cx: &App) -> anyhow::Result<McpServerConfig> {
        let line = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let area = |input: &Entity<TextareaState>| input.read(cx).value().to_string();
        let transport = if self.http {
            let url = line(&self.url);
            anyhow::ensure!(url.starts_with("http://") || url.starts_with("https://"), "the URL must start with http:// or https://");
            McpTransport::Http { url, headers: parse_pairs(&area(&self.headers), ':')? }
        } else {
            let command = line(&self.command);
            anyhow::ensure!(!command.is_empty(), "a command is needed");
            let args = area(&self.args).lines().map(str::trim).filter(|a| !a.is_empty()).map(String::from).collect();
            McpTransport::Stdio { command, args, env: parse_pairs(&area(&self.env), '=')? }
        };
        let name = line(&self.name);
        let mut server = self.original.clone().unwrap_or_else(|| McpServerConfig::new("", transport.clone()));
        (server.name, server.transport) = (name.clone(), transport);
        // Dots stand for the values of the server being edited, also when it is being renamed.
        let stored: Vec<McpServerConfig> = self.original.iter().cloned().map(|mut old| {
            old.name = name.clone();
            old
        })
        .collect();
        Ok(restore_hidden(vec![server], &stored)?.remove(0))
    }
}

impl McpManagerView {
    pub(super) fn edit_server(&mut self, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let original = name.and_then(|n| self.servers.iter().find(|s| s.name == n).cloned());
        let shown = original.as_ref().map(|s| masked(std::slice::from_ref(s)).remove(0).transport);
        let (mut command, mut args, mut env, mut url, mut headers) = Default::default();
        let http = matches!(shown, Some(McpTransport::Http { .. }));
        let pairs = |map: std::collections::BTreeMap<String, String>, separator: &str| map.into_iter().map(|(k, v)| format!("{k}{separator}{v}")).collect::<Vec<_>>().join("\n");
        match shown {
            Some(McpTransport::Stdio { command: c, args: a, env: e }) => (command, args, env) = (c, a.join("\n"), pairs(e, "=")),
            Some(McpTransport::Http { url: u, headers: h }) => (url, headers) = (u, pairs(h, ": ")),
            None => {}
        }
        let mut line = |value: String, hint: &'static str, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            input.update(cx, |i, cx| i.set_value(value, window, cx));
            input
        };
        let name = line(original.as_ref().map(|s| s.name.clone()).unwrap_or_default(), "files", cx);
        let command = line(command, "npx", cx);
        let url = line(url, "https://example.com/mcp", cx);
        let mut area = |value: String, hint: &'static str, cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextareaState::new(window, cx).rows(4).placeholder(hint));
            input.update(cx, |i, cx| i.set_value(value, window, cx));
            input
        };
        let args = area(args, "-y\n@modelcontextprotocol/server-filesystem\nC:/projects", cx);
        let env = area(env, "API_KEY=value", cx);
        let headers = area(headers, "Authorization: Bearer value", cx);
        self.go(Place::Form(Box::new(ServerForm { original, http, name, command, args, env, url, headers })), cx);
    }

    fn save_form(&mut self, cx: &mut Context<Self>) {
        let Place::Form(form) = &self.place else { return };
        let old_name = form.original.as_ref().map(|s| s.name.clone());
        let result = form.config(cx).and_then(|server| {
            let mut servers = self.servers.clone();
            match servers.iter_mut().find(|s| Some(&s.name) == old_name.as_ref()) {
                Some(slot) => *slot = server.clone(),
                None => servers.push(server.clone()),
            }
            check_names(&servers)?;
            Ok((servers, server.name))
        });
        match result {
            Ok((servers, name)) => {
                if self.save_servers(servers, cx) {
                    self.select(name, cx);
                }
            }
            Err(err) => self.fail(format!("{err:#}"), cx),
        }
    }

    pub(super) fn server_form(&self, form: &ServerForm, cx: &mut Context<Self>) -> Div {
        let labelled = |label: &'static str, control: Div, cx: &App| v_flex().gap(space::XS).child(caption(label, cx)).child(control);
        let kind = segmented(
            "mcp-form-kind",
            vec![("Program".into(), !form.http), ("URL".into(), form.http)],
            |this: &mut Self, index, _, cx| {
                if let Place::Form(form) = &mut this.place {
                    form.http = index == 1;
                    cx.notify();
                }
            },
            cx,
        );
        let title = if form.original.is_some() { "Edit server" } else { "Add server" };
        let back = back_row("mcp-form-back", title, cx, |this: &mut Self, _, cx| {
            let edited = matches!(&this.place, Place::Form(form) if form.original.is_some());
            this.go(if edited { Place::Server } else { Place::List }, cx);
        });
        v_flex()
            .w_full()
            .gap(space::LG)
            .child(back)
            .child(labelled("Name", line_input(&form.name, cx), cx))
            .child(kind)
            .when(!form.http, |d| {
                d.child(labelled("Command", line_input(&form.command, cx), cx))
                    .child(labelled("Arguments, one per line", area_input(&form.args, cx), cx))
                    .child(labelled("Environment, NAME=value per line (dots keep the stored value)", area_input(&form.env, cx), cx))
            })
            .when(form.http, |d| {
                d.child(labelled("URL", line_input(&form.url, cx), cx))
                    .child(labelled("Headers, Name: value per line (dots keep the stored value)", area_input(&form.headers, cx), cx))
            })
            .children(self.problem.clone().map(|why| status_line(why, false, cx)))
            .child(
                h_flex()
                    .justify_end()
                    .child(ui_button("mcp-form-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save and connect").on_click(cx.listener(|this, _, _, cx| this.save_form(cx)))),
            )
    }
}
