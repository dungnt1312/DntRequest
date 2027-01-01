//! Settings > Certificates > "Add host": the host, its files and the password of the key. Only file paths are kept; the
//! password is stored encrypted and never shown again. Saving a host that is listed replaces it.

use super::SettingsView;
use super::self_saving_field::row_line;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::mcp_manager_view::manager_widgets::back_row;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{setting_field, ui_setting_group, ui_setting_row};
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::app_paths::app_data_dir;
use req_core::host_certificates::{HostCertificate, HostCertificates};

const FIELD_W: f32 = 320.;
/// The name of a chosen file, beside its button.
const FILE_W: f32 = 200.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Authority,
    Certificate,
    Key,
}

const SLOTS: [(Slot, &str, &str); 3] = [
    (Slot::Authority, "Certificate authority", "PEM file. For servers signed by a private authority"),
    (Slot::Certificate, "Client certificate", "PEM file with the certificate and its chain"),
    (Slot::Key, "Client key", "PEM file with the private key"),
];

pub(super) struct CertificateForm {
    host: Entity<InputState>,
    password: Entity<InputState>,
    /// The files chosen for the next save.
    draft: HostCertificate,
    problem: Option<SharedString>,
}

impl CertificateForm {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        Self {
            host: cx.new(|cx| InputState::new(window, cx).placeholder("api.example.com:8443")),
            password: cx.new(|cx| InputState::new(window, cx).placeholder("Only for an encrypted key").masked(true)),
            draft: HostCertificate::default(),
            problem: None,
        }
    }

    fn file(&mut self, slot: Slot) -> &mut String {
        match slot {
            Slot::Authority => &mut self.draft.ca_file,
            Slot::Certificate => &mut self.draft.cert_file,
            Slot::Key => &mut self.draft.key_file,
        }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut App) {
        (self.draft, self.problem) = (HostCertificate::default(), None);
        for input in [&self.host, &self.password] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }
}

impl SettingsView {
    fn pick_certificate_file(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose a PEM file".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                *this.certificates.form.file(slot) = path.to_string_lossy().into_owned();
                this.certificates.form.problem = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = &mut self.certificates.form;
        let entry = HostCertificate { host: form.host.read(cx).value().to_string(), key_password: form.password.read(cx).value().to_string(), ..form.draft.clone() };
        match HostCertificates::save(&app_data_dir(), entry) {
            Ok(()) => {
                form.clear(window, cx);
                self.certificates.open();
                self.note_saved(Ok(()), cx);
            }
            Err(err) => {
                form.problem = Some(format!("Couldn't save: {err:#}").into());
                cx.notify();
            }
        }
    }

    pub(super) fn certificate_form(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let form = &self.certificates.form;
        let field = |input: &Entity<InputState>| setting_field(FIELD_W, self.content_w).child(ui_text_field(Input::new(input), ButtonSize::Md, cx));
        let mut rows = vec![ui_setting_row("Host", Some("The certificate is used only for this host".into()), field(&form.host), cx).into_any_element()];
        for (slot, label, note) in SLOTS {
            let chosen = match slot {
                Slot::Authority => &form.draft.ca_file,
                Slot::Certificate => &form.draft.cert_file,
                Slot::Key => &form.draft.key_file,
            };
            let name = std::path::Path::new(chosen).file_name().map_or_else(|| "No file chosen".to_string(), |name| name.to_string_lossy().into_owned());
            let shown = div().id(label).max_w(px(FILE_W)).truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(name).when(!chosen.is_empty(), |d| d.tooltip(tip(chosen.clone())));
            let pick = ui_button(SharedString::from(format!("certificate-pick-{label}")), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("folder", icon::MD)).child("Choose file").on_click(cx.listener(move |this, _, _, cx| this.pick_certificate_file(slot, cx)));
            rows.push(ui_setting_row(label, Some(note.into()), h_flex().gap(space::MD).child(shown).child(pick), cx).into_any_element());
        }
        let agents = Switch::new("certificate-agents-new").checked(form.draft.allow_agents).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.certificates.form.draft.allow_agents = *on;
            cx.notify();
        }));
        rows.push(ui_setting_row("Key password", Some("Stored encrypted for your Windows user".into()), field(&form.password), cx).into_any_element());
        rows.push(ui_setting_row("Agents may use this certificate", Some("AI chat, MCP agents and schedules. Your own sends always use it".into()), agents, cx).into_any_element());
        let save = ui_button("certificate-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save").on_click(cx.listener(|this, _, window, cx| this.save_certificate(window, cx)));
        let back = back_row("certificate-back", "Add host", cx, |this: &mut Self, window, cx| {
            this.certificates.form.clear(window, cx);
            this.certificates.adding = false;
            cx.notify();
        });
        v_flex().w_full().gap(space::LG).child(back).child(ui_setting_group(None, rows, cx)).children(form.problem.clone().map(|why| row_line(why, tk.danger))).child(h_flex().justify_end().child(save))
    }
}
