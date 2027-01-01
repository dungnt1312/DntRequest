//! State of the "Add panel" / "Edit panel" window: title, saved request, environment, chart kind,
//! interval, the extract paths and the response of the last "Run". "Run" sends as the user; only
//! the masked response is kept.

use crate::request_log_service::LogHandle;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::collection_settings::CollectionSettings;
use req_core::dashboard_panel_extract::ExtractRule;
use req_core::dashboard_panel_store::{ChartKind, PanelRef, load_panel};
use req_core::response_value_rule::{Aggregate, ValueRule, ValueSource};
use req_core::workspace_store::{TreeNode, Workspace};
use serde_json::Value;

pub enum EditorClosed {
    Saved,
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Picker {
    Request,
    Environment,
}

/// Where the numbers come from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PanelKind {
    /// Every logged response of the request.
    Value,
    /// Sends of the panel itself, by hand or on a schedule.
    Refresh,
}

/// How the window opens.
pub enum EditorStart {
    New,
    Edit(PanelRef),
    /// "Chart this value…" of a response.
    Value { request: String, path: String },
}

/// The masked response the paths are tried on.
pub struct Loaded {
    /// `None`: the body is not JSON.
    pub json: Option<Value>,
    pub headers: Vec<(String, String)>,
    /// When it was stored; `None` = just received.
    pub at_ms: Option<u64>,
}

pub struct PanelEditor {
    pub(super) kind: PanelKind,
    pub(super) workspace: Workspace,
    pub(super) log: LogHandle,
    pub(super) editing: Option<PanelRef>,
    pub(super) title: Entity<InputState>,
    pub(super) items: Entity<InputState>,
    pub(super) x: Entity<InputState>,
    pub(super) y: Entity<InputState>,
    pub(super) value: Entity<InputState>,
    pub(super) request: Option<String>,
    pub(super) requests: Vec<String>,
    pub(super) environment: Option<String>,
    pub(super) environments: Vec<String>,
    pub(super) picker: Option<Picker>,
    pub(super) chart: ChartKind,
    pub(super) minutes: Option<u32>,
    pub(super) running: bool,
    pub(super) source: ValueSource,
    pub(super) path: Entity<InputState>,
    pub(super) aggregate: Aggregate,
    pub(super) bucket_minutes: Option<u32>,
    pub(super) unit: Entity<InputState>,
    /// Or why there is none.
    pub(super) response: Option<Result<Loaded, String>>,
    pub(super) error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorClosed> for PanelEditor {}

/// The last name of a path: `$.data.total` is "total".
fn title_of(path: &str) -> String {
    let name = path.rsplit(['.', '\'']).find(|part| part.chars().any(char::is_alphabetic)).unwrap_or(path);
    name.split('[').next().unwrap_or(name).to_string()
}

fn requests_in(nodes: &[TreeNode], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            TreeNode::Folder { children, .. } => requests_in(children, out),
            TreeNode::Request { path, .. } if path.parent().is_some() => out.push(path.as_str().to_string()),
            TreeNode::Request { .. } => {}
        }
    }
}

