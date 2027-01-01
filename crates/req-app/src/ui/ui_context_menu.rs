//! Right-click and "more" menus: items (with an icon or a check mark, a shortcut hint, danger or disabled style) and
//! separators, opened at a window position. It takes the keyboard while open (Up, Down, Home, End, Enter) and closes
//! on a press outside, on Esc or after a choice. The owner keeps the entity and drops it on `DismissEvent`
//! (`open_menu` does both).

use crate::design_tokens::{DOT, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub use super::ui_menu_item::MenuItem;

actions!(ui_context_menu, [DismissMenu, NextItem, PreviousItem, FirstItem, LastItem, RunItem]);

const CONTEXT: &str = "ContextMenu";

pub fn bind_keys(cx: &mut App) {
    let menu = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", DismissMenu, menu),
        KeyBinding::new("down", NextItem, menu),
        KeyBinding::new("up", PreviousItem, menu),
        KeyBinding::new("home", FirstItem, menu),
        KeyBinding::new("end", LastItem, menu),
        KeyBinding::new("enter", RunItem, menu),
        KeyBinding::new("space", RunItem, menu),
    ]);
}

/// Where a menu opens. `Into`: a point alone is where it begins.
pub struct MenuPlace {
    at: Point<Pixels>,
    corner: Anchor,
}

impl MenuPlace {
    /// For a button at the right edge of a panel: the menu reaches to the left, over its own panel.
    pub fn ending_at(at: Point<Pixels>) -> Self {
        Self { at, corner: Anchor::TopRight }
    }
}

impl From<Point<Pixels>> for MenuPlace {
    fn from(at: Point<Pixels>) -> Self {
        Self { at, corner: Anchor::TopLeft }
    }
}

pub type OpenMenu = Option<(Entity<ContextMenu>, Subscription)>;

/// Opens a menu kept in `slot` of the view `this`, which draws it.
pub fn open_menu<V: 'static>(slot: fn(&mut V) -> &mut OpenMenu, this: &mut V, place: impl Into<MenuPlace>, items: Vec<MenuItem>, window: &mut Window, cx: &mut Context<V>) {
    let place = place.into();
    let menu = cx.new(|cx| ContextMenu::new(place, items, window, cx));
    let sub = cx.subscribe(&menu, move |this, menu, _: &DismissEvent, cx| {
        slot(this).take_if(|(open, _)| *open == menu);
        cx.notify();
    });
    *slot(this) = Some((menu, sub));
    cx.notify();
}

pub struct ContextMenu {
    place: MenuPlace,
    items: Vec<MenuItem>,
    /// The item the keyboard is on.
    selected: Option<usize>,
    focus: FocusHandle,
    /// Who had the keyboard before; it gets it back.
    previous: Option<FocusHandle>,
}

impl EventEmitter<DismissEvent> for ContextMenu {}

/// The next item from `at` that can be chosen, around the ends.
fn step(can_run: &[bool], at: Option<usize>, forward: bool) -> Option<usize> {
    let count = can_run.len();
    let start = at.unwrap_or(if forward { count.wrapping_sub(1) } else { 0 });
    (1..=count).map(|by| if forward { start.wrapping_add(by) % count } else { (start + count - by) % count }).find(|&i| can_run[i])
}

impl ContextMenu {
    pub fn new(place: impl Into<MenuPlace>, items: Vec<MenuItem>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self { place: place.into(), items, selected: None, focus, previous }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A press outside may already have moved the keyboard elsewhere: leave it there then.
        if self.focus.is_focused(window) {
            if let Some(previous) = &self.previous {
                window.focus(previous, cx);
            }
        }
        cx.emit(DismissEvent);
    }

    fn select(&mut self, from: Option<usize>, forward: bool, cx: &mut Context<Self>) {
        let can_run: Vec<_> = self.items.iter().map(MenuItem::can_run).collect();
        self.selected = step(&can_run, from, forward);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(MenuItem::Entry(entry)) = self.items.get(index).filter(|item| item.can_run()) else { return };
        let run = entry.run.clone();
        self.dismiss(window, cx);
        // Deferred: the choice usually updates the menu's owner.
        window.defer(cx, move |window, cx| run(window, cx));
    }

