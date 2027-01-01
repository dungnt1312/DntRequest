//! Drawing the overlay: the input, one row per result with the matched letters lit, key hints.

use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_search_field;
use super::quick_open_items::{Item, NO_ENVIRONMENT, PAGE, commands_title_at, parse};
use super::QuickOpen;
use crate::app_commands::*;
use crate::design_tokens::{ROW_H, radius, space, text_size, tokens};
use crate::ui::ui_highlight::highlighted;
use crate::ui::ui_keycaps::key_caps;
use crate::ui::ui_modal::overlay_scrim;
use crate::workbench::method_color;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl QuickOpen {
    fn row(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let selected = at == self.selected;
        let row = h_flex()
            .id(("quick-open-row", at))
            .flex_none()
            .min_h(px(ROW_H))
            .gap(space::MD)
            .px(space::MD)
            .py(space::XS)
            .items_center()
            .rounded(px(radius::MD))
            .cursor_pointer()
            .when(selected, |d| d.bg(tk.selected))
            .when(!selected, |d| d.hover(|s| s.bg(tk.hover)))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.selected = at;
                this.pick(event.modifiers().control, cx);
            }));
        match item {
            Item::Request { method, name, folder, url, name_marks, folder_marks, url_marks, .. } => row
                .child(div().flex_none().w(px(56.)).text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(method, cx)).child(method.clone()))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap(space::MD)
                                .child(div().flex_none().max_w(relative(0.6)).truncate().child(highlighted(name.clone(), name_marks, cx)))
                                .child(div().min_w_0().truncate().text_color(tk.text_tertiary).text_size(px(text_size::caption())).child(highlighted(folder.clone(), folder_marks, cx))),
                        )
                        .when(!url.is_empty(), |d| d.child(div().truncate().text_color(tk.text_tertiary).text_size(px(text_size::micro())).child(highlighted(url.clone(), url_marks, cx)))),
                ),
            Item::Command { id, title, marks } => row.child(div().flex_1().min_w_0().truncate().child(highlighted(title.to_string(), marks, cx))).children(command(*id).default_keys.first().map(|keys| key_caps(&key_parts(keys), cx))),
            Item::Environment { name, current, marks } => row
                .child(div().flex_1().min_w_0().truncate().child(highlighted(name.clone().unwrap_or_else(|| NO_ENVIRONMENT.into()), marks, cx)))
                .when(*current, |d| d.child(div().flex_none().text_color(tk.accent_text).text_size(px(text_size::caption())).child("active"))),
        }
    }

    fn footer(&self, cx: &App) -> Div {
        let tk = tokens(cx);
        let hint = |keys: &str, what: &'static str| h_flex().gap(space::SM).items_center().child(key_caps(&key_parts(keys), cx)).child(what);
        h_flex()
            .flex_none()
            .gap(space::XL)
            .px(space::LG)
            .py(space::SM)
            .border_t_1()
            .border_color(tk.border)
            .text_color(tk.text_tertiary)
            .text_size(px(text_size::micro()))
            .child(hint(PICK_KEY, "open"))
            .child(hint(PICK_NEW_TAB_KEY, "new tab"))
            .child(hint("escape", "close"))
            .child(div().flex_1())
            .child("> commands only   @ method   # environments")
    }
}

impl Render for QuickOpen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let title_at = commands_title_at(&parse(&self.input.read(cx).value()).0, &self.items);
        let rows: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(at, item)| {
                let row = self.row(at, item, cx);
                if title_at != Some(at) {
                    return row.into_any_element();
                }
                // One child with its row: the list scrolls to an item by its number.
                let title = div().px(space::MD).pt(space::SM).pb(space::XS).text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("Commands");
                v_flex().flex_none().child(title).child(row).into_any_element()
            })
            .collect();
        let empty = rows.is_empty().then(|| {
            let text = if self.indexing || self.searching { "Searching…" } else { "Nothing matches." };
            div().p(space::LG).text_color(tk.text_secondary).child(text)
        });
        let panel = v_flex()
            .id("quick-open")
            .key_context(QUICK_OPEN_CONTEXT)
            .occlude()
            .w(px(640.))
            .max_w(relative(0.94))
            .max_h(relative(0.78))
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .child(div().flex_none().p(space::MD).border_b_1().border_color(tk.border).child(ui_search_field(&self.input, ButtonSize::Md, cx)))
            .child(v_flex().id("quick-open-list").track_scroll(&self.scroll).min_h_0().overflow_y_scroll().p(space::SM).gap(space::XXS).children(empty).children(rows))
            .child(self.footer(cx))
            .on_action(cx.listener(|this, _: &ListUp, _, cx| this.move_by(-1, cx)))
            .on_action(cx.listener(|this, _: &ListDown, _, cx| this.move_by(1, cx)))
            .on_action(cx.listener(|this, _: &ListPageUp, _, cx| this.move_by(-PAGE, cx)))
            .on_action(cx.listener(|this, _: &ListPageDown, _, cx| this.move_by(PAGE, cx)))
            .on_action(cx.listener(|this, _: &ListFirst, _, cx| this.move_by(isize::MIN, cx)))
            .on_action(cx.listener(|this, _: &ListLast, _, cx| this.move_by(isize::MAX, cx)))
            .on_action(cx.listener(|this, _: &PickItem, _, cx| this.pick(false, cx)))
            .on_action(cx.listener(|this, _: &PickInNewTab, _, cx| this.pick(true, cx)))
            .on_mouse_down_out(cx.listener(|_, _, window, cx| window.dispatch_action(command(CommandId::CloseOverlays).action(), cx)));
        overlay_scrim("quick-open-scrim", cx).child(panel)
    }
}
