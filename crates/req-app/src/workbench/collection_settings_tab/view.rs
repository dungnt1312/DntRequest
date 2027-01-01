//! The row of tabs of the collection settings and which page is below it.

use super::super::hook_pane::hooks_label;
use super::super::settings_page::{PAGE_W, page};
use super::super::settings_part::SettingsPart;
use super::super::settings_saved::SaveState;
use super::super::settings_strip::{SettingsTabs, settings_strip};
use super::CollectionSettingsView;
use super::environment_list::LIST_W;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, space, tokens};
use crate::ui::ui_context_menu::OpenMenu;
use gpui_kit::component::v_flex;
use gpui_kit::*;

impl SettingsTabs for CollectionSettingsView {
    fn show_part(&mut self, part: SettingsPart, _: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(part, cx);
    }

    fn tabs_menu(&mut self) -> &mut OpenMenu {
        &mut self.menu
    }
}

impl CollectionSettingsView {
    /// The view of the folder draws one of its parts wherever it is shown.
    pub(super) fn turn_to(&mut self, part: SettingsPart, cx: &mut Context<Self>) {
        self.part = part.in_collection();
        let shared = if self.part == SettingsPart::Environments { SettingsPart::Variables } else { self.part };
        self.shared.update(cx, |view, cx| view.show(shared, cx));
        cx.notify();
    }

    /// Somebody opened the settings for this: "All environments" and one environment are both in the first tab.
    pub(crate) fn show(&mut self, part: SettingsPart, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(part, cx);
        match part {
            SettingsPart::Variables => self.choose_all(cx),
            SettingsPart::Environments if self.editor.is_none() => self.edit_first(None, window, cx),
            _ => {}
        }
    }

    pub(crate) fn fit(&mut self, width: f32, cx: &mut Context<Self>) {
        self.width = width;
        // Beside the list there is less.
        let beside = self.part == SettingsPart::Environments && !self.is_narrow();
        self.shared.update(cx, |shared, cx| shared.fit(if beside { width - LIST_W } else { width }, cx));
    }

    /// What is still waiting for the pause after typing.
    pub(crate) fn save_all(&mut self, cx: &mut Context<Self>) {
        self.save_now(cx);
        self.shared.update(cx, |shared, cx| shared.save_now(cx));
    }

    /// Of everything in the tab.
    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        let rows = self.editor.as_ref().map(|editor| editor.save.clone()).unwrap_or_default();
        let elsewhere = if self.unsaved.is_empty() { SaveState::Untouched } else { SaveState::Waiting };
        self.save.clone().and(rows).and(elsewhere).and(self.shared.read(cx).save.clone())
    }

    pub(super) fn is_narrow(&self) -> bool {
        self.width < EDITOR_PANEL_NARROW_W
    }

    #[cfg(test)]
    pub(crate) fn part(&self) -> SettingsPart {
        self.part
    }

    fn render_access(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sections = [Some(self.render_policies(cx)), Some(self.render_hosts(cx)), self.render_blocked(cx)];
        page("collection-access", PAGE_W, sections.into_iter().flatten().map(IntoElement::into_any_element).collect())
    }
}

impl Render for CollectionSettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone().map(|e| div().flex_none().px(space::XL).py(space::SM).text_color(tokens(cx).danger).child(e));
        let labels = SettingsPart::OF_COLLECTION.map(|(part, label)| (part, if part == SettingsPart::Hooks { hooks_label(&self.hooks, cx) } else { label.to_string() }));
        let saved = self.save_state(cx);
        let strip = settings_strip(labels.into(), self.part, self.width, self.menu.is_some(), &saved, cx);
        let content = match self.part {
            SettingsPart::Environments => self.render_environments(cx).into_any_element(),
            SettingsPart::Access => self.render_access(cx).into_any_element(),
            SettingsPart::General => self.render_general(cx).into_any_element(),
            _ => self.shared.clone().into_any_element(),
        };
        v_flex().size_full().child(strip).children(error).child(div().flex_1().min_h_0().child(content)).children(self.menu.as_ref().map(|(menu, _)| menu.clone()))
    }
}