impl PanelEditor {
    pub fn new(workspace: Workspace, log: LogHandle, start: EditorStart, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (editing, prefill) = match start {
            EditorStart::New => (None, None),
            EditorStart::Edit(id) => (Some(id), None),
            EditorStart::Value { request, path } => (None, Some((request, path))),
        };
        let loaded = editing.as_ref().map(|id| load_panel(&workspace, id));
        let error = loaded.as_ref().and_then(|r| r.as_ref().err()).map(|e| format!("{e:#}").into());
        let mut panel = loaded.and_then(Result::ok).unwrap_or_default();
        if let Some((request, path)) = prefill {
            panel.title = title_of(&path);
            panel.request = request;
            panel.response_value = Some(ValueRule { path, ..Default::default() });
        }
        let kind = if panel.response_value.is_some() { PanelKind::Value } else { PanelKind::Refresh };
        let value_rule = panel.response_value.clone().unwrap_or_default();
        let mut subs = Vec::new();
        let mut input = |value: Option<String>, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let entity = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value.unwrap_or_default(), window, cx);
                state
            });
            subs.push(cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
            entity
        };
        let title = input(Some(panel.title.clone()), "Orders per day", window, cx);
        let items = input(panel.rule.items.clone(), "$.data[*]", window, cx);
        let x = input(panel.rule.x.clone(), "$.day", window, cx);
        let y = input(panel.rule.y.clone(), "$.orders", window, cx);
        let value = input(panel.rule.value.clone(), "$.total", window, cx);
        let path = input(Some(value_rule.path), "$.data.total", window, cx);
        let unit = input(Some(value_rule.unit), "orders, ms, ₫", window, cx);
        let mut requests = Vec::new();
        requests_in(&workspace.tree().unwrap_or_default(), &mut requests);
        let new = editing.is_none();
        let mut this = Self {
            kind,
            source: value_rule.source,
            path,
            aggregate: value_rule.aggregate,
            bucket_minutes: value_rule.bucket_minutes,
            unit,
            workspace,
            log,
            editing,
            title,
            items,
            x,
            y,
            value,
            request: None,
            requests,
            environment: None,
            environments: Vec::new(),
            picker: None,
            chart: panel.chart,
            minutes: if new { Some(5) } else { panel.refresh_minutes },
            running: false,
            response: None,
            error,
            _subs: subs,
        };
        if !panel.request.is_empty() {
            this.choose_request(panel.request, cx);
            this.environment = panel.environment;
            this.load_stored(cx);
        }
        this
    }

    pub(super) fn choose_request(&mut self, request: String, cx: &mut Context<Self>) {
        let collection = request.split('/').next().unwrap_or_default().to_string();
        let same = self.request.as_deref().is_some_and(|r| r.split('/').next() == Some(&collection));
        self.environments = CollectionEnvironments::open(&self.workspace, &collection).and_then(|e| e.list()).unwrap_or_default();
        if self.kind == PanelKind::Value {
            if !same {
                self.environment = None;
            }
        } else if !same {
            let default = CollectionSettings::load_or_create(&self.workspace, &collection).ok().and_then(|s| s.default_environment);
            self.environment = default.filter(|d| self.environments.contains(d)).or_else(|| self.environments.first().cloned());
        }
        self.request = Some(request);
        self.response = None;
        self.picker = None;
        self.load_stored(cx);
        cx.notify();
    }

    /// Each kind means something else by its environment, so the choice starts anew.
    pub(super) fn set_kind(&mut self, kind: PanelKind, cx: &mut Context<Self>) {
        if self.kind == kind {
            return;
        }
        self.kind = kind;
        self.environment = None;
        if kind == PanelKind::Refresh {
            self.response = None;
            self.request.take().into_iter().for_each(|request| self.choose_request(request, cx));
        }
        self.load_stored(cx);
        cx.notify();
    }

    pub(super) fn rule(&self, cx: &App) -> ExtractRule {
        let text = |input: &Entity<InputState>| Some(input.read(cx).value().trim().to_string()).filter(|t| !t.is_empty());
        // A stat reads one value; the other kinds read a series.
        if self.chart == ChartKind::Stat || (self.chart == ChartKind::Line && text(&self.value).is_some()) {
            ExtractRule { value: text(&self.value), ..Default::default() }
        } else {
            ExtractRule { items: text(&self.items), x: text(&self.x), y: text(&self.y), value: None }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::title_of;

    #[test]
    fn a_prefilled_panel_is_named_after_its_field() {
        assert_eq!(["$.data.total", "$.rows[2].price", "$['odd key']", "$.list[0]", "$"].map(title_of), ["total", "price", "odd key", "list", "$"]);
    }
}
