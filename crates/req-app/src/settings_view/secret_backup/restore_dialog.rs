//! "Restore secrets": the file and its password, then each collection in it with what would be filled in, and a tick.

use super::{TOAST_STAYS, caption, file_name, project_line};
use crate::design_tokens::{icon, radius, space, tokens};
use crate::offscreen_capture_mode::pick_file;
use crate::profiles::profile_actions::DialogEnd;
use crate::settings_view::self_saving_field::row_line;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::secret_backup::Password;
use req_core::secret_backup_restore::{BackupRow, SecretBackup};
use req_core::workspace_store::Workspace;
use std::path::PathBuf;
use std::sync::Arc;

/// The list scrolls inside the dialog, so that its buttons stay in sight.
const LIST_MAX_H: f32 = 380.;

/// The backup once its password was right.
struct Preview {
    backup: Arc<SecretBackup>,
    ticked: Vec<bool>,
}

impl Preview {
    fn chosen(&self) -> Vec<usize> {
        self.ticked.iter().enumerate().filter_map(|(index, ticked)| ticked.then_some(index)).collect()
    }
}

pub(super) struct RestoreDialog {
    ws: Workspace,
    file: Option<PathBuf>,
    password: Entity<InputState>,
    preview: Option<Preview>,
    /// Holds the keyboard once the password field is gone.
    focus: FocusHandle,
    /// While a file is chosen, opened or restored: a second press does nothing.
    busy: bool,
    error: Option<SharedString>,
    _typing: Subscription,
}

impl EventEmitter<DialogEnd> for RestoreDialog {}

