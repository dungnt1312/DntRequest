//! A text field of Settings that saves itself: when it is left or Enter is pressed, only if its text is another one than
//! the stored, and only if it is valid. A refused text stays in the field with the reason below it, and is not stored.

use crate::design_tokens::{text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

/// What leaving a field comes to.
#[derive(Debug, PartialEq)]
enum Settled<T> {
    Unchanged,
    Refused(String),
    Changed(T),
}

fn settle<T>(typed: &str, stored: &str, check: impl FnOnce(&str) -> Result<T, String>) -> Settled<T> {
    let typed = typed.trim();
    if typed == stored {
        return Settled::Unchanged;
    }
    check(typed).map_or_else(Settled::Refused, Settled::Changed)
}

/// The moments a field is saved at.
pub(crate) fn is_left(event: &InputEvent) -> bool {
    matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. })
}

pub(crate) struct SelfSavingField {
    pub input: Entity<InputState>,
    stored: String,
    problem: Option<SharedString>,
}

impl SelfSavingField {
    pub fn new(placeholder: &'static str, window: &mut Window, cx: &mut App) -> Self {
        Self { input: cx.new(|cx| InputState::new(window, cx).placeholder(placeholder)), stored: String::new(), problem: None }
    }

    /// Puts what is stored into the field.
    pub fn show(&mut self, stored: impl Into<String>, window: &mut Window, cx: &mut App) {
        (self.stored, self.problem) = (stored.into(), None);
        self.input.update(cx, |input, cx| input.set_value(self.stored.clone(), window, cx));
    }

    /// The field is left: the new value if there is one to store. The owner stores it and then calls `show`; where that
    /// fails the text counts as changed the next time too.
    pub fn leave<T>(&mut self, cx: &App, check: impl FnOnce(&str) -> Result<T, String>) -> Option<T> {
        let settled = settle(&self.input.read(cx).value(), &self.stored, check);
        self.problem = None;
        match settled {
            Settled::Unchanged => None,
            Settled::Refused(why) => {
                self.problem = Some(why.into());
                None
            }
            Settled::Changed(value) => Some(value),
        }
    }

    pub fn is_refused(&self) -> bool {
        self.problem.is_some()
    }

    /// Esc while typing: back to what is stored. `false` = there was nothing to take back.
    pub fn take_back(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let typing = self.input.focus_handle(cx).is_focused(window) && self.input.read(cx).value().trim() != self.stored;
        if typing {
            self.show(self.stored.clone(), window, cx);
        }
        typing
    }

    pub fn field(&self, cx: &App) -> Input {
        ui_field_refused(ui_text_field(Input::new(&self.input), ButtonSize::Md, cx), self.problem.is_some(), cx)
    }

    /// Why the text is not stored: a line of its own in the `ui_setting_row` of the field.
    pub fn problem(&self, cx: &App) -> Option<Div> {
        self.problem.clone().map(|why| row_line(why, tokens(cx).danger))
    }
}

/// A line below the text and the control of a `ui_setting_row`.
pub(crate) fn row_line(text: impl Into<SharedString>, color: Hsla) -> Div {
    div().w_full().text_size(px(text_size::caption())).text_color(color).child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{Settled, settle};

    fn number(text: &str) -> Result<u32, String> {
        text.parse().map_err(|_| "a number".to_string())
    }

    #[test]
    fn only_another_valid_text_is_stored() {
        assert_eq!(settle(" 30 ", "30", number), Settled::Unchanged);
        assert_eq!(settle(" 31 ", "30", number), Settled::Changed(31));
        assert_eq!(settle("", "30", number), Settled::Refused("a number".into()));
    }

    #[test]
    fn an_unchanged_text_is_not_judged() {
        // Written by an older version that took anything.
        assert_eq!(settle("old", "old", number), Settled::Unchanged);
    }
}
