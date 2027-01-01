//! Undo / redo of what the inputs cannot undo themselves: removed, moved, pasted or ticked rows,
//! method, body and auth kind. Typing is undone by the inputs. Hooks stay as they are: whether one may run depends on
//! where its text is from, and that is not in the history.

use super::Workbench;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::request_model::RequestDoc;

const LIMIT: usize = 50;

#[derive(Default)]
pub(crate) struct TabHistory {
    undo: Vec<RequestDoc>,
    redo: Vec<RequestDoc>,
}

impl TabHistory {
    fn push(&mut self, doc: RequestDoc) {
        if self.undo.last() != Some(&doc) {
            self.undo.push(doc);
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// The state to go back (or forward) to from `current`, skipping entries equal to it.
    fn step(&mut self, current: RequestDoc, back: bool) -> Option<RequestDoc> {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        while let Some(doc) = from.pop() {
            let doc = RequestDoc { hooks: current.hooks.clone(), skip_inherited: current.skip_inherited.clone(), ..doc };
            if doc != current {
                to.push(current);
                return Some(doc);
            }
        }
        None
    }
}

impl Workbench {
    /// Called before a structural change.
    pub(crate) fn push_undo(&mut self, id: u64, cx: &App) {
        if let Some(tab) = self.tab_mut(id) {
            let doc = tab.to_doc(cx);
            tab.history.push(doc);
        }
    }

    pub(crate) fn undo_edit(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let Some(tab) = self.tab_mut(id) else { return };
        let current = tab.to_doc(cx);
        match tab.history.step(current, back) {
            Some(doc) => self.replace_tab_doc(id, doc, window, cx),
            None => ui_toast::show(Toast::info(if back { "Nothing to undo" } else { "Nothing to redo" }), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TabHistory;
    use req_core::request_hooks::Hooks;
    use req_core::request_model::RequestDoc;

    #[test]
    fn undo_brings_no_script_back() {
        let doc = |url: &str, before: &str| RequestDoc { url: url.into(), hooks: Hooks { before: before.into(), after: String::new(), ..Default::default() }, ..Default::default() };
        let mut history = TabHistory::default();
        history.push(doc("a", "old()"));
        history.push(doc("b", "old()"));
        assert_eq!(history.step(doc("b", "now()"), true), Some(doc("a", "now()")));
        assert_eq!(history.step(doc("a", "later()"), false), Some(doc("b", "later()")));
    }

    #[test]
    fn undo_then_redo_returns_and_a_new_edit_drops_redo() {
        let doc = |url: &str| RequestDoc { url: url.into(), ..Default::default() };
        let mut history = TabHistory::default();
        history.push(doc("a"));
        history.push(doc("b"));
        assert_eq!(history.step(doc("b"), true), Some(doc("a")));
        assert_eq!(history.step(doc("a"), false), Some(doc("b")));
        history.step(doc("b"), true);
        history.push(doc("c"));
        assert_eq!(history.step(doc("c"), false), None);
    }
}
