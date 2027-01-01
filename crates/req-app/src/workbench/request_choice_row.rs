//! One choice of a request section (the kind of auth, the kind of body): a segmented control, or, in a panel too narrow
//! for it, a button with the current choice that opens the others as a menu.

use super::Workbench;
use crate::design_tokens::space;
use crate::ui::ui_context_menu::{MenuItem, open_menu};
use crate::ui::ui_toolbar::{choice_button, segment, segments, segments_width};
use gpui_kit::*;
use std::rc::Rc;

type Pick = Rc<dyn Fn(&mut Workbench, &mut Window, &mut Context<Workbench>)>;

#[derive(Clone)]
pub(super) struct Choice {
    label: &'static str,
    active: bool,
    pick: Pick,
}

impl Choice {
    pub(super) fn new(label: &'static str, active: bool, pick: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static) -> Self {
        Self { label, active, pick: Rc::new(pick) }
    }
}

impl Workbench {
    /// `beside`: what else stands on the row, in pixels.
    pub(super) fn render_choices(&self, id: &'static str, choices: Vec<Choice>, beside: f32, cx: &mut Context<Self>) -> AnyElement {
        let room = self.pane_widths().0 - 2. * f32::from(space::LG) - beside;
        if segments_width(choices.iter().map(|choice| choice.label), cx) <= room {
            let parts = choices.into_iter().map(|choice| {
                let name = SharedString::from(format!("{id}-{}", choice.label));
                segment(name, choice.label, choice.active, cx).on_click(cx.listener(move |this, _, window, cx| (choice.pick)(this, window, cx)))
            });
            return segments(cx).children(parts).into_any_element();
        }
        let shown = choices.iter().find(|choice| choice.active).map_or("Choose…", |choice| choice.label);
        choice_button(id, shown, cx)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let workbench = cx.entity().downgrade();
                let items = choices.iter().cloned().map(|choice| MenuItem::of(&workbench, choice.label, move |this, window, cx| (choice.pick)(this, window, cx)).checked(choice.active));
                open_menu(|this: &mut Self| &mut this.tab_menu, this, event.position(), items.collect(), window, cx);
            }))
            .into_any_element()
    }
}
