//! "Saved" at the right of the settings of a collection or folder, which save themselves: what became of the last edit.

use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::h_flex;
use gpui_kit::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum SaveState {
    /// Nothing was edited since the tab was opened.
    #[default]
    Untouched,
    /// Typed, and not in the file: the pause after typing, or a value that cannot be kept as it is.
    Waiting,
    Saved,
    Failed(SharedString),
}

impl SaveState {
    pub fn of<T>(result: &anyhow::Result<T>) -> Self {
        result.as_ref().map_or_else(|err| Self::Failed(format!("{err:#}").into()), |_| Self::Saved)
    }

    /// Of two things that save by themselves in one tab: the one the user has to know about.
    pub fn and(self, other: Self) -> Self {
        let weight = |state: &Self| match state {
            Self::Untouched => 0,
            Self::Saved => 1,
            Self::Waiting => 2,
            Self::Failed(_) => 3,
        };
        if weight(&other) > weight(&self) { other } else { self }
    }

    pub fn render(&self, cx: &App) -> Option<Stateful<Div>> {
        let tk = tokens(cx);
        let mark = |glyph: &'static str, color: Hsla, text: &'static str| {
            h_flex().id("settings-saved").flex_none().gap(space::XS).items_center().text_size(px(text_size::caption())).text_color(color).child(button_icon(glyph, icon::SM)).child(text)
        };
        match self {
            Self::Untouched | Self::Waiting => None,
            Self::Saved => Some(mark("check", tk.text_secondary, "Saved")),
            Self::Failed(why) => Some(mark("alert-circle", tk.danger, "Not saved").tooltip(tip(why.clone()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SaveState;

    #[test]
    fn an_error_is_never_hidden_by_something_else_that_was_saved() {
        let failed = SaveState::of::<()>(&Err(anyhow::anyhow!("disk full")));
        assert_eq!(failed, SaveState::Failed("disk full".into()));
        assert_eq!(SaveState::Saved.and(failed.clone()), failed);
        assert_eq!(failed.clone().and(SaveState::Saved), failed);
        assert_eq!(SaveState::Saved.and(SaveState::Waiting), SaveState::Waiting, "\"Saved\" is not said over an edit that is not");
        assert_eq!(SaveState::Untouched.and(SaveState::of(&Ok(()))), SaveState::Saved);
    }
}