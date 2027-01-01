//! What a `ui_context_menu` lists: an item with its look and what it runs, or a separator.

use crate::app_commands::{self, CommandId};
use gpui_kit::*;
use std::rc::Rc;

pub(super) type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

pub enum MenuItem {
    Separator,
    Entry(MenuEntry),
}

pub struct MenuEntry {
    pub(super) label: SharedString,
    pub(super) hint: Option<SharedString>,
    pub(super) icon: Option<&'static str>,
    pub(super) dot: Option<Hsla>,
    /// Colour of the icon, where that is what the item is about.
    pub(super) tint: Option<Hsla>,
    /// `None` = not an option that is on or off. The check mark stands where the icon would, or behind the label of an
    /// item that has one.
    pub(super) checked: Option<bool>,
    pub(super) danger: bool,
    pub(super) disabled: bool,
    /// Why it will be refused: dimmed, with this tooltip.
    pub(super) locked: Option<SharedString>,
    pub(super) run: Handler,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        MenuItem::Entry(MenuEntry { label: label.into(), hint: None, icon: None, dot: None, tint: None, checked: None, danger: false, disabled: false, locked: None, run: Rc::new(run) })
    }

    /// An item that acts on the view `on`.
    pub fn of<V: 'static>(on: &WeakEntity<V>, label: impl Into<SharedString>, run: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> Self {
        let on = on.clone();
        Self::new(label, move |window, cx| {
            on.update(cx, |this, cx| run(this, window, cx)).ok();
        })
    }

    fn with(mut self, change: impl FnOnce(&mut MenuEntry)) -> Self {
        if let MenuItem::Entry(entry) = &mut self {
            change(entry);
        }
        self
    }

    /// Keyboard shortcut shown on the right.
    pub fn hint(self, text: impl Into<SharedString>) -> Self {
        self.with(|entry| entry.hint = Some(text.into()))
    }

    /// The main shortcut of a command as the hint, if it has one.
    pub fn shortcut(self, id: CommandId) -> Self {
        self.with(|entry| entry.hint = app_commands::shortcut(id).map(Into::into))
    }

    pub fn icon(self, name: &'static str) -> Self {
        self.with(|entry| entry.icon = Some(name))
    }

    /// In front of the label, also of one that is checked.
    pub fn dot(self, color: Hsla) -> Self {
        self.with(|entry| entry.dot = Some(color))
    }

    pub fn tint(self, color: Hsla) -> Self {
        self.with(|entry| entry.tint = Some(color))
    }

    pub fn checked(self, on: bool) -> Self {
        self.with(|entry| entry.checked = Some(on))
    }

    pub fn danger(self) -> Self {
        self.with(|entry| entry.danger = true)
    }

    pub fn disabled(self, value: bool) -> Self {
        self.with(|entry| entry.disabled = value)
    }

    /// The choice still arrives, and whoever refuses it says why.
    pub fn locked(self, reason: Option<SharedString>) -> Self {
        self.with(|entry| entry.locked = reason)
    }

    pub(super) fn can_run(&self) -> bool {
        matches!(self, MenuItem::Entry(entry) if !entry.disabled)
    }
}
