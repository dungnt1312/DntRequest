//! The left side of the Run tab: the saved requests in run order, each with a checkbox.

use super::RunView;
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, IconButtonVariant, ui_button, ui_icon_button};
use crate::ui::ui_layout::SCROLL_GUTTER;
use crate::workbench::method_color;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const PLAN_W: f32 = 290.;

impl RunView {
    fn move_row(&mut self, index: usize, down: bool, cx: &mut Context<Self>) {
        let other = if down { index + 1 } else { index.wrapping_sub(1) };
        if index < self.plan.len() && other < self.plan.len() {
            self.plan.swap(index, other);
            cx.notify();
        }
    }

    /// The path below the folder being run.
    pub(super) fn short_path<'a>(&self, path: &'a str) -> &'a str {
        path.strip_prefix(self.folder.as_str()).and_then(|rest| rest.strip_prefix('/')).unwrap_or(path)
    }

    fn plan_row(&self, index: usize, locked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let row = &self.plan[index];
        let arrow = |id: &'static str, icon: &'static str, down: bool, off: bool, cx: &mut Context<Self>| {
            ui_icon_button((id, index), icon, IconButtonVariant::Ghost, ButtonSize::Sm, false, off, cx).when(!off, |b| b.on_click(cx.listener(move |this, _, _, cx| this.move_row(index, down, cx))))
        };
        let hint = row.condition.clone().or_else(|| row.skip.then(|| "marked \"skip in runs\"".to_string()));
        h_flex()
            .id(("run-plan-row", index))
            .flex_none()
            .gap(space::MD)
            .px(space::MD)
            .py(space::XXS)
            .items_center()
            .rounded(px(radius::MD))
            .hover(|s| s.bg(tk.hover))
            .child(Checkbox::new(("run-plan-on", index)).checked(row.on).disabled(locked).on_click(cx.listener(move |this, on: &bool, _, cx| {
                if let Some(row) = this.plan.get_mut(index) {
                    row.on = *on;
                    cx.notify();
                }
            })))
            .child(div().flex_none().w(px(44.)).truncate().text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(&row.method, cx)).child(row.method.clone()))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .when(!row.on, |d| d.text_color(tk.text_tertiary))
                    .child(div().truncate().child(self.short_path(&row.path).to_string()))
                    .children(hint.map(|text| div().truncate().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(text))),
            )
            .child(arrow("run-plan-up", "chevron-up", false, locked || index == 0, cx))
            .child(arrow("run-plan-down", "chevron-down", true, locked || index + 1 == self.plan.len(), cx))
    }

    pub(super) fn render_plan(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let locked = self.running.is_some();
        let chosen = self.plan.iter().filter(|row| row.on).count();
        let tick = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            ui_button(id, ButtonVariant::Ghost, ButtonSize::Sm, false, locked, cx).child(label).when(!locked, |b| {
                b.on_click(cx.listener(move |this, _, _, cx| {
                    this.plan.iter_mut().for_each(|row| row.on = on);
                    cx.notify();
                }))
            })
        };
        let head = h_flex()
            .flex_none()
            .items_center()
            .gap(space::XS)
            .child(div().flex_1().min_w_0().truncate().text_color(tk.text_secondary).child(format!("{chosen} of {} requests", self.plan.len())))
            .child(tick("run-plan-all", "All", true, cx))
            .child(tick("run-plan-none", "None", false, cx));
        let rows: Vec<_> = (0..self.plan.len()).map(|index| self.plan_row(index, locked, cx)).collect();
        let empty = (self.plan.is_empty() && self.plan_error.is_none()).then(|| div().p(space::MD).text_color(tk.text_tertiary).child("No saved request in here."));
        v_flex()
            .flex_none()
            .when(!self.stacked, |d| d.w(px(PLAN_W)).h_full())
            .when(self.stacked, |d| d.w_full().h(relative(0.4)))
            .gap(space::SM)
            .child(head)
            .children(self.plan_error.clone().map(|err| div().text_color(tk.danger).child(err)))
            .child(v_flex().id("run-plan").flex_1().min_h_0().overflow_y_scroll().pr(px(SCROLL_GUTTER)).children(rows).children(empty))
            .child(div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("Runs the requests as saved, from top to bottom."))
    }
}