    /// `marks`: some item has an icon or a check mark, so all labels start behind one.
    fn row(&self, index: usize, item: &MenuItem, marks: bool, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let MenuItem::Entry(entry) = item else {
            return div().h(px(1.)).my(space::XS).bg(tk.border).into_any_element();
        };
        let check = entry.checked.unwrap_or(false).then_some("check");
        let name = entry.icon.or(check);
        let check_behind = check.filter(|_| entry.icon.is_some()).map(|check| div().flex_none().text_color(tk.text_secondary).child(button_icon(check, icon::SM)));
        let mark = div().flex_none().size(px(icon::SM)).text_color(entry.tint.unwrap_or(if entry.danger { tk.danger } else { tk.text_secondary })).children(name.map(|name| button_icon(name, icon::SM)));
        h_flex()
            .id(("context-menu-item", index))
            .gap(space::MD)
            .items_center()
            .px(space::MD)
            .py(space::XS)
            .rounded(px(radius::MD))
            .when(entry.danger, |d| d.text_color(tk.danger))
            .when(self.selected == Some(index), |d| d.bg(tk.fill_pressed))
            .children(marks.then_some(mark))
            .children(entry.dot.map(|color| div().flex_none().size(px(DOT)).rounded_full().bg(color)))
            .child(div().flex_1().whitespace_nowrap().child(entry.label.clone()))
            .children(check_behind)
            .children(entry.hint.clone().map(|hint| div().pl(space::LG).text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(hint)))
            .when(entry.disabled || entry.locked.is_some(), |d| d.opacity(0.45))
            .when_some(entry.locked.clone(), |d, reason| d.tooltip(tip(reason)))
            .when(!entry.disabled, |d| d.cursor_pointer().hover(|s| s.bg(tk.fill_pressed)).on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx))))
            .into_any_element()
    }
}

impl Render for ContextMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let marks = self.items.iter().any(|item| matches!(item, MenuItem::Entry(entry) if entry.icon.is_some() || entry.checked.is_some()));
        let rows: Vec<_> = self.items.iter().enumerate().map(|(index, item)| self.row(index, item, marks, cx)).collect();
        let panel = v_flex()
            .id("context-menu")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .occlude()
            .min_w(px(200.))
            .p(space::XS)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .text_color(tk.text)
            .text_size(px(text_size::body()))
            .shadow_lg()
            .children(rows)
            .on_action(cx.listener(|this, _: &DismissMenu, window, cx| this.dismiss(window, cx)))
            .on_action(cx.listener(|this, _: &NextItem, _, cx| this.select(this.selected, true, cx)))
            .on_action(cx.listener(|this, _: &PreviousItem, _, cx| this.select(this.selected, false, cx)))
            .on_action(cx.listener(|this, _: &FirstItem, _, cx| this.select(None, true, cx)))
            .on_action(cx.listener(|this, _: &LastItem, _, cx| this.select(None, false, cx)))
            .on_action(cx.listener(|this, _: &RunItem, window, cx| {
                if let Some(index) = this.selected {
                    this.choose(index, window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.dismiss(window, cx)));
        deferred(anchored().anchor(self.place.corner).position(self.place.at).snap_to_window_with_margin(px(8.)).child(panel)).with_priority(20)
    }
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn the_keyboard_skips_what_cannot_be_chosen_and_goes_round() {
        let items = [false, true, false, true];
        assert_eq!((step(&items, None, true), step(&items, None, false)), (Some(1), Some(3)));
        assert_eq!((step(&items, Some(1), true), step(&items, Some(3), true)), (Some(3), Some(1)));
        assert_eq!((step(&items, Some(3), false), step(&items, Some(1), false)), (Some(1), Some(3)));
        assert_eq!((step(&[false], None, true), step(&[], None, false)), (None, None));
    }
}
