//! Settings > About: the version, and where updates come from. A release build starts with the public
//! repository of the app; without a source the app never asks anybody about updates.

use super::self_saving_field::{SelfSavingField, is_left, row_line};
use super::{SettingsEvent, SettingsView};
use crate::design_tokens::{icon, tokens};
use crate::error_reports::log_folder;
use crate::single_instance_guard::APP_TITLE;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{setting_field, ui_setting_group, ui_setting_row};
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::app_update_source::parse_source;
use req_core::app_update_state::UpdateState;

pub(super) struct AboutFields {
    /// `owner/repo` of the releases, and whether one is stored.
    source: SelfSavingField,
    has_source: bool,
    /// "Check automatically" (mirror of `UpdateState::auto_check`).
    auto_check: bool,
    /// Result of the last "Check for updates": (text, ok).
    pub note: Option<(SharedString, bool)>,
    /// Why the last check failed, an automatic one included: shown whenever Settings is opened.
    pub failure: Option<SharedString>,
}

impl AboutFields {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let source = SelfSavingField::new("owner/repo", window, cx);
        cx.subscribe_in(&source.input, window, |this, _, event, window, cx| {
            if is_left(event) {
                this.leave_update_source(window, cx);
            }
        })
        .detach();
        Self { source, has_source: false, auto_check: true, note: None, failure: None }
    }

    pub fn load(&mut self, window: &mut Window, cx: &mut App) {
        let state = UpdateState::load();
        self.auto_check = state.auto_check;
        self.note = self.failure.clone().map(|text| (text, false));
        self.has_source = !state.source.is_empty();
        self.source.show(state.source, window, cx);
    }

    pub fn is_refused(&self) -> bool {
        self.source.is_refused()
    }

    pub fn take_back(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.source.take_back(window, cx)
    }
}

/// `false` = the file still says something else.
fn store_source(source: &str) -> anyhow::Result<()> {
    UpdateState::change(|state| state.set_source(source.to_string()));
    anyhow::ensure!(UpdateState::load().source == source, "Couldn't write the update settings.");
    Ok(())
}

impl SettingsView {
    /// Shows the outcome of "Check for updates" (`None` while checking).
    pub fn set_update_note(&mut self, note: Option<(SharedString, bool)>, cx: &mut Context<Self>) {
        self.about.note = note;
        cx.notify();
    }

    pub fn set_update_failure(&mut self, failure: Option<SharedString>) {
        self.about.failure = failure;
    }

    pub(super) fn leave_update_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.about.source.leave(cx, |text| parse_source(text).map_err(|err| format!("Not saved. {err:#}")));
        if self.about.source.is_refused() {
            self.forget_saved();
        }
        let Some(source) = source else { return cx.notify() };
        let result = store_source(&source);
        if result.is_ok() {
            // What the last check said was about the old source.
            (self.about.has_source, self.about.note) = (!source.is_empty(), None);
            self.about.source.show(source, window, cx);
            cx.emit(SettingsEvent::UpdateSourceSaved);
        }
        self.note_saved(result, cx);
    }

    pub(super) fn about(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let about = &self.about;
        let off = !about.has_source;
        let check = ui_button("settings-check-update", ButtonVariant::Secondary, ButtonSize::Md, false, off, cx)
            .child(button_icon("refresh", icon::MD))
            .child("Check for updates")
            .when(off, |d| d.tooltip(tip("Name an update source first")))
            .when(!off, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.about.note = Some(("Checking…".into(), true));
                    cx.emit(SettingsEvent::CheckUpdateNow);
                    cx.notify();
                }))
            });
        let auto = Switch::new("settings-auto-update").checked(about.auto_check).on_click(cx.listener(|this, on: &bool, _, cx| {
            this.about.auto_check = *on;
            cx.emit(SettingsEvent::SetAutoUpdate(*on));
            cx.notify();
        }));
        let note = about.note.clone().map(|(text, ok)| row_line(text, if ok { tk.text_secondary } else { tk.danger }));
        let logs = ui_button("settings-open-logs", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("folder", icon::MD)).child("Open folder").on_click(|_, _, cx| cx.open_with_system(&log_folder()));
        let source = setting_field(240., self.content_w).child(about.source.field(cx).font_family("Consolas"));
        let rows = vec![
            ui_setting_row(format!("{APP_TITLE} {}", env!("CARGO_PKG_VERSION")), Some("A personal API client for you and your AI agents.".into()), check, cx).children(note).into_any_element(),
            ui_setting_row("Check automatically", Some("At launch, at most once every 6 hours".into()), auto, cx).into_any_element(),
            ui_setting_row("Update source", Some("New versions are installed from here, test versions too, so name only a repository you trust. Empty: no updates.".into()), source, cx).children(about.source.problem(cx)).into_any_element(),
            ui_setting_row("Error log", Some("Errors and crashes of the app, without your data. It stays on this computer.".into()), logs, cx).into_any_element(),
        ];
        ui_setting_group(None, rows, cx)
    }
}
