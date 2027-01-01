//! The environments of the collection: a list at the left, or a button with a menu where the panel is narrow. "All
//! environments" stands first; "Default" and "Production" are marks here, set in the menu of an environment.

use super::CollectionSettingsView;
use crate::design_tokens::{DOT, control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_text_field::ui_text_field;
use crate::ui::ui_toolbar::{choice_field, tip};
use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub(super) const LIST_W: f32 = 200.;
const PICKER_W: f32 = 150.;
const ALL: &str = "All environments";
const NEW: &str = "New environment";
const UNSAVED_TIP: &str = "A variable here is not saved yet: a secret is too short, or a value has no name.";
const DEFAULT_TIP: &str = "Used by the command line, and by panels and AI agents that have not used this collection yet.";

fn row(id: SharedString, active: bool, cx: &App) -> Stateful<Div> {
    let tk = tokens(cx);
    h_flex()
        .id(id)
        .flex_none()
        .h(px(control::MD))
        .gap(space::MD)
        .items_center()
        .px(space::MD)
        .rounded(px(radius::MD))
        .cursor_pointer()
        .when(active, |d| d.bg(tk.selected).font_weight(FontWeight::SEMIBOLD))
        .when(!active, |d| d.text_color(tk.text_secondary).hover(|s| s.bg(tk.hover)))
}

impl CollectionSettingsView {
    fn is_production(&self, name: &str) -> bool {
        self.policies.get(name).is_some_and(|(production, _)| *production)
    }

    /// "Default", "Production" in red, and a dot for what is not saved: there is no room for more words.
    fn marks(&self, name: &str, cx: &App) -> Vec<AnyElement> {
        let tk = tokens(cx);
        let mark = |text: &'static str, color: Hsla| div().flex_none().text_size(px(text_size::caption())).font_weight(FontWeight::NORMAL).text_color(color).child(text);
        let default = (self.default_environment.as_deref() == Some(name)).then(|| mark("Default", tk.text_secondary).id("env-default-mark").tooltip(tip(DEFAULT_TIP)).into_any_element());
        let production = self.is_production(name).then(|| mark("Production", tk.danger).into_any_element());
        let unsaved = self.is_unsaved(name).then(|| div().id("env-unsaved-mark").flex_none().size(px(DOT)).rounded_full().bg(tk.text_secondary).tooltip(tip(UNSAVED_TIP)).into_any_element());
        default.into_iter().chain(production).chain(unsaved).collect()
    }

    pub(super) fn render_environment_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let current = self.editor.as_ref().map(|e| e.name.clone());
        let all = row("settings-env-all".into(), current.is_none(), cx).child(button_icon("profiles", icon::SM)).child(ALL).on_click(cx.listener(|this, _, _, cx| this.choose_all(cx)));
        let rows: Vec<_> = self
            .names
            .iter()
            .map(|name| {
                let target = name.clone();
                row(SharedString::from(format!("settings-env-{name}")), current.as_ref() == Some(name), cx)
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .children(self.marks(name, cx))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit(&target, window, cx)))
            })
            .collect();
        let new = row("env-add".into(), false, cx).child(button_icon("plus", icon::SM)).child(NEW).on_click(cx.listener(|this, _, window, cx| this.open_name_box(None, window, cx)));
        v_flex()
            .id("settings-environments")
            .flex_none()
            .w(px(LIST_W))
            .h_full()
            .overflow_y_scroll()
            .px(space::MD)
            .py(space::LG)
            .border_r_1()
            .border_color(tk.border)
            .child(all)
            .child(div().flex_none().h(px(1.)).my(space::SM).bg(tk.border))
            .children(rows)
            .child(new)
            .children(self.render_name_box(cx).map(|name| name.pt(space::MD)))
    }

    /// In place of the list.
    pub(super) fn render_environment_picker(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = self.editor.as_ref().map_or_else(|| ALL.to_string(), |e| e.name.clone());
        // No icon: nothing stands before the name, and no gap either.
        choice_field("settings-env-picker", div().mr(-space::SM), name, PICKER_W, cx).font_weight(FontWeight::SEMIBOLD).on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
            let view = cx.entity().downgrade();
            let current = this.editor.as_ref().map(|e| e.name.clone());
            let mut items = vec![MenuItem::of(&view, ALL, |this, _, cx| this.choose_all(cx)).checked(current.is_none()), MenuItem::Separator];
            items.extend(this.names.iter().map(|name| {
                let target = name.clone();
                let item = MenuItem::of(&view, name.clone(), move |this: &mut Self, window, cx| this.edit(&target, window, cx)).checked(current.as_ref() == Some(name));
                match (this.is_production(name), this.is_unsaved(name)) {
                    (true, true) => item.hint("Production, not saved"),
                    (true, false) => item.hint("Production"),
                    (false, true) => item.hint("Not saved"),
                    (false, false) => item,
                }
            }));
            items.extend([MenuItem::Separator, MenuItem::of(&view, NEW, |this, window, cx| this.open_name_box(None, window, cx))]);
            open_menu(|this: &mut Self| &mut this.menu, this, event.position(), items, window, cx);
        }))
    }

    pub(super) fn render_name_box(&self, cx: &mut Context<Self>) -> Option<Div> {
        let prompt = self.prompt.as_ref()?;
        let title = if prompt.rename.is_some() { "New name" } else { "Name of the new environment" };
        let cancel = ui_button("env-name-cancel", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child("Cancel").on_click(cx.listener(|this, _, _, cx| this.close_name_box(cx)));
        let ok = ui_button("env-name-ok", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx).child("OK").on_click(cx.listener(|this, _, window, cx| this.submit_name_box(window, cx)));
        Some(
            v_flex()
                .flex_none()
                .gap(space::XS)
                .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                    cx.stop_propagation();
                    this.close_name_box(cx);
                }))
                .child(div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(title))
                .child(div().child(ui_text_field(Input::new(&prompt.input), ButtonSize::Md, cx)))
                .child(h_flex().gap(space::SM).child(cancel).child(ok)),
        )
    }
}
