//! The rows of a multipart body as inputs: made from the saved parts, read back into them, with an
//! empty row kept at the end to type into.

use super::Workbench;
use super::request_tab::RequestTab;
use super::variables::{SuggestRole, SuggestTarget};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::request_model::{MultipartPart, PartKind};

pub(crate) struct PartRow {
    pub key: Entity<InputState>,
    /// The text of a text part.
    pub value: Entity<InputState>,
    pub content_type: Entity<InputState>,
    pub kind: PartKind,
    /// The path of a file part; kept while the row is switched to text and back.
    pub file: String,
    pub enabled: bool,
    description: String,
    _subs: [Subscription; 3],
}

impl PartRow {
    fn is_empty(&self, cx: &App) -> bool {
        self.file.is_empty() && [&self.key, &self.value, &self.content_type].iter().all(|i| i.read(cx).value().is_empty())
    }

    fn to_part(&self, cx: &App) -> MultipartPart {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        MultipartPart {
            key: text(&self.key),
            kind: self.kind,
            value: if self.kind == PartKind::File { self.file.clone() } else { text(&self.value) },
            content_type: text(&self.content_type),
            enabled: self.enabled,
            description: self.description.clone(),
        }
    }
}

impl RequestTab {
    /// Rows with something in them (the last, empty row is not part of the request).
    pub fn multipart_parts(&self, cx: &App) -> Vec<MultipartPart> {
        self.parts.iter().filter(|row| !row.is_empty(cx)).map(|row| row.to_part(cx)).collect()
    }
}

impl Workbench {
    fn part_row(tab_id: u64, part: &MultipartPart, window: &mut Window, cx: &mut Context<Self>) -> PartRow {
        let mut make = |text: &str, placeholder: &'static str| {
            let text = text.to_string();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(text, window, cx);
                state
            });
            let sub = cx.subscribe_in(&input, window, move |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.on_tab_edited(tab_id, window, cx);
                    this.suggest_for(SuggestTarget::Input(input.clone()), &SuggestRole::Variables, window, cx);
                }
                InputEvent::PressEnter { secondary: true, .. } => this.send_tab(tab_id, window, cx),
                InputEvent::Blur => this.close_suggestions(cx),
                _ => {}
            });
            (input, sub)
        };
        let is_file = part.kind == PartKind::File;
        let (key, key_sub) = make(&part.key, "Name");
        let (value, value_sub) = make(if is_file { "" } else { &part.value }, "Value");
        let (content_type, type_sub) = make(&part.content_type, "Content type (auto)");
        PartRow {
            key,
            value,
            content_type,
            kind: part.kind,
            file: if is_file { part.value.clone() } else { String::new() },
            enabled: part.enabled,
            description: part.description.clone(),
            _subs: [key_sub, value_sub, type_sub],
        }
    }

    pub(super) fn part_rows(tab_id: u64, parts: &[MultipartPart], window: &mut Window, cx: &mut Context<Self>) -> Vec<PartRow> {
        let mut rows = parts.iter().map(|part| Self::part_row(tab_id, part, window, cx)).collect();
        Self::ensure_trailing_part(tab_id, &mut rows, window, cx);
        rows
    }

    pub(super) fn ensure_trailing_part(tab_id: u64, rows: &mut Vec<PartRow>, window: &mut Window, cx: &mut Context<Self>) {
        if rows.last().is_none_or(|row| !row.is_empty(cx)) {
            rows.push(Self::part_row(tab_id, &MultipartPart::text("", ""), window, cx));
        }
    }

    /// Changes one row as one undo step.
    pub(super) fn edit_parts(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>, edit: impl FnOnce(&mut Vec<PartRow>)) {
        self.push_undo(tab_id, cx);
        if let Some(tab) = self.tab_mut(tab_id) {
            edit(&mut tab.parts);
        }
        self.on_tab_edited(tab_id, window, cx);
    }
}
