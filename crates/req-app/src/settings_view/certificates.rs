//! Settings > Certificates: a private certificate authority and / or a client certificate for a host. The hosts as a
//! table; "Add host" opens the form (`certificate_form`) in its place.

use super::SettingsView;
use super::certificate_form::CertificateForm;
use super::self_saving_field::row_line;
use super::settings_table::{button_cell, table_cell, table_head, table_line};
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, icon, space, text_size, tokens};
use crate::mcp_manager_view::manager_widgets::{MONO, caption};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::{tip, toolbar_button};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::app_paths::app_data_dir;
use req_core::host_certificates::{HostCertificate, HostCertificates};

pub(super) struct Certificates {
    saved: Vec<HostCertificate>,
    /// Why the list cannot be read.
    unreadable: Option<SharedString>,
    pub form: CertificateForm,
    pub adding: bool,
}

/// "Authority, client certificate".
fn files_text(entry: &HostCertificate) -> String {
    let names = [("authority", &entry.ca_file), ("client certificate", &entry.cert_file)];
    let text = names.into_iter().filter(|(_, file)| !file.is_empty()).map(|(name, _)| name).collect::<Vec<_>>().join(", ");
    text.get(..1).map(|first| first.to_uppercase() + &text[1..]).unwrap_or_default()
}

fn paths_text(entry: &HostCertificate) -> String {
    let files = [("Authority", &entry.ca_file), ("Certificate", &entry.cert_file), ("Key", &entry.key_file)];
    files.into_iter().filter(|(_, file)| !file.is_empty()).map(|(label, file)| format!("{label}: {file}")).collect::<Vec<_>>().join("\n")
}

impl Certificates {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        Self { saved: Vec::new(), unreadable: None, form: CertificateForm::new(window, cx), adding: false }
    }

    pub fn open(&mut self) {
        self.adding = false;
        self.reload();
    }

    pub fn reload(&mut self) {
        match HostCertificates::load(&app_data_dir()) {
            // The window needs no passwords.
            Ok(all) => (self.saved, self.unreadable) = (all.list().iter().map(|c| HostCertificate { key_password: String::new(), ..c.clone() }).collect(), None),
            Err(err) => self.unreadable = Some(format!("{err:#}").into()),
        }
    }
}

impl SettingsView {
    fn remove_certificate(&mut self, host: &str, cx: &mut Context<Self>) {
        let result = HostCertificates::remove(&app_data_dir(), host);
        self.certificates.reload();
        self.note_saved(result, cx);
    }

    fn allow_agents(&mut self, host: &str, allow: bool, cx: &mut Context<Self>) {
        let result = HostCertificates::set_allow_agents(&app_data_dir(), host, allow);
        self.certificates.reload();
        self.note_saved(result, cx);
    }

    fn certificate_line(&self, index: usize, entry: &HostCertificate, shares: [f32; 3], cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let (host, agents_host) = (entry.host.clone(), entry.host.clone());
        // An authority is no identity: there is nothing agents could present.
        let agents = (!entry.cert_file.is_empty()).then(|| Switch::new(("certificate-agents", index)).checked(entry.allow_agents).on_click(cx.listener(move |this, on: &bool, _, cx| this.allow_agents(&agents_host, *on, cx))));
        let remove = toolbar_button(("certificate-remove", index), "close", format!("Remove {host}"), ButtonSize::Sm, cx).on_click(cx.listener(move |this, _, _, cx| this.remove_certificate(&host, cx)));
        table_line(("certificate", index), cx)
            .child(table_cell(shares[0]).font_family(MONO).child(entry.host.clone()))
            .child(table_cell(shares[1]).id(("certificate-files", index)).text_color(tk.text_secondary).child(files_text(entry)).tooltip(tip(paths_text(entry))))
            .child(table_cell(shares[2]).children(agents))
            .child(button_cell().child(remove))
    }

    pub(super) fn certificates(&self, cx: &mut Context<Self>) -> Div {
        let all = &self.certificates;
        if all.adding {
            return self.certificate_form(cx);
        }
        let shares = if self.content_w < EDITOR_PANEL_NARROW_W { [36., 32., 32.] } else { [40., 34., 20.] };
        let add = ui_button("certificate-add", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("plus", icon::MD)).child("Add host").on_click(cx.listener(|this, _, _, cx| {
            this.certificates.adding = true;
            cx.notify();
        }));
        let about = caption("For servers with their own authority, or that ask for a client certificate.", cx).flex_1().min_w(px(180.));
        let lines: Vec<_> = all.saved.iter().enumerate().map(|(index, entry)| self.certificate_line(index, entry, shares, cx)).collect();
        let table = if lines.is_empty() {
            v_flex().child(caption("No hosts yet.", cx))
        } else {
            let head = table_head(&[("HOST", shares[0]), ("FILES", shares[1]), ("AGENTS MAY USE", shares[2])], cx);
            v_flex().w_full().text_size(px(text_size::body())).child(head).children(lines)
        };
        v_flex().w_full().gap(super::settings_frame::GROUP_GAP).child(h_flex().flex_wrap().gap(space::MD).child(about).child(add)).children(all.unreadable.clone().map(|why| row_line(why, tokens(cx).danger))).child(table)
    }
}

#[cfg(test)]
mod tests {
    use super::{files_text, paths_text};
    use req_core::host_certificates::HostCertificate;

    #[test]
    fn a_host_says_what_it_has() {
        let both = HostCertificate { ca_file: "C:/ca.pem".into(), cert_file: "C:/me.pem".into(), key_file: "C:/me.key".into(), ..Default::default() };
        assert_eq!(files_text(&both), "Authority, client certificate");
        assert_eq!(paths_text(&both), "Authority: C:/ca.pem\nCertificate: C:/me.pem\nKey: C:/me.key");
        assert_eq!(files_text(&HostCertificate { ca_file: String::new(), ..both }), "Client certificate");
        assert_eq!(files_text(&HostCertificate::default()), "");
    }
}
