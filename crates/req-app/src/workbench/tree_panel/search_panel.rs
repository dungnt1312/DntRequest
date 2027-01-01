//! "Search in workspace" (Ctrl+Shift+F), the third view of the sidebar: the query and its options,
//! a debounced background search (a newer query cancels the running one) and the result cursor.

use crate::app_commands::actions::{SearchMatchCase, SearchRegex, SearchWholeWord};
use crate::app_commands::{ListDown, ListUp, SEARCH_CONTEXT};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::workspace_search::{SearchField, SearchHit, SearchQuery, search_workspace_cancellable};
use req_core::workspace_store::Workspace;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(150);

pub(super) struct OpenHit {
    pub path: ItemPath,
    pub field: SearchField,
}

#[derive(Clone, Copy)]
pub(super) enum Toggle {
    Case,
    Word,
    Regex,
}

/// One line of the result list: a request, then its hits.
pub(super) enum ResultRow {
    Request { path: ItemPath, method: String },
    Hit(usize),
}

pub(super) struct SearchPanel {
    workspace: Option<Workspace>,
    pub(super) input: Entity<InputState>,
    pub(super) query: SearchQuery,
    pub(super) hits: Vec<SearchHit>,
    pub(super) rows: Vec<ResultRow>,
    /// Index into `hits`.
    pub(super) selected: usize,
    pub(super) error: Option<SharedString>,
    pub(super) searching: bool,
    pub(super) scroll: ScrollHandle,
    generation: u64,
    cancel: Arc<AtomicBool>,
    _sub: Subscription,
}

impl EventEmitter<OpenHit> for SearchPanel {}

impl SearchPanel {
    pub(super) fn new(workspace: Option<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search in all requests"));
        let sub = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.run(cx),
            InputEvent::PressEnter { .. } => this.open_selected(cx),
            _ => {}
        });
        Self {
            workspace,
            input,
            query: SearchQuery::default(),
            hits: Vec::new(),
            rows: Vec::new(),
            selected: 0,
            error: None,
            searching: false,
            scroll: ScrollHandle::new(),
            generation: 0,
            cancel: Arc::default(),
            _sub: sub,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        // The files may have changed since the list was made.
        if !self.query.text.is_empty() {
            self.run(cx);
        }
    }

    pub(super) fn toggle(&mut self, which: Toggle, cx: &mut Context<Self>) {
        let flag = match which {
            Toggle::Case => &mut self.query.match_case,
            Toggle::Word => &mut self.query.whole_word,
            Toggle::Regex => &mut self.query.regex,
        };
        *flag = !*flag;
        self.run(cx);
    }

    /// Searches after a short pause; the previous search is told to stop.
    fn run(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.generation += 1;
        let generation = self.generation;
        self.query.text = self.input.read(cx).value().to_string();
        let Some(ws) = self.workspace.clone().filter(|_| !self.query.text.is_empty()) else {
            self.show(Ok(Vec::new()), cx);
            return;
        };
        self.searching = true;
        cx.notify();
        let (query, cancel) = (self.query.clone(), self.cancel.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let result = cx.background_spawn(async move { search_workspace_cancellable(&ws, &query, &cancel) }).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.show(result, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show(&mut self, result: anyhow::Result<Vec<SearchHit>>, cx: &mut Context<Self>) {
        self.searching = false;
        (self.hits, self.error) = match result {
            Ok(hits) => (hits, None),
            Err(err) => (Vec::new(), Some(format!("{err:#}").into())),
        };
        self.rows.clear();
        for (at, hit) in self.hits.iter().enumerate() {
            if at == 0 || self.hits[at - 1].path != hit.path {
                self.rows.push(ResultRow::Request { path: hit.path.clone(), method: hit.method.clone() });
            }
            self.rows.push(ResultRow::Hit(at));
        }
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify();
    }

    fn move_by(&mut self, step: isize, cx: &mut Context<Self>) {
        self.selected = self.selected.saturating_add_signed(step).min(self.hits.len().saturating_sub(1));
        if let Some(row) = self.rows.iter().position(|r| matches!(r, ResultRow::Hit(at) if *at == self.selected)) {
            // The request line above its first hit stays visible.
            let row = if row > 0 && step < 0 && matches!(self.rows[row - 1], ResultRow::Request { .. }) { row - 1 } else { row };
            self.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    pub(super) fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at;
        self.open_selected(cx);
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(hit) = self.hits.get(self.selected) {
            cx.emit(OpenHit { path: hit.path.clone(), field: hit.field });
            cx.notify();
        }
    }

    /// Esc: true when there was a query to clear.
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.input.read(cx).value().is_empty() {
            return false;
        }
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.run(cx);
        true
    }

    pub(super) fn keys(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        panel
            .key_context(SEARCH_CONTEXT)
            .on_action(cx.listener(|this, _: &ListUp, _, cx| this.move_by(-1, cx)))
            .on_action(cx.listener(|this, _: &ListDown, _, cx| this.move_by(1, cx)))
            .on_action(cx.listener(|this, _: &SearchMatchCase, _, cx| this.toggle(Toggle::Case, cx)))
            .on_action(cx.listener(|this, _: &SearchWholeWord, _, cx| this.toggle(Toggle::Word, cx)))
            .on_action(cx.listener(|this, _: &SearchRegex, _, cx| this.toggle(Toggle::Regex, cx)))
    }
}
