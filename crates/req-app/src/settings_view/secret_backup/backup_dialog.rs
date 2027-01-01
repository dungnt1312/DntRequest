//! "Back up secrets": what the file holds and what it does not, its password typed twice, then the save dialog.

use super::{TOAST_STAYS, caption, file_name, project_line};
use crate::design_tokens::{icon, space, tokens};
use crate::offscreen_capture_mode::pick_new_path;
use crate::profiles::profile_actions::DialogEnd;
use crate::settings_view::self_saving_field::row_line;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::app_paths::documents_dir;
use req_core::secret_backup::{BackupScope, Password, backup_scope, password_problem, write_secret_backup};
use req_core::workspace_store::Workspace;

const INCLUDED: &str = "In the file: secret values, OAuth 2 sign-ins, secret commands, allowed hosts, and which environments are production and who can send.";
const NOT_INCLUDED: &str = "Not in the file: what you approved (hooks, captures, panels, scheduled checks), the exception for hosts without a valid certificate, the AI provider key, MCP connections, client certificates, cookies. Collections are files of their own: copy their folders too.";
const NO_WAY_BACK: &str = "Nobody can open the file without the password, and it is not stored anywhere.";

pub(super) struct BackupDialog {
    ws: Workspace,
    password: Entity<InputState>,
    repeated: Entity<InputState>,
    /// What the file will hold and what is left out, known before anything can be written.
    scope: Option<BackupScope>,
    /// From the press of the button until the file is written or the save dialog was left: a second press does nothing.
    busy: bool,
    error: Option<SharedString>,
    _typing: [Subscription; 2],
}

impl EventEmitter<DialogEnd> for BackupDialog {}

impl BackupDialog {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let [password, repeated] = ["At least 12 characters", "The same again"].map(|hint| cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(true)));
        password.update(cx, |state, cx| state.focus(window, cx));
        let _typing = [&password, &repeated].map(|field| {
            cx.subscribe_in(field, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.submit(cx),
                InputEvent::Change if this.scope.is_some() => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            })
        });
        let read = ws.clone();
        let scope = cx.background_spawn(async move { backup_scope(&read) });
        cx.spawn(async move |this, cx| {
            let scope = scope.await;
            this.update(cx, |this, cx| {
                match scope {
                    Ok(scope) => this.scope = Some(scope),
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self { ws, password, repeated, scope: None, busy: false, error: None, _typing }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        // Without a scope a vault cannot be read, and the message about it stays.
        if self.busy || self.scope.is_none() {
            return;
        }
        let (password, repeated) = (Password::new(self.password.read(cx).value().to_string()), Password::new(self.repeated.read(cx).value().to_string()));
        self.error = password_problem(&password, &repeated).map(Into::into);
        cx.notify();
        if self.error.is_some() {
            return;
        }
        self.busy = true;
        let picked = pick_new_path(&documents_dir(), &file_name(&self.ws), cx);
        let ws = self.ws.clone();
        cx.spawn(async move |this, cx| {
            let path = picked.await;
            // Left with Esc while the save dialog was open: then nothing is written.
            let Ok(path) = this.update(cx, |this, cx| {
                this.busy = path.is_some();
                cx.notify();
                path
            }) else {
                return;
            };
            let Some(path) = path else { return };
            let written = cx.background_spawn(async move { write_secret_backup(&ws, &path, &password) }).await;
            let toast = match written {
                Ok(written) => {
                    let name = written.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let skipped = written.scope.skipped_text().map(|skipped| format!(" {skipped}")).unwrap_or_default();
                    Toast::success(format!("Backed up {} to {name}.{skipped}", written.scope.text())).lasting(TOAST_STAYS)
                }
                Err(error) => {
                    let text = format!("{error:#}");
                    let shown = this.update(cx, |this, cx| {
                        (this.busy, this.error) = (false, Some(text.clone().into()));
                        cx.notify();
                    });
                    if shown.is_ok() {
                        return;
                    }
                    Toast::error(format!("Secrets were not backed up: {text}"))
                }
            };
            cx.update(|cx| ui_toast::show(toast, cx));
            this.update(cx, |_, cx| cx.emit(DialogEnd::Cancelled)).ok();
        })
        .detach();
    }
}

impl Render for BackupDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: &Entity<InputState>| v_flex().gap(space::SM).child(div().font_weight(FontWeight::MEDIUM).child(label)).child(div().child(ui_text_field(Input::new(input).disabled(self.busy), ButtonSize::Md, cx)));
        let panel = modal_panel("secrets-backup-dialog", ModalSize::Medium, cx)
            .max_w(px(500.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title("Back up secrets"))
            .child(project_line("From", &self.scope.as_ref().map(|scope| format!(": {}", scope.text())).unwrap_or_default(), &self.ws, cx))
            .children(self.scope.as_ref().and_then(BackupScope::skipped_text).map(|skipped| row_line(skipped, tokens(cx).warning)))
            .child(v_flex().gap(space::SM).child(caption(INCLUDED, cx)).child(caption(NOT_INCLUDED, cx)))
            .child(field("Password", &self.password))
            .child(field("Repeat the password", &self.repeated))
            .child(caption(NO_WAY_BACK, cx))
            .children(self.error.clone().map(|error| row_line(error, tokens(cx).danger)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("secrets-backup-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEnd::Cancelled))))
                    .child(
                        ui_button("secrets-backup-save", ButtonVariant::Primary, ButtonSize::Md, false, self.busy || self.scope.is_none(), cx)
                            .child(button_icon("lock", icon::MD))
                            .child(if self.busy { "Backing up..." } else { "Save file..." })
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            );
        modal_layer("secrets-backup-scrim", cx).child(panel)
    }
}
