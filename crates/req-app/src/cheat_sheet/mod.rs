//! The shortcuts cheat sheet (Ctrl+/, F1): every command with keys from the registry, grouped by
//! category in two or three columns, with a filter box. Up / Down / PageUp / PageDown scroll.

use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_search_field;
use crate::app_commands::*;
use crate::design_tokens::{radius, space, tokens};
use crate::ui::ui_keycaps::reference_group;
use crate::ui::ui_modal::{MODAL_PAD_X, modal_title, overlay_scrim};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

const LINE: f32 = 28.;

pub struct CheatSheetEvent;

pub struct CheatSheet {
    input: Entity<InputState>,
    scroll: ScrollHandle,
    _sub: Subscription,
}

impl EventEmitter<CheatSheetEvent> for CheatSheet {}

/// Deals the groups into `count` columns of similar height, keeping their order.
fn columns(groups: Vec<ReferenceGroup>, count: usize) -> Vec<Vec<ReferenceGroup>> {
    let height = |g: &ReferenceGroup| g.rows.len() + 2;
    let target = groups.iter().map(height).sum::<usize>().div_ceil(count);
    let mut columns: Vec<Vec<ReferenceGroup>> = vec![Vec::new()];
    let mut used = 0;
    for group in groups {
        // A group that would mostly hang below the target starts the next column.
        if used > 0 && used + height(&group) / 2 > target && columns.len() < count {
            columns.push(Vec::new());
            used = 0;
        }
        used += height(&group);
        if let Some(column) = columns.last_mut() {
            column.push(group);
        }
    }
    columns
}

impl CheatSheet {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter shortcuts by name or key"));
        let sub = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self { input, scroll: ScrollHandle::new(), _sub: sub }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn scroll_by(&mut self, lines: f32, cx: &mut Context<Self>) {
        let mut offset = self.scroll.offset();
        offset.y = (offset.y - px(lines * LINE)).clamp(-self.scroll.max_offset().y.abs(), px(0.));
        self.scroll.set_offset(offset);
        cx.notify();
    }
}

impl Render for CheatSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let count = if window.viewport_size().width >= px(1100.) { 3 } else { 2 };
        let groups = reference_groups(&self.input.read(cx).value());
        let empty = groups.is_empty().then(|| div().p(space::MD).text_color(tk.text_secondary).child("No shortcut matches."));
        let body = h_flex().items_start().gap(space::XXL).children(columns(groups, count).into_iter().map(|column| {
            v_flex().flex_1().min_w_0().gap(space::XL).children(column.iter().map(|group| reference_group(group, cx)))
        }));
        let panel = v_flex()
            .id("cheat-sheet")
            .key_context(CHEAT_SHEET_CONTEXT)
            .occlude()
            .w(px(if count == 3 { 1140. } else { 780. }))
            .max_w(relative(0.96))
            .max_h(relative(0.9))
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::LG)
                    .items_center()
                    .px(MODAL_PAD_X)
                    .py(space::LG)
                    .border_b_1()
                    .border_color(tk.border)
                    .child(modal_title("Keyboard shortcuts").flex_none())
                    .child(div().flex_1().min_w_0().child(ui_search_field(&self.input, ButtonSize::Md, cx))),
            )
            .child(v_flex().id("cheat-sheet-body").track_scroll(&self.scroll).min_h_0().overflow_y_scroll().p(MODAL_PAD_X).children(empty).child(body))
            .on_action(cx.listener(|this, _: &ListUp, _, cx| this.scroll_by(-1., cx)))
            .on_action(cx.listener(|this, _: &ListDown, _, cx| this.scroll_by(1., cx)))
            .on_action(cx.listener(|this, _: &ListPageUp, _, cx| this.scroll_by(-10., cx)))
            .on_action(cx.listener(|this, _: &ListPageDown, _, cx| this.scroll_by(10., cx)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(CheatSheetEvent)));
        overlay_scrim("cheat-sheet-scrim", cx).child(panel)
    }
}
