//! The response side of one request tab, as its own entity: what came back, which view shows it,
//! the filter, the folded tree and the history / example shown instead. `response_panel/` draws it.

use super::{Workbench, WorkbenchEvent};
use super::response_panel::example_form::ExampleForm;
use super::response_panel::example_list::ExampleList;
use super::response_panel::history_view::History;
use super::response_panel::{HookOutput, HooksOfSend, ShowSentRequests};
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::*;
use req_core::http_request_sender::ResponseData;
use req_core::item_path::ItemPath;
use req_core::json_tree_rows::JsonTree;
use req_core::response_body_analysis::{AnalyzedBody, BodyShape};
use req_core::response_examples_store::ResponseExample;
use req_core::response_filter::Filtered;
use req_core::response_text_lines::TextRows;
use req_core::send_record::MaskedSendRecord;
use req_core::sent_echo::SentEcho;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MetaTab {
    Body,
    Headers,
    Cookies,
    Timing,
    /// Assertions and captures.
    Tests,
    /// What the hooks around the send said and changed.
    Hooks,
    Sent,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BodyView {
    Pretty,
    Raw,
    Tree,
    Preview,
}

/// A finished send, prepared off the UI thread.
pub(crate) struct Arrived {
    pub data: Arc<ResponseData>,
    /// The error text when a large body could not be read back from disk.
    pub body: Result<Arc<AnalyzedBody>, String>,
    pub echo: Option<SentEcho>,
    pub record: Box<MaskedSendRecord>,
}

/// Shown over the response until "Back".
pub(crate) enum Aside {
    History(History),
    Examples(ExampleList),
    Example(Box<ResponseExample>),
}

#[derive(Default)]
pub(crate) struct TreeView {
    pub tree: Option<Arc<JsonTree>>,
    pub building: bool,
    pub expanded: HashSet<u32>,
    /// Row numbers on screen.
    pub visible: Vec<u32>,
    /// Set by a plain-text filter.
    pub keep: Option<Vec<bool>>,
}

pub(crate) struct ResponsePanel {
    pub workbench: WeakEntity<Workbench>,
    pub shown: Option<Arrived>,
    /// Room for the toolbars, told by the workbench before it draws.
    pub width: f32,
    pub meta: MetaTab,
    pub view: BodyView,
    /// Read-only code view of a body of ordinary size.
    pub editor: Entity<EditorState>,
    _find: Subscription,
    /// Set instead of the editor text when the text is too large for it.
    pub rows: Option<TextRows>,
    pub wrap: bool,
    pub line_numbers: bool,
    pub filter: Entity<InputState>,
    /// The search field of the Body or Headers tab is open, also without a text in it.
    pub search_open: bool,
    pub filter_generation: u64,
    /// `None` without a filter; the error is shown under the box.
    pub filtered: Option<Result<Arc<Filtered>, String>>,
    pub tree: TreeView,
    pub preview: Option<TextRows>,
    pub image: Option<Arc<Image>>,
    /// Events of the running or the last streamed answer.
    pub stream: Option<super::response_panel::StreamPane>,
    pub header_filter: Entity<InputState>,
    /// The Sent tab shows real secret values.
    pub revealed: bool,
    /// The hooks of the last send, also of one without an answer.
    pub hooks: Entity<HookOutput>,
    pub aside: Option<Aside>,
    /// Name and note of an example while they are asked for.
    pub example_form: Option<ExampleForm>,
    pub menu: crate::ui::ui_context_menu::OpenMenu,
    _subs: Vec<Subscription>,
}

impl ResponsePanel {
    pub fn new(workbench: WeakEntity<Workbench>, editor: Entity<EditorState>, find: Subscription, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("JSONPath or text, e.g. $.data[*].id"));
        let header_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search headers"));
        let hooks = cx.new(|_| HookOutput::default());
        let subs = vec![
            cx.subscribe(&hooks, |this, _, sent: &ShowSentRequests, cx| {
                let id = sent.0.clone();
                this.workbench.update(cx, |_, cx| cx.emit(WorkbenchEvent::ShowSend(id))).ok();
            }),
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter_changed(window, cx);
                }
            }),
            cx.subscribe(&header_filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            workbench,
            shown: None,
            width: 0.,
            meta: MetaTab::Body,
            view: BodyView::Pretty,
            editor,
            _find: find,
            rows: None,
            wrap: true,
            line_numbers: true,
            filter,
            search_open: false,
            filter_generation: 0,
            filtered: None,
            tree: TreeView::default(),
            preview: None,
            image: None,
            stream: None,
            header_filter,
            revealed: false,
            hooks,
            aside: None,
            example_form: None,
            menu: None,
            _subs: subs,
        }
    }

    /// Forgets the response (a new send starts).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.rows = None;
        self.filtered = None;
        self.filter_generation += 1;
        self.tree = TreeView::default();
        self.preview = None;
        self.image = None;
        self.stream = None;
        self.revealed = false;
        self.aside = None;
        self.example_form = None;
        self.show_hooks(HooksOfSend::default(), cx);
    }

    /// Always from a record, which is masked.
    pub fn show_hooks(&mut self, hooks: HooksOfSend, cx: &mut Context<Self>) {
        self.hooks.update(cx, |shown, cx| shown.show(hooks, cx));
        cx.notify();
    }

    pub fn show(&mut self, arrived: Arrived, window: &mut Window, cx: &mut Context<Self>) {
        let stream = self.stream.take().filter(|_| arrived.data.stream.is_some());
        self.clear(cx);
        self.stream = stream;
        // A tab the new response does not have would leave the area empty.
        let no_tests = arrived.record.tests.is_empty() && arrived.record.captures.is_empty();
        let is_missing = match self.meta {
            MetaTab::Sent => arrived.echo.is_none(),
            MetaTab::Tests => no_tests,
            MetaTab::Hooks => arrived.record.hooks.is_empty(),
            _ => false,
        };
        if is_missing {
            self.meta = MetaTab::Body;
        }
        self.show_hooks(HooksOfSend::of(&arrived.record), cx);
        if let Ok(body) = &arrived.body {
            let shape = body.shape;
            if matches!(shape, BodyShape::Image(_)) {
                self.view = BodyView::Preview;
            } else if self.view == BodyView::Tree && shape != BodyShape::Json {
                self.view = BodyView::Pretty;
            } else if self.view == BodyView::Preview && !matches!(shape, BodyShape::Html | BodyShape::Svg) {
                self.view = BodyView::Pretty;
            }
        }
        self.shown = Some(arrived);
        // The filter text stays: sending again to watch one field is common.
        self.filter_changed(window, cx);
        self.refresh_body(window, cx);
    }

    pub fn analyzed(&self) -> Option<Arc<AnalyzedBody>> {
        self.shown.as_ref()?.body.as_ref().ok().cloned()
    }

    /// The saved request of the tab this panel belongs to. Not while the workbench is being
    /// updated; compares ids only, as this panel itself cannot be read meanwhile.
    pub fn request_path(&self, cx: &Context<Self>) -> Option<ItemPath> {
        let workbench = self.workbench.upgrade()?;
        let me = cx.entity_id();
        workbench.read(cx).tabs.iter().find(|tab| tab.response_panel.entity_id() == me)?.path.clone()
    }
}
