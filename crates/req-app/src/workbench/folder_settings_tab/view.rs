//! How the settings of a folder look: a row of tabs and one page below. Inside the settings of a collection only the
//! page is drawn.

use super::super::docs_section::docs_editor;
use super::super::hook_pane::hooks_label;
use super::super::settings_page::{PAGE_W, WIDE_PAGE_W, caption, page, section, text_cell};
use super::super::settings_part::SettingsPart;
use super::super::settings_strip::settings_strip;
use super::super::variables::decorate;
use super::{FolderSettingsView, Table};
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, space, tokens};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;

/// A field whose `{{variables}}` stand out.
pub(super) fn variable_cell(input: &Entity<InputState>, cx: &mut App) -> Input {
    decorate(input, cx);
    text_cell(input, None, cx).token(|context, _, cx| div().h(context.line_height()).max_w(context.available_width()).overflow_hidden().whitespace_nowrap().text_color(tokens(cx).accent_text).child(context.token().label().clone()))
}

impl FolderSettingsView {
    pub(super) fn is_collection(&self) -> bool {
        self.path.parent().is_none()
    }

    /// The panel is `width` wide, or the place in it.
    pub(crate) fn fit(&mut self, width: f32, cx: &mut Context<Self>) {
        self.width = width;
        let page = width.min(WIDE_PAGE_W + 2. * f32::from(space::XL)) - 2. * f32::from(space::XL);
        self.hooks.update(cx, |hooks, cx| hooks.set_width(page, cx));
    }

    pub(super) fn is_narrow(&self) -> bool {
        self.width < EDITOR_PANEL_NARROW_W
    }

    fn render_base_url(&self, cx: &mut Context<Self>) -> Div {
        let muted = tokens(cx).text_secondary;
        let parent_url = self.inherited.base_url.as_ref().map(|base| caption(format!("Empty: {} from folder {}", base.value, base.folder), muted));
        section("Base URL", "Put before request URLs that start with \"/\".", cx).child(variable_cell(&self.inputs.base_url, cx)).children(parent_url)
    }

    fn render_docs(&self, cx: &mut Context<Self>) -> Div {
        let docs = docs_editor(cx.entity_id().as_u64() as usize, &self.inputs.docs, self.docs_preview, cx, |this: &mut Self, preview, _| this.docs_preview = preview);
        let note = caption("Notes in Markdown. Agents can read them; they are never sent.", tokens(cx).text_secondary);
        div().size_full().p(space::XL).child(v_flex().size_full().max_w(px(PAGE_W)).gap(space::MD).child(note).child(div().flex_1().min_h_0().child(docs)))
    }

    fn render_part(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.part {
            SettingsPart::Docs => self.render_docs(cx).into_any_element(),
            SettingsPart::Hooks => page("folder-hooks", WIDE_PAGE_W, vec![self.hooks.clone().into_any_element()]).into_any_element(),
            // Beside the list of environments, like one of them.
            SettingsPart::Variables if self.is_collection() => div().id("shared-variables").size_full().overflow_y_scroll().px(space::XL).py(space::LG).child(self.render_table(Table::Variables, cx)).into_any_element(),
            SettingsPart::Variables => page("folder-variables", PAGE_W, vec![self.render_table(Table::Variables, cx).into_any_element()]).into_any_element(),
            _ => {
                let sections = vec![self.render_base_url(cx).into_any_element(), self.render_auth(cx).into_any_element(), self.render_table(Table::Headers, cx).into_any_element()];
                page("folder-defaults", PAGE_W, sections).into_any_element()
            }
        }
    }
}

impl Render for FolderSettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.error.clone().map(|e| div().flex_none().px(space::XL).py(space::SM).text_color(tokens(cx).danger).child(e));
        let strip = (!self.is_collection()).then(|| {
            let labels = SettingsPart::OF_FOLDER.map(|(part, label)| (part, if part == SettingsPart::Hooks { hooks_label(&self.hooks, cx) } else { label.to_string() }));
            settings_strip(labels.into(), self.part, self.width, self.menu.is_some(), &self.save, cx)
        });
        v_flex().size_full().children(strip).children(error).child(div().flex_1().min_h_0().child(self.render_part(cx))).children(self.menu.as_ref().map(|(menu, _)| menu.clone()))
    }
}