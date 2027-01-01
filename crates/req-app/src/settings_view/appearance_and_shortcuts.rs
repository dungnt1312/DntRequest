//! Settings > Appearance (theme and font size, applied live) and Settings > Shortcuts (every shortcut, for reference).

use super::{SettingsEvent, SettingsView};
use crate::app_commands::reference_groups;
use crate::design_tokens::{THEME_SWITCH_ENABLED, space, text_size};
use crate::mcp_manager_view::manager_widgets::segmented;
use crate::ui::ui_keycaps::key_caps;
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use gpui_kit::component::v_flex;
use gpui_kit::*;

impl SettingsView {
    pub(super) fn appearance(&self, cx: &mut Context<Self>) -> Div {
        let mut rows = Vec::new();
        if THEME_SWITCH_ENABLED {
            let theme = segmented(
                "settings-theme",
                vec![("Dark".into(), self.dark), ("Light".into(), !self.dark)],
                |this: &mut Self, index, _, cx| {
                    this.dark = index == 0;
                    cx.emit(SettingsEvent::SetDark(this.dark));
                    cx.notify();
                },
                cx,
            );
            rows.push(ui_setting_row("Theme", None, theme, cx).into_any_element());
        }
        let sizes = segmented(
            "settings-font",
            text_size::SCALES.iter().map(|(scale, label)| ((*label).into(), (self.font_scale - scale).abs() < 0.01)).collect(),
            |this: &mut Self, index, _, cx| {
                this.font_scale = text_size::SCALES[index].0;
                cx.emit(SettingsEvent::SetFontScale(this.font_scale));
                cx.notify();
            },
            cx,
        );
        rows.push(ui_setting_row("Font size", None, sizes, cx).into_any_element());
        ui_setting_group(None, rows, cx)
    }

    /// The same list as the cheat sheet, read from the command registry.
    pub(super) fn shortcuts(&self, cx: &mut Context<Self>) -> Div {
        v_flex().w_full().gap(super::settings_frame::GROUP_GAP).children(reference_groups("").into_iter().map(|group| {
            let rows = group.rows.into_iter().map(|row| {
                let keys = v_flex().items_end().gap(space::XS).children(row.shortcuts.iter().map(|chord| key_caps(chord, cx)));
                ui_setting_row(row.title, None, keys, cx).into_any_element()
            });
            ui_setting_group(Some(group.category.label()), rows.collect(), cx)
        }))
    }
}
