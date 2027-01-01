//! Settings > Storage: the data folder, how many days and megabytes of the request log are kept, and the backup of the
//! secrets (`secret_backup`).

use super::self_saving_field::{SelfSavingField, is_left};
use super::settings_frame::GROUP_GAP;
use super::{SettingsEvent, SettingsView};
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_toolbar::tip;
use crate::ui_prefs::{LOG_MAX_MB_LIMITS, RETENTION_DAYS_LIMITS, UiPrefs};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::ops::RangeInclusive;

pub(super) struct RetentionFields {
    days: SelfSavingField,
    max_mb: SelfSavingField,
    stored: (u32, u32),
}

/// A whole number within `limits`, or the message to show.
fn parse_setting(text: &str, what: &str, limits: &RangeInclusive<u32>) -> Result<u32, String> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| limits.contains(n))
        .ok_or_else(|| format!("Not saved. {what} must be a whole number from {} to {}.", limits.start(), limits.end()))
}

impl RetentionFields {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> Self {
        let fields = Self { days: SelfSavingField::new("30", window, cx), max_mb: SelfSavingField::new("500", window, cx), stored: (0, 0) };
        for field in [&fields.days, &fields.max_mb] {
            cx.subscribe_in(&field.input, window, |this, _, event, window, cx| {
                if is_left(event) {
                    this.leave_retention_fields(window, cx);
                }
            })
            .detach();
        }
        fields
    }

    pub fn load(&mut self, window: &mut Window, cx: &mut App) {
        let prefs = UiPrefs::load();
        self.stored = (prefs.retention_days(), prefs.max_log_mb());
        self.days.show(self.stored.0.to_string(), window, cx);
        self.max_mb.show(self.stored.1.to_string(), window, cx);
    }

    pub fn is_refused(&self) -> bool {
        self.days.is_refused() || self.max_mb.is_refused()
    }

    pub fn take_back(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.days.take_back(window, cx) || self.max_mb.take_back(window, cx)
    }
}

impl SettingsView {
    /// Each number by itself: one that is refused does not keep the other from being stored.
    pub(super) fn leave_retention_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = &mut self.retention;
        let days = fields.days.leave(cx, |text| parse_setting(text, "Days", &RETENTION_DAYS_LIMITS));
        let max_mb = fields.max_mb.leave(cx, |text| parse_setting(text, "Size", &LOG_MAX_MB_LIMITS));
        if fields.days.is_refused() || fields.max_mb.is_refused() {
            self.forget_saved();
        }
        let fields = &mut self.retention;
        let next = (days.unwrap_or(fields.stored.0), max_mb.unwrap_or(fields.stored.1));
        if let Some(days) = days {
            fields.days.show(days.to_string(), window, cx);
        }
        if let Some(max_mb) = max_mb {
            fields.max_mb.show(max_mb.to_string(), window, cx);
        }
        if next != fields.stored {
            fields.stored = next;
            cx.emit(SettingsEvent::RetentionSaved(next.0, next.1));
        }
        cx.notify();
    }

    pub(super) fn storage(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let dir = req_core::app_paths::app_data_dir();
        let shown = dir.display().to_string();
        let open = ui_button("settings-open-data", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("folder", icon::MD)).child("Open folder").tooltip(tip(shown)).on_click(move |_, _, cx| cx.open_with_system(&dir));
        let number = |field: &SelfSavingField, unit: &'static str| h_flex().gap(space::MD).child(div().w(px(80.)).child(field.field(cx))).child(div().w(px(32.)).text_color(tk.text_secondary).child(unit));
        let rows = vec![
            ui_setting_row("Data folder", Some("Settings, request log, chat history".into()), open, cx).into_any_element(),
            ui_setting_row("Keep the request log for", None, number(&self.retention.days, "days"), cx).children(self.retention.days.problem(cx)).into_any_element(),
            ui_setting_row("Largest request log", Some("Oldest entries go first".into()), number(&self.retention.max_mb, "MB"), cx).children(self.retention.max_mb.problem(cx)).into_any_element(),
        ];
        v_flex().w_full().gap(GROUP_GAP).child(ui_setting_group(None, rows, cx)).child(self.secret_backup(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_setting;

    #[test]
    fn only_whole_numbers_inside_the_limits() {
        assert_eq!(parse_setting(" 30 ", "Days", &(1..=3650)), Ok(30));
        for bad in ["0", "3651", "-1", "1.5", "", "ten"] {
            assert!(parse_setting(bad, "Days", &(1..=3650)).is_err(), "{bad}");
        }
    }
}
