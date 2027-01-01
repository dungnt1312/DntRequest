//! "Allowed hosts": where requests carrying a secret of this collection may go, and which of these hosts an agent may
//! send one to although their certificate is not checked.

use super::super::settings_page::{Col, TOOL_W, caption, cell, mono, section, table_head, table_line};
use super::CollectionSettingsView;
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::*;
use req_core::egress_guard::{is_exact_host, is_host_pattern};

const HOST: Col = Col::Share(56.);
const CERTIFICATE: Col = Col::Share(40.);
const WITHOUT_CERTIFICATE_CHECK_RISK: &str = "Agents may send secrets here without a certificate check, in requests where you turned the check off. Whoever is between you and this host can then read the secret.";
const ONLY_EXACT: &str = "Can be turned off for one exact host only";

impl CollectionSettingsView {
    /// Only the user's click comes here: no tool, file or import sets this mark.
    fn mark_host(&mut self, host: &str, on: bool, cx: &mut Context<Self>) {
        let marked = self.trusted().and_then(|mut trusted| {
            trusted.set_host_without_certificate_check(host, on)?;
            Ok(trusted.hosts_without_certificate_check())
        });
        if let Some(marked) = self.kept(marked, cx) {
            self.unchecked_hosts = marked;
        }
        cx.notify();
    }

    fn save_hosts(&mut self, hosts: Vec<String>, cx: &mut Context<Self>) -> bool {
        let saved = self.trusted().and_then(|mut trusted| {
            trusted.set_allowed_hosts(hosts.clone())?;
            Ok(())
        });
        let done = self.kept(saved, cx).is_some();
        if done {
            self.unchecked_hosts.retain(|marked| hosts.contains(marked));
            self.hosts = hosts;
        }
        cx.notify();
        done
    }

    pub(super) fn add_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.host_input.read(cx).value().trim().to_lowercase();
        self.host_error = if !is_host_pattern(&typed) {
            Some("Type a host like api.example.com, *.example.com:8443 or 127.0.0.1:8080, without a path. Put http:// in front to allow it without TLS.".into())
        } else if self.hosts.iter().any(|h| h.eq_ignore_ascii_case(&typed)) {
            Some("That host is already allowed.".into())
        } else {
            None
        };
        if self.host_error.is_some() {
            return cx.notify();
        }
        let mut hosts = self.hosts.clone();
        hosts.push(typed);
        if self.save_hosts(hosts, cx) {
            self.host_input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn render_host(&self, index: usize, host: &str, cx: &mut Context<Self>) -> Div {
        let marked = self.unchecked_hosts.iter().any(|unchecked| unchecked == host);
        let name = host.to_string();
        let switch = Switch::new(("host-certificate", index)).checked(!marked).accessibility_label("Agents need a valid certificate");
        let switch = if is_exact_host(host) { switch.on_click(cx.listener(move |this, needed: &bool, _, cx| this.mark_host(&name, !*needed, cx))) } else { switch.disabled(true).tooltip(ONLY_EXACT) };
        let remove = toolbar_button(("host-remove", index), "close", "Remove the host", ButtonSize::Md, cx).on_click(cx.listener(move |this, _, _, cx| {
            let mut hosts = this.hosts.clone();
            if index < hosts.len() {
                hosts.remove(index);
                this.save_hosts(hosts, cx);
            }
        }));
        let risk = marked.then(|| caption(WITHOUT_CERTIFICATE_CHECK_RISK, tokens(cx).warning).pb(space::SM));
        let line = h_flex().w_full().gap(space::LG).items_center().child(cell(HOST).truncate().child(mono(div(), cx).child(host.to_string()))).child(cell(CERTIFICATE).child(switch)).child(cell(Col::Fixed(TOOL_W)).child(remove));
        table_line(cx).child(v_flex().flex_1().min_w_0().child(line).children(risk))
    }

    pub(super) fn render_hosts(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let hosts = self.hosts.clone();
        let rows: Vec<_> = hosts.iter().enumerate().map(|(index, host)| self.render_host(index, host, cx)).collect();
        let empty = rows.is_empty().then(|| caption("No host yet: requests carrying a secret are blocked.", tk.warning).py(space::MD));
        let titles = vec![("HOST".into(), HOST), (if self.is_narrow() { "VALID CERTIFICATE" } else { "AGENTS NEED A VALID CERTIFICATE" }.into(), CERTIFICATE), ("".into(), Col::Fixed(TOOL_W))];
        let field = mono(ui_field_refused(ui_text_field(Input::new(&self.host_input), ButtonSize::Md, cx), self.host_error.is_some(), cx), cx);
        let add = ui_button("host-add", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("Allow host").on_click(cx.listener(|this, _, window, cx| this.add_host(window, cx)));
        section("Allowed hosts", "Secrets are only sent to these hosts.", cx)
            .child(v_flex().w_full().child(table_head(titles, cx)).children(empty).children(rows))
            .child(h_flex().w_full().gap(space::MD).child(div().flex_1().min_w_0().child(field)).child(add))
            .children(self.host_error.clone().map(|error| caption(error, tk.danger)))
    }
}
