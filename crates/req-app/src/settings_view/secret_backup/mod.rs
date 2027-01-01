//! Settings > Storage > "Secrets backup": the two rows and their dialogs. Only a click of the user opens them; the work is
//! done by `req_core::secret_backup` and `secret_backup_restore`. The dialogs stand where those about profiles do, over Settings.

mod backup_dialog;
mod restore_dialog;

use super::{SettingsEvent, SettingsView};
use crate::app_root::AppRoot;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::tip;
use backup_dialog::BackupDialog;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::secret_backup::BACKUP_EXTENSION;
use req_core::workspace_store::Workspace;
use restore_dialog::RestoreDialog;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SecretBackupRequest {
    BackUp,
    Restore,
}

/// Long enough to read how much was restored and what is left to do.
const TOAST_STAYS: Duration = Duration::from_secs(12);

/// The name the save dialog starts with.
fn file_name(ws: &Workspace) -> String {
    let project = ws.root().file_name().map_or_else(|| "secrets".into(), |name| name.to_string_lossy().into_owned());
    format!("{project}.{BACKUP_EXTENSION}")
}

fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(text.into())
}

/// Which project the dialog is about: `lead` with its name and `tail`, and its whole path on one line below.
fn project_line(lead: &str, tail: &str, ws: &Workspace, cx: &App) -> Div {
    let path = ws.root().display().to_string();
    let name = ws.root().file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
    let whole = caption(path.clone(), cx).id("secrets-project").truncate().tooltip(tip(path));
    v_flex().gap(space::XXS).child(div().child(format!("{lead} {name}{tail}"))).child(whole)
}

impl SettingsView {
    pub(super) fn secret_backup(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, icon_name: &'static str, label: &'static str, request: SecretBackupRequest| {
            ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon(icon_name, icon::MD)).child(label).on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::SecretBackup(request))))
        };
        let rows = vec![
            ui_setting_row("Back up secrets", Some("One file with a password, for another computer or a new Windows".into()), button("secrets-back-up", "lock", "Back up...", SecretBackupRequest::BackUp), cx).into_any_element(),
            ui_setting_row("Restore secrets", Some("Fills in what is missing here; what you have stays".into()), button("secrets-restore", "import", "Restore...", SecretBackupRequest::Restore), cx).into_any_element(),
        ];
        ui_setting_group(Some("Secrets backup"), rows, cx)
    }
}

impl AppRoot {
    /// For the project of the panel that has the focus; the dialog names it.
    pub(crate) fn open_secret_backup(&mut self, request: SecretBackupRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workbench().read(cx).workspace() else {
            return ui_toast::show(Toast::info("Open a project first."), cx);
        };
        match request {
            SecretBackupRequest::BackUp => {
                let dialog = cx.new(|cx| BackupDialog::new(ws, window, cx));
                self.show_profile_dialog(dialog, window, cx);
            }
            SecretBackupRequest::Restore => {
                let dialog = cx.new(|cx| RestoreDialog::new(ws, window, cx));
                self.show_profile_dialog(dialog, window, cx);
            }
        }
    }
}