impl RestoreDialog {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| InputState::new(window, cx).placeholder("Password of the backup").masked(true));
        password.update(cx, |state, cx| state.focus(window, cx));
        let _typing = cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.open(window, cx),
            InputEvent::Change => {
                this.error = None;
                cx.notify();
            }
            _ => {}
        });
        Self { ws, file: None, password, preview: None, focus: cx.focus_handle(), busy: false, error: None, _typing }
    }

    fn choose_file(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let picked = pick_file("Choose a secrets backup", &file_name(&self.ws), cx);
        cx.spawn(async move |this, cx| {
            let file = picked.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                if file.is_some() {
                    (this.file, this.error) = (file, None);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.preview.is_some() {
            return;
        }
        let Some(file) = self.file.clone() else {
            self.error = Some("Choose the backup file first.".into());
            return cx.notify();
        };
        self.busy = true;
        self.error = None;
        let (ws, password) = (self.ws.clone(), Password::new(self.password.read(cx).value().to_string()));
        let task = cx.background_spawn(async move { SecretBackup::open(&ws, &file, &password) });
        cx.spawn_in(window, async move |this, cx| {
            let opened = task.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match opened {
                    Ok(backup) => {
                        this.password.update(cx, |state, cx| state.set_value("", window, cx));
                        let ticked = backup.rows().iter().map(BackupRow::ticked_at_first).collect();
                        (this.preview, this.error) = (Some(Preview { backup: Arc::new(backup), ticked }), None);
                        window.focus(&this.focus, cx);
                    }
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.preview.as_ref().filter(|_| !self.busy) else { return };
        let (backup, chosen) = (preview.backup.clone(), preview.chosen());
        if chosen.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        let task = cx.background_spawn(async move {
            let result = backup.restore(&chosen);
            let again = (!result.changed.is_empty()).then(|| backup.looked_at_again());
            (result, again)
        });
        cx.spawn(async move |this, cx| {
            let (result, again) = task.await;
            if let Some(again) = again {
                // Nothing is ticked: what changed has to be read first.
                let shown = this.update(cx, |this, cx| {
                    let ticked = vec![false; again.rows().len()];
                    (this.busy, this.error, this.preview) = (false, Some(result.text().into()), Some(Preview { backup: Arc::new(again), ticked }));
                    cx.notify();
                });
                if shown.is_err() {
                    cx.update(|cx| ui_toast::show(Toast::error(result.text()), cx));
                }
                return;
            }
            let toast = if result.failed.is_empty() { Toast::success(result.text()).lasting(TOAST_STAYS) } else { Toast::error(result.text()) };
            // Also when the dialog was closed meanwhile: the secrets are restored all the same.
            cx.update(|cx| ui_toast::show(toast, cx));
            this.update(cx, |_, cx| cx.emit(DialogEnd::Cancelled)).ok();
        })
        .detach();
        cx.notify();
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(preview) = self.preview.as_mut().filter(|preview| !self.busy && preview.backup.rows()[index].may_tick()) {
            preview.ticked[index] = !preview.ticked[index];
            cx.notify();
        }
    }

    fn file_step(&self, cx: &mut Context<Self>) -> Div {
        let shown = self.file.as_ref().map_or_else(|| "No file chosen".to_string(), |file| file.display().to_string());
        let pick = ui_button("secrets-restore-pick", ButtonVariant::Secondary, ButtonSize::Md, false, self.busy, cx).child(button_icon("folder", icon::MD)).child("Choose file").on_click(cx.listener(|this, _, _, cx| this.choose_file(cx)));
        let field = ui_field_refused(ui_text_field(Input::new(&self.password).disabled(self.busy), ButtonSize::Md, cx), self.error.is_some(), cx);
        v_flex()
            .gap(space::LG)
            .child(caption("Only what is missing is filled in. What you approved on the other computer (hooks, captures, panels, scheduled checks) is not part of a backup.", cx))
            .child(h_flex().gap(space::MD).child(pick).child(caption(shown, cx).flex_1().min_w_0().truncate()))
            .child(v_flex().gap(space::SM).child(div().font_weight(FontWeight::MEDIUM).child("Password")).child(div().child(field)))
    }

    fn row(&self, index: usize, row: &BackupRow, ticked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let folder = row.folder.as_ref().map(|folder| caption(format!("Folder: {}", self.ws.root().join(folder).display()), cx));
        let warning = row.warning().map(|warning| row_line(warning, tk.warning));
        let text = v_flex().flex_1().min_w_0().gap(space::XXS).child(div().font_weight(FontWeight::SEMIBOLD).child(row.name.clone())).children(folder).children(warning).children(row.lines().into_iter().map(|line| caption(line, cx)));
        h_flex()
            .id(("secrets-restore-row", index))
            .flex_none()
            .items_start()
            .gap(space::LG)
            .p(space::MD)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.divider)
            .when(ticked, |d| d.bg(tk.selected))
            .child(Checkbox::new(("secrets-restore-tick", index)).checked(ticked).disabled(self.busy || !row.may_tick()).on_click(cx.listener(move |this, _: &bool, _, cx| this.toggle(index, cx))))
            .child(text)
    }

    fn preview_step(&self, preview: &Preview, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows: Vec<_> = preview.backup.rows().iter().enumerate().map(|(index, row)| self.row(index, row, preview.ticked[index], cx)).collect();
        v_flex().id("secrets-restore-rows").flex_none().max_h(px(LIST_MAX_H)).overflow_y_scroll().gap(space::SM).children(rows)
    }
}

impl Render for RestoreDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (step, label, ready) = match &self.preview {
            None => (self.file_step(cx).into_any_element(), if self.busy { "Opening..." } else { "Open backup" }.to_string(), !self.busy),
            Some(preview) => {
                let count = preview.chosen().len();
                (self.preview_step(preview, cx).into_any_element(), if self.busy { "Restoring...".into() } else { format!("Restore selected ({count})") }, !self.busy && count > 0)
            }
        };
        let focused = tokens(cx).accent_text;
        let panel = modal_panel("secrets-restore-dialog", ModalSize::Medium, cx)
            .max_w(px(600.))
            .p(space::XXL)
            .gap(space::LG)
            .track_focus(&self.focus)
            .child(modal_title("Restore secrets"))
            .child(project_line("Into the collections of", "", &self.ws, cx))
            .child(step)
            .children(self.error.clone().map(|error| row_line(error, tokens(cx).danger)))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("secrets-restore-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEnd::Cancelled))))
                    // Enter presses it only after Tab has moved there: the one that sent the password must not answer a list
                    // nobody has read. An id per step, so that the focus does not carry over either.
                    .child(ui_button(if self.preview.is_some() { "secrets-restore-go" } else { "secrets-restore-open" }, ButtonVariant::Primary, ButtonSize::Md, false, !ready, cx).tab_index(0).focus_visible(move |s| s.border_color(focused)).child(button_icon("check", icon::MD)).child(label).on_click(cx.listener(|this, _, window, cx| {
                        if this.preview.is_some() { this.restore(cx) } else { this.open(window, cx) }
                    }))),
            );
        modal_layer("secrets-restore-scrim", cx).child(panel)
    }
}
