//! The first tab: the list of environments and, beside it, the variables or cookies of the chosen one.

use super::super::settings_page::{caption, heading, question};
use super::CollectionSettingsView;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, icon, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_toolbar::{menu_button, segment, segments, toolbar_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Showing {
    #[default]
    Variables,
    Cookies,
}

const VIEW_AS_AGENT: &str = "View as agent";
const BACK: &str = "Back to my view";

impl CollectionSettingsView {
    /// What the collection has for all its environments.
    pub(super) fn choose_all(&mut self, cx: &mut Context<Self>) {
        self.save_now(cx);
        self.put_away(cx);
        (self.command, self.prompt, self.confirm_delete) = (None, None, None);
        self.all = true;
        self.reload_cookies();
        cx.notify();
    }

    fn render_showing(&self, cx: &mut Context<Self>) -> Div {
        let part = |id: &'static str, label: &'static str, showing: Showing, cx: &mut Context<Self>| {
            segment(id, label, self.showing == showing, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.showing = showing;
                cx.notify();
            }))
        };
        segments(cx).child(part("env-variables", "Variables", Showing::Variables, cx)).child(part("env-cookies", "Cookies", Showing::Cookies, cx))
    }

    fn open_environment_menu(&mut self, name: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        let (rename, duplicate, default, delete) = (name.to_string(), name.to_string(), name.to_string(), name.to_string());
        let is_default = self.default_environment.as_deref() == Some(name);
        let production = self.policies.get(name).is_some_and(|(production, _)| *production);
        let items = vec![
            MenuItem::of(&view, "Rename", move |this, window, cx| this.open_name_box(Some(rename.clone()), window, cx)),
            MenuItem::of(&view, "Duplicate", move |this, window, cx| this.duplicate(&duplicate, window, cx)),
            MenuItem::of(&view, if is_default { "Is the default" } else { "Make default" }, move |this, _, cx| this.make_default(default.clone(), cx)).disabled(is_default),
            MenuItem::of(&view, if production { "Not production" } else { "Mark as production" }, move |this, _, cx| this.set_production(!production, cx)),
            MenuItem::Separator,
            MenuItem::of(&view, "Delete", move |this, _, cx| {
                this.confirm_delete = Some(delete.clone());
                this.prompt = None;
                cx.notify();
            })
            .danger(),
        ];
        open_menu(|this: &mut Self| &mut this.menu, self, MenuPlace::ending_at(at), items, window, cx);
    }

    fn render_more(&self, name: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = name.to_string();
        menu_button("env-more", "more", "Rename, duplicate, default, production, delete", self.menu.is_some(), ButtonSize::Md, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_environment_menu(&name, event.position(), window, cx)))
    }

    fn turn_view(&mut self, cx: &mut Context<Self>) {
        self.as_agent = !self.as_agent;
        self.refresh_preview();
        cx.notify();
    }

    /// The name with the controls of the environment, in one row or in two.
    fn render_header(&self, name: Option<&str>, cx: &mut Context<Self>) -> Div {
        let more = name.map(|name| self.render_more(name, cx));
        let label = if self.as_agent { BACK } else { VIEW_AS_AGENT };
        // Also beside the list there may be no room for the words.
        let agent = name.map(|_| {
            let button = if self.environment_width() < EDITOR_PANEL_NARROW_W {
                toolbar_button("env-as-agent", "bot", label, ButtonSize::Md, cx).when(self.as_agent, |d| d.bg(tokens(cx).selected))
            } else {
                ui_button("env-as-agent", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("bot", icon::MD)).child(label)
            };
            button.on_click(cx.listener(|this, _, _, cx| this.turn_view(cx)))
        });
        if self.is_narrow() {
            let first = h_flex().gap(space::MD).items_center().child(self.render_environment_picker(cx)).child(div().flex_1()).children(agent).children(more);
            return v_flex().flex_none().gap(space::LG).child(first).children(name.map(|_| h_flex().child(self.render_showing(cx))));
        }
        h_flex().flex_none().flex_wrap().gap(space::MD).items_center().child(div().flex_1().min_w(px(80.)).child(heading(name.unwrap_or("No environment").to_string(), cx))).child(self.render_showing(cx)).children(agent).children(more)
    }

    fn render_delete_environment(&self, name: &str, cx: &mut Context<Self>) -> Option<Div> {
        let asked = self.confirm_delete.as_ref().filter(|asked| *asked == name)?.clone();
        let text = format!("Delete {asked} and its secret values? This can't be undone.");
        let button = |id: &'static str, label: &'static str, variant: ButtonVariant| ui_button(id, variant, ButtonSize::Sm, false, false, cx).child(label);
        let keep = button("env-delete-no", "Cancel", ButtonVariant::Secondary).on_click(cx.listener(|this, _, _, cx| {
            this.confirm_delete = None;
            cx.notify();
        }));
        let delete = button("env-delete-yes", "Delete", ButtonVariant::Danger).on_click(cx.listener(move |this, _, window, cx| this.delete_environment(&asked, window, cx)));
        Some(question(text, vec![keep, delete], cx))
    }

    /// Right of the list, or the whole tab.
    fn render_environment(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = self.editor.as_ref().map(|e| e.name.clone());
        let name = name.as_deref();
        let column = v_flex().id("settings-environment").size_full().overflow_y_scroll().px(space::XL).py(space::LG).gap(space::LG).child(self.render_header(name, cx));
        // Beside the list the box is there.
        let column = column.children(self.is_narrow().then(|| self.render_name_box(cx)).flatten()).children(name.and_then(|name| self.render_delete_environment(name, cx)));
        let column = column.children((self.as_agent && name.is_some()).then(|| caption("What an AI agent can read. Secrets stay on this computer.", tokens(cx).text_secondary)));
        match self.showing {
            Showing::Cookies => column.child(self.render_cookies(cx)),
            Showing::Variables if self.as_agent => column.child(self.render_agent_view(cx)),
            Showing::Variables => column.child(self.render_variables(cx)),
        }
    }

    pub(super) fn render_environments(&self, cx: &mut Context<Self>) -> Div {
        // Without any environment there may still be cookies.
        let cookies = self.names.is_empty() && self.showing == Showing::Cookies;
        let content = if self.editor.is_some() || cookies {
            self.render_environment(cx).into_any_element()
        } else {
            let above = v_flex().flex_none().px(space::XL).pt(space::LG).gap(space::LG);
            let above = match (self.is_narrow(), self.names.is_empty()) {
                (true, _) => Some(above.child(self.render_header(None, cx)).children(self.names.is_empty().then(|| h_flex().child(self.render_showing(cx)))).children(self.render_name_box(cx))),
                (false, true) => Some(above.child(h_flex().child(self.render_showing(cx)))),
                (false, false) => None,
            };
            v_flex().size_full().children(above).child(div().flex_1().min_h_0().child(self.shared.clone())).into_any_element()
        };
        let list = (!self.is_narrow()).then(|| self.render_environment_list(cx));
        div().flex().size_full().children(list).child(div().flex_1().min_w_0().h_full().child(content))
    }
}
