//! Suggestions under the input being typed in: variable names after `{{`, header names and common
//! header values in the Headers table. Up / Down choose, Enter / Tab take, Esc closes.

use super::super::Workbench;
use super::header_suggestions::{HEADER_NAMES, header_values};
use gpui_kit::component::input::{EditorState, Enter, Escape, IndentInline, InputState, MoveDown, MoveUp};
use gpui_kit::*;
use req_core::dynamic_values::DYNAMIC_VALUES;
use std::ops::Range;

const SHOWN: usize = 8;

#[derive(Clone)]
pub(crate) enum SuggestTarget {
    Input(Entity<InputState>),
    Editor(Entity<EditorState>),
}

/// What besides variables the input can suggest.
#[derive(Clone)]
pub(crate) enum SuggestRole {
    Variables,
    HeaderName,
    /// The key input of the same row decides the values.
    HeaderValue(Entity<InputState>),
}

pub(crate) struct Suggest {
    target: SuggestTarget,
    pub(super) items: Vec<String>,
    pub(super) selected: usize,
    /// Bytes of the text the choice replaces.
    replace: Range<usize>,
    /// Wraps the choice in braces.
    pub(super) variable: bool,
    pub(super) at: Point<Pixels>,
}

/// The partial name after an unclosed `{{` before the caret, with its start offset.
fn open_braces(before: &str) -> Option<(usize, &str)> {
    let start = before.rfind("{{")? + 2;
    let partial = &before[start..];
    (!partial.contains(['}', '{', '\n'])).then_some((start, partial))
}

impl Workbench {
    /// Called on every change of an input; only the one with the keyboard opens the list.
    pub(crate) fn suggest_for(&mut self, target: SuggestTarget, role: &SuggestRole, window: &mut Window, cx: &mut Context<Self>) {
        let (focused, text, caret, at) = match &target {
            SuggestTarget::Input(input) => {
                let state = input.read(cx);
                let bounds = state.input_bounds();
                (input.focus_handle(cx).is_focused(window), state.value(), state.cursor(), bounds.bottom_left())
            }
            SuggestTarget::Editor(editor) => {
                let state = editor.read(cx);
                let caret = state.cursor();
                let at = state.range_to_bounds(&(caret..caret)).map(|b| b.bottom_left()).unwrap_or_else(|| state.input_bounds().origin);
                (editor.focus_handle(cx).is_focused(window), state.value(), caret, at)
            }
        };
        if !focused {
            return;
        }
        let found = self.matches(&text, caret, role, cx);
        let changed = found.is_some() || self.suggest.is_some();
        self.suggest = found.map(|(items, replace, variable)| Suggest { target, items, selected: 0, replace, variable, at });
        if changed {
            cx.notify();
        }
    }

    fn matches(&self, text: &str, caret: usize, role: &SuggestRole, cx: &App) -> Option<(Vec<String>, Range<usize>, bool)> {
        let before = text.get(..caret)?;
        let found = |items: Vec<String>, replace: Range<usize>, variable: bool| (!items.is_empty()).then_some((items, replace, variable));
        if let Some((start, partial)) = open_braces(before) {
            let wanted = partial.trim().to_lowercase();
            // Values made at send time come last, or alone after `{{$`.
            let dynamic = DYNAMIC_VALUES.iter().map(|(name, _)| *name);
            let items = self.vars.vars.keys().map(String::as_str).chain(dynamic).filter(|k| k.to_lowercase().contains(&wanted)).take(SHOWN).map(String::from).collect();
            // A closing pair right after the caret is replaced too.
            let end = if text[caret..].starts_with("}}") { caret + 2 } else { caret };
            return found(items, start - 2..end, true);
        }
        let pool: Vec<&str> = match role {
            SuggestRole::Variables => return None,
            // Only once something was typed: Tab must move through empty cells.
            SuggestRole::HeaderName if text.is_empty() => return None,
            SuggestRole::HeaderName => HEADER_NAMES.to_vec(),
            SuggestRole::HeaderValue(_) if text.is_empty() => return None,
            SuggestRole::HeaderValue(key) => header_values(&key.read(cx).value()).to_vec(),
        };
        let wanted = text.to_lowercase();
        if pool.iter().any(|item| item.to_lowercase() == wanted) {
            return None;
        }
        let items = pool.into_iter().filter(|item| item.to_lowercase().contains(&wanted)).take(SHOWN).map(String::from).collect();
        found(items, 0..text.len(), false)
    }

    pub(super) fn accept_suggestion(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggest) = self.suggest.take() else { return };
        let Some(item) = suggest.items.get(index) else { return };
        let text = if suggest.variable { format!("{{{{{item}}}}}") } else { item.clone() };
        match suggest.target {
            SuggestTarget::Input(input) => input.update(cx, |state, cx| {
                state.set_selected_range(suggest.replace, cx);
                state.replace(text, window, cx);
            }),
            SuggestTarget::Editor(editor) => editor.update(cx, |state, cx| {
                state.set_selected_range(suggest.replace, cx);
                state.replace(text, window, cx);
            }),
        }
        // The replacement is a change of its own, which may have opened the list again.
        self.suggest = None;
        cx.notify();
    }

    fn move_suggestion(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(suggest) = &mut self.suggest else { return };
        suggest.selected = (suggest.selected as isize + step).rem_euclid(suggest.items.len() as isize) as usize;
        cx.stop_propagation();
        cx.notify();
    }

    fn take_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.suggest.as_ref().map(|s| s.selected) else { return };
        cx.stop_propagation();
        self.accept_suggestion(index, window, cx);
    }

    /// While the list is open its keys are taken before the input sees them.
    pub(crate) fn on_suggest_keys(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.suggest.is_none() {
            return root;
        }
        root.capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_suggestion(-1, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_suggestion(1, cx)))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if !action.secondary {
                    this.take_selected(window, cx)
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.take_selected(window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                this.suggest = None;
                cx.stop_propagation();
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::open_braces;

    #[test]
    fn only_an_unclosed_brace_pair_asks_for_variables() {
        assert_eq!(open_braces("{{a}}/{{ba"), Some((8, "ba")));
        assert_eq!(open_braces("{{"), Some((2, "")));
        assert_eq!(open_braces("{{a}}/x"), None);
        assert_eq!(open_braces("{ \"a\": {"), None);
    }
}
