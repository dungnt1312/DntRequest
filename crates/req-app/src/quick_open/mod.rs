//! The quick-open overlay (Ctrl+K): fuzzy search over requests and, below them, commands; ">" commands only, "@method" filter,
//! "#" environments. The request index is built off the UI thread and rebuilt when the workspace
//! changes; large indexes are also searched off the UI thread, so typing never waits.

mod quick_open_items;
mod quick_open_view;

use crate::app_commands::CommandId;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use quick_open_items::{Item, Mode, parse};
use req_core::item_path::ItemPath;
use req_core::request_search_index::RequestIndex;
use req_core::workspace_store::{Workspace, change_counter};
use std::path::PathBuf;
use std::sync::Arc;

/// Above this many requests a keystroke is scored in the background (2000 take up to ~12 ms).
const BACKGROUND_FROM: usize = 300;

pub enum QuickOpenEvent {
    Open { path: ItemPath, new_tab: bool },
    Run(CommandId),
    Environment(Option<String>),
}

/// What the app knows at the moment the overlay opens.
pub struct OpenContext {
    pub workspace: Option<Workspace>,
    pub recent: Vec<String>,
    pub environments: Vec<String>,
    pub environment: Option<String>,
}

pub struct QuickOpen {
    input: Entity<InputState>,
    index: Arc<RequestIndex>,
    /// Folder and `change_counter()` of the newest index build; `None` = never built.
    built_at: Option<(PathBuf, u64)>,
    indexing: bool,
    recent: Vec<String>,
    environments: Vec<String>,
    environment: Option<String>,
    items: Vec<Item>,
    selected: usize,
    scroll: ScrollHandle,
    /// Bumped per query: results of an older one are dropped.
    generation: u64,
    searching: bool,
    /// Enter pressed before the results arrived: (new tab).
    pick_when_ready: Option<bool>,
    _sub: Subscription,
}

impl EventEmitter<QuickOpenEvent> for QuickOpen {}

impl QuickOpen {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search requests and commands · > commands only · @method · # environments"));
        let sub = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(cx);
            }
        });
        Self {
            input,
            index: Arc::default(),
            built_at: None,
            indexing: false,
            recent: Vec::new(),
            environments: Vec::new(),
            environment: None,
            items: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            generation: 0,
            searching: false,
            pick_when_ready: None,
            _sub: sub,
        }
    }

    /// Is it already showing the mode `prefix` opens?
    pub fn is_in_mode(&self, prefix: &str, cx: &App) -> bool {
        let value = self.input.read(cx).value();
        std::mem::discriminant(&parse(&value).0) == std::mem::discriminant(&parse(prefix).0)
    }

    pub fn open(&mut self, prefix: &str, context: OpenContext, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_when_ready = None;
        self.recent = context.recent;
        self.environments = context.environments;
        self.environment = context.environment;
        let prefix = prefix.to_string();
        self.input.update(cx, |input, cx| {
            input.set_value(prefix, window, cx);
            input.focus(window, cx);
        });
        // The last index answers at once; a fresh one catches edits made by other programs.
        if let Some(ws) = context.workspace {
            self.rebuild(ws, cx);
        }
        self.search(cx);
    }

    /// Rebuilds when the workspace changed since the last build, or is another one.
    pub fn refresh_if_stale(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        if let Some(ws) = workspace
            && self.built_at.as_ref().is_none_or(|(root, at)| root != ws.root() || *at != change_counter())
        {
            self.rebuild(ws, cx);
        }
    }

    fn rebuild(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        let at = (ws.root().to_path_buf(), change_counter());
        // The requests of another project are not offered for a moment either.
        if self.built_at.as_ref().is_some_and(|(root, _)| *root != at.0) {
            self.index = Arc::default();
        }
        self.built_at = Some(at.clone());
        self.indexing = true;
        let task = cx.background_spawn(async move { RequestIndex::build(&ws) });
        cx.spawn(async move |this, cx| {
            let built = task.await;
            this.update(cx, |this, cx| {
                // A newer build is on its way.
                if this.built_at.as_ref() != Some(&at) {
                    return;
                }
                this.indexing = false;
                match built {
                    Ok(index) => this.index = Arc::new(index),
                    Err(err) => req_core::error_log::note_error("couldn't index the workspace", err.as_ref()),
                }
                this.refresh_results(cx);
            })
            .ok();
        })
        .detach();
    }

    /// A new query: the cursor returns to the top.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        self.refresh_results(cx);
        // The environment picker starts on the one in use.
        if let Some(at) = self.items.iter().position(|item| matches!(item, Item::Environment { current: true, .. })) {
            self.selected = at;
            self.scroll.scroll_to_item(at);
        }
    }

    fn refresh_results(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let value = self.input.read(cx).value().to_string();
        let (mode, text) = parse(&value);
        let method = match &mode {
            Mode::Method(method) => Some(method.clone()),
            Mode::Requests => None,
            Mode::Commands => return self.show(quick_open_items::commands(text), cx),
            Mode::Environments => return self.show(quick_open_items::environments(text, &self.environments, self.environment.as_deref()), cx),
        };
        let find = |index: &RequestIndex, text: &str, method: Option<&str>, recent: &[String]| match method {
            Some(_) => quick_open_items::requests(index, text, method, recent),
            None => quick_open_items::requests_then_commands(index, text, recent),
        };
        if self.index.entries.len() < BACKGROUND_FROM {
            let items = find(&self.index, text, method.as_deref(), &self.recent);
            return self.show(items, cx);
        }
        self.searching = true;
        let (index, text, recent) = (self.index.clone(), text.to_string(), self.recent.clone());
        let task = cx.background_spawn(async move { find(&index, &text, method.as_deref(), &recent) });
        cx.spawn(async move |this, cx| {
            let items = task.await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.show(items, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show(&mut self, items: Vec<Item>, cx: &mut Context<Self>) {
        self.items = items;
        self.searching = false;
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        if let Some(new_tab) = self.pick_when_ready.take() {
            self.pick(new_tab, cx);
        }
        cx.notify();
    }

    fn move_by(&mut self, step: isize, cx: &mut Context<Self>) {
        self.selected = quick_open_items::moved(self.selected, step, self.items.len());
        self.scroll.scroll_to_item(self.selected);
        cx.notify();
    }

    fn pick(&mut self, new_tab: bool, cx: &mut Context<Self>) {
        // Never act on the results of an earlier query.
        if self.searching {
            self.pick_when_ready = Some(new_tab);
            return;
        }
        let event = match self.items.get(self.selected) {
            Some(Item::Request { path, .. }) => QuickOpenEvent::Open { path: path.clone(), new_tab },
            Some(Item::Command { id, .. }) => QuickOpenEvent::Run(*id),
            Some(Item::Environment { name, .. }) => QuickOpenEvent::Environment(name.clone()),
            None => return,
        };
        cx.emit(event);
    }
}
