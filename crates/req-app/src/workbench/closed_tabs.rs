//! The last closed tabs, newest last, for "Reopen closed tab".

use super::request_tab::Section;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;

const LIMIT: usize = 20;

pub(crate) struct ClosedTab {
    pub path: Option<ItemPath>,
    /// What the inputs held, unsaved edits included.
    pub doc: RequestDoc,
    /// What its hooks were typed over.
    pub hook_start: HookTexts,
    /// Where it sat in the strip, and the section shown.
    pub index: usize,
    pub section: Section,
    pub dirty: bool,
}

pub(crate) struct Stack<T>(Vec<T>);

impl<T> Default for Stack<T> {
    fn default() -> Self {
        Stack(Vec::new())
    }
}

impl<T> Stack<T> {
    /// Keeps the newest `LIMIT` entries.
    pub fn push(&mut self, item: T) {
        self.0.push(item);
        if self.0.len() > LIMIT {
            self.0.remove(0);
        }
    }

    pub fn pop(&mut self) -> Option<T> {
        self.0.pop()
    }

    /// Those of a panel that was closed just now.
    pub fn append(&mut self, newer: Self) {
        newer.0.into_iter().for_each(|item| self.push(item));
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, Stack};

    #[test]
    fn newest_first_and_only_the_last_twenty() {
        let mut stack = Stack::default();
        (0..LIMIT + 5).for_each(|i| stack.push(i));
        let popped: Vec<usize> = std::iter::from_fn(|| stack.pop()).collect();
        assert_eq!(popped.len(), LIMIT);
        assert_eq!((popped[0], popped[LIMIT - 1]), (LIMIT + 4, 5));
    }

    #[test]
    fn those_of_a_closed_panel_come_back_first() {
        let (mut stack, mut newer) = (Stack::default(), Stack::default());
        (1..=2).for_each(|i| stack.push(i));
        (3..=4).for_each(|i| newer.push(i));
        stack.append(newer);
        assert_eq!(std::iter::from_fn(|| stack.pop()).collect::<Vec<_>>(), [4, 3, 2, 1]);
    }
}
