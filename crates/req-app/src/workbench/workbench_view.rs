//! Puts the workbench together: tab strip, context bar, URL bar, the request | response split and the layers on
//! top (menus, hover card, suggestions, modals).

use super::{PanelPlace, Workbench};
use crate::design_tokens::{space, tokens};
use crate::ui::ui_badges::Tone;
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl Workbench {
    /// Brings the chips of the visible inputs and the marks of the body up to date.
    fn decorate_active(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let id = tab.id;
        for input in tab.visible_inputs() {
            super::variables::decorate(&input, cx);
        }
        let Some(tab) = self.active_tab().filter(|t| !t.body_marked) else { return };
        let (body, marks) = (tab.body.clone(), tab.body_marks.clone());
        self.mark_body(&body, &marks, cx);
        if let Some(tab) = self.tab_mut(id) {
            tab.body_marked = true;
        }
    }

    /// The window is named after what is in front.
    fn follow_title(&mut self, window: &mut Window, cx: &App) {
        if self.place == PanelPlace::Other {
            return;
        }
        let name = self.active_tab().map(|t| t.title()).or_else(|| self.active_settings_tab().map(|t| t.window_name()));
        let profile = crate::profiles::profiles_state::get(cx).badge().map(|(name, _)| name);
        let title = crate::single_instance_guard::window_title(name.as_deref(), profile.as_deref());
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_title(window, cx);
        self.decorate_active(cx);
        self.follow_oauth(window, cx);
        if let Some(tab) = self.active_settings_tab() {
            tab.fit(self.size.0, cx);
        }
        let tk = tokens(cx);
        let body = match self.active_tab() {
            None if self.active_settings_tab().is_some() => div().size_full().children(self.active_settings_tab().map(|tab| tab.element())),
            None => self.render_welcome(cx),
            Some(tab) => {
                let stale = tab.changed_on_disk.then(|| ui_feedback(Tone::Warning, None, "This file changed on disk (edited by AI or another program) while you had unsaved edits. Saving will overwrite the version on disk.", None, cx));
                let sections = div().size_full().px(space::LG).child(self.render_sections(tab, cx)).into_any_element();
                let response = div().size_full().child(self.render_response(tab, cx)).into_any_element();
                v_flex()
                    .size_full()
                    .child(v_flex().flex_none().gap(space::MD).px(space::LG).pt(space::MD).pb(space::XS).children(stale).child(self.render_request_line(tab, cx)))
                    .child(div().flex_1().min_h_0().child(self.render_split(sections, response, cx)))
            }
        };
        let root = v_flex()
            .id("workbench")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .text_color(tk.text)
            .when(!self.is_empty() || self.place != PanelPlace::Only, |d| d.child(self.render_tab_strip(cx)))
            .child(self.render_context_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(self.render_hover_card(cx))
            .children(self.render_suggestions(cx))
            .children(self.render_modal(cx));
        self.on_suggest_keys(root, cx)
    }
}
