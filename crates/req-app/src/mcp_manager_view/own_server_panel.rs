//! Settings > MCP server: DntRequest as an MCP server. On / off, port, hidden token and the setup text for a client; above
//! them what ends with a button (locked tools, session allowances), below them what agents did lately.

use super::manager_widgets::{MONO, segmented, titled_block};
use super::{ManagerSaved, McpManagerView, ShowAgentActivity};
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::mcp_runtime::McpRuntime;
use crate::profiles::profiles_state;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{setting_label, setting_note, ui_setting_group, ui_setting_row, ui_setting_row_of};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::mcp_stderr_log::HIDDEN;

/// Below this Windows and well-known services have their ports.
const FIRST_PORT: u16 = 1024;

/// The setup text with `token` in it: a Claude Code command, or the JSON other clients read. `name`: plain letters, digits
/// and dashes (`Profiles::mcp_server_name`), so nothing in it needs quotes.
fn snippet(json: bool, name: &str, port: u16, token: &str) -> String {
    let url = format!("http://127.0.0.1:{port}/mcp");
    if json {
        format!("{{\n  \"mcpServers\": {{\n    \"{name}\": {{\n      \"type\": \"http\",\n      \"url\": \"{url}\",\n      \"headers\": {{ \"Authorization\": \"Bearer {token}\" }}\n    }}\n  }}\n}}")
    } else {
        format!("claude mcp add --transport http {name} {url} --header \"Authorization: Bearer {token}\"")
    }
}

fn parse_port(text: &str) -> Result<u16, String> {
    text.parse::<u16>().ok().filter(|port| *port >= FIRST_PORT).ok_or_else(|| format!("Not saved. The port must be a whole number from {FIRST_PORT} to {}.", u16::MAX))
}

impl McpManagerView {
    /// The server starts anew only for another port that is valid.
    pub fn leave_port(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(port) = self.port.leave(cx, parse_port) {
            self.port.show(port.to_string(), window, cx);
            if port != self.expose.port {
                self.expose.port = port;
                self.emit_expose(cx);
            }
        } else if self.port.is_refused() {
            cx.emit(ManagerSaved::Refused);
        }
        cx.notify();
    }

    fn switch_row(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let runtime = cx.global::<McpRuntime>();
        let state = match (self.expose.enabled, runtime.server_port(), runtime.server_error.clone()) {
            (_, _, Some(error)) => setting_note(error, cx).text_color(tk.danger),
            (true, Some(port), _) => h_flex().flex_wrap().child(setting_note("Running", cx).text_color(tk.success)).child(setting_note(format!("\u{a0}at http://127.0.0.1:{port}/mcp, this computer only"), cx)),
            _ => setting_note("Off", cx),
        };
        let switch = Switch::new("mcp-expose-on").checked(self.expose.enabled).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.expose.enabled = *on;
            this.emit_expose(cx);
        }));
        ui_setting_row_of(v_flex().child(setting_label("Let agents use this app", cx)).child(state), switch, cx)
    }

    fn token_row(&self, cx: &mut Context<Self>) -> Div {
        let token = self.expose.token.clone();
        let has_token = !token.is_empty();
        let shown = match (has_token, self.token_shown) {
            (false, _) => "Made when first switched on".to_string(),
            (_, true) => token.clone(),
            _ => HIDDEN.to_string(),
        };
        let text = div().min_w_0().text_color(tokens(cx).text_secondary).text_size(px(text_size::caption())).when(has_token, |d| d.font_family(MONO)).child(shown);
        let (eye, tip) = if self.token_shown { ("eye-off", "Hide the token") } else { ("eye", "Show the token") };
        let show = toolbar_button("mcp-token-show", eye, tip, ButtonSize::Md, cx).on_click(cx.listener(|this, _, _, cx| {
            this.token_shown = !this.token_shown;
            cx.notify();
        }));
        let copy = toolbar_button("mcp-token-copy", "copy", "Copy the token", ButtonSize::Md, cx).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(token.clone()));
            ui_toast::show(Toast::success("Token copied."), cx);
        });
        let new = ui_button("mcp-token-new", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("refresh", icon::MD)).child("Regenerate").on_click(cx.listener(|this, _, _, cx| {
            this.expose.token = crate::mcp_runtime::new_token();
            this.emit_expose(cx);
        }));
        let control = h_flex().flex_wrap().gap(space::MD).child(text).when(has_token, |d| d.child(show).child(copy)).child(new);
        ui_setting_row("Token", None, control, cx)
    }

    fn activity_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let today = self.actions_today?;
        let open = ui_button("mcp-agent-activity", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("chevron-right", icon::MD)).child("Open").on_click(cx.listener(|_, _, _, cx| cx.emit(ShowAgentActivity)));
        Some(ui_setting_row("Activity today", Some(format!("{today} {} by agents", if today == 1 { "action" } else { "actions" }).into()), open, cx))
    }

    fn client_setup(&self, cx: &mut Context<Self>) -> Div {
        let line = tokens(cx).border;
        let (json, port, token) = (self.snippet_json, self.expose.port, self.expose.token.clone());
        let name = profiles_state::get(cx).mcp_server_name();
        let shown = snippet(json, &name, port, HIDDEN);
        let kinds = segmented(
            "mcp-snippet-kind",
            vec![("Claude Code".into(), !json), ("JSON".into(), json)],
            |this: &mut Self, index, _, cx| {
                this.snippet_json = index == 1;
                cx.notify();
            },
            cx,
        );
        let no_token = token.is_empty();
        let copy = ui_button("mcp-snippet-copy", ButtonVariant::Secondary, ButtonSize::Md, false, no_token, cx).child(button_icon("copy", icon::MD)).child("Copy with token").when(!no_token, |d| {
            d.on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(snippet(json, &name, port, &token)));
                ui_toast::show(Toast::success("Setup copied (it includes the token)."), cx);
            })
        });
        let bar = h_flex().flex_wrap().gap(space::MD).pl(space::LG).pr(space::SM).py(space::SM).border_b_1().border_color(line).child(div().flex_1().child(kinds)).child(copy);
        let card = v_flex().w_full().rounded(px(radius::MD)).border_1().border_color(line).child(bar).child(div().w_full().min_w_0().p(space::LG).font_family(MONO).text_size(px(text_size::caption())).child(shown));
        titled_block("Connect an agent", Some("Paste this where the agent runs."), card, cx)
    }

    pub(super) fn own_server(&self, cx: &mut Context<Self>) -> Div {
        let port = div().w(px(110.)).child(self.port.field(cx));
        let mut rows = vec![self.switch_row(cx).into_any_element(), ui_setting_row("Port", None, port, cx).children(self.port.problem(cx)).into_any_element(), self.token_row(cx).into_any_element()];
        rows.extend(self.activity_row(cx).map(IntoElement::into_any_element));
        v_flex().w_full().gap(px(24.)).children(self.locked_rows(cx)).children(self.session_rows(cx)).child(ui_setting_group(None, rows, cx)).child(self.client_setup(cx)).children(self.recent_calls(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_port, snippet};

    #[test]
    fn each_profile_has_a_server_name_of_its_own() {
        let json: serde_json::Value = serde_json::from_str(&snippet(true, "dntrequest-work", 47822, "t")).unwrap();
        assert_eq!(json["mcpServers"]["dntrequest-work"]["url"], "http://127.0.0.1:47822/mcp");
        assert!(snippet(false, "dntrequest", 47821, "t").starts_with("claude mcp add --transport http dntrequest http://127.0.0.1:47821/mcp "));
    }

    #[test]
    fn a_port_is_refused_and_not_replaced() {
        assert_eq!((parse_port("1024"), parse_port("65535")), (Ok(1024), Ok(65535)));
        for bad in ["", "80", "1023", "65536", "-1", "port"] {
            assert!(parse_port(bad).is_err(), "{bad}");
        }
    }
}
