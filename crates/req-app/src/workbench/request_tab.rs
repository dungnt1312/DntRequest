//! One open request tab: its inputs (URL, tables, body editor, auth fields), the saved copy it is
//! compared with (dirty dot), and its last response. `to_doc` reads the inputs back into the
//! `RequestDoc` stored on disk; `tab_inputs` builds them from one.

use super::hook_pane::HookPane;
use super::key_value_table::KvTable;
use super::multipart_rows::PartRow;
use super::rule_rows::{AssertionRow, CaptureRow, RunRulesInputs};
use super::response_state::ResponsePanel;
use super::tab_history::TabHistory;
use gpui_kit::component::input::{EditorState, InputState, RangeDecorationCollection};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::request_captures::Capture;

use req_core::request_model::{AuthConfig, RequestBody, RequestDoc};
use req_core::request_settings::RequestSettings;
use req_core::url_path_variables::path_variable_rows;
use req_core::url_query_codec::split_url_query;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Section {
    Params,
    Headers,
    Body,
    Auth,
    Captures,
    Assertions,
    /// Scripts around the send, and which inherited ones it leaves out.
    Hooks,
    Docs,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BodyKind {
    None,
    Raw,
    Form,
    Multipart,
    Binary,
    Graphql,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AuthKind {
    None,
    /// From the nearest parent folder that sets one.
    Inherit,
    Bearer,
    Basic,
    ApiKey,
    Oauth2,
}

pub(crate) enum ResponseState {
    Empty,
    Sending,
    /// A response is shown; `RequestTab::response_panel` holds it.
    Done,
    /// `error` is for the user's own screen; whoever else asks gets `public`, without what a command said.
    Failed { error: String, public: String },
    /// Nothing was sent: a secret would have left for a host that is not allowed. `add_host` is
    /// (host pattern, collection).
    Blocked { reason: String, add_host: Option<(String, String)> },
    /// Nothing was sent: the caller policy, or the user, said no.
    Denied(String),
}

/// Stops the send of a tab that is cancelled or closed: its open question is answered "no".
#[derive(Default)]
pub(crate) struct SendCancel(pub Arc<AtomicBool>);

impl Drop for SendCancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Raw body types offered as buttons: (label, content type, editor language).
pub(crate) const RAW_TYPES: [(&str, &str, &str); 3] = [("JSON", "application/json", "json"), ("Text", "text/plain", "text"), ("XML", "application/xml", "text")];

pub(crate) struct RequestTab {
    pub id: u64,
    /// `None` = a draft that was never saved.
    pub path: Option<ItemPath>,
    pub method: String,
    pub url: Entity<InputState>,
    pub params: KvTable,
    pub path_variables: KvTable,
    pub headers: KvTable,
    pub form: KvTable,
    pub parts: Vec<PartRow>,
    pub binary_path: String,
    pub binary_type: Entity<InputState>,
    /// The switches of the Settings section; its typed values are in the inputs below.
    pub settings: RequestSettings,
    pub timeout: Entity<InputState>,
    pub max_redirects: Entity<InputState>,
    pub proxy_url: Entity<InputState>,
    pub captures: Vec<CaptureRow>,
    /// Captures somebody else wrote that wait for the user's yes; see `capture_confirmation`.
    pub waiting: Vec<Capture>,
    /// They are applied all the same, by the setting "Agent approvals". They stay in `waiting`: a save is no yes to them.
    pub captures_let_through: bool,
    /// Where they would send to; `None` = not known.
    pub waiting_for: Option<Vec<String>>,
    pub assertions: Vec<AssertionRow>,
    pub run: RunRulesInputs,
    pub hook_pane: Entity<HookPane>,
    pub _hook_sub: Subscription,
    pub body_kind: BodyKind,
    pub content_type: String,
    pub body: Entity<EditorState>,
    pub graphql: super::graphql_section::GraphqlInputs,
    pub auth_kind: AuthKind,
    pub token: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub api_key: Entity<InputState>,
    pub api_value: Entity<InputState>,
    pub api_in_query: bool,
    /// Markdown notes (`docs` of the file) and whether they are shown rendered.
    pub docs: Entity<EditorState>,
    pub docs_preview: bool,
    /// The reusable tab of single clicks in the tree (italic).
    pub preview: bool,
    pub history: TabHistory,
    /// Variable marks of the body editor, and whether they are current.
    pub body_marks: RangeDecorationCollection,
    pub body_marked: bool,
    /// What is on disk (or the empty draft): the tab is dirty when `to_doc` differs.
    pub saved: RequestDoc,
    pub dirty: bool,
    /// The file changed on disk (AI / MCP / another program) while this tab had unsaved edits.
    pub changed_on_disk: bool,
    pub section: Section,
    pub response: ResponseState,
    pub response_panel: Entity<ResponsePanel>,
    /// The collection whose secrets the last send could use; its response may hold them.
    pub sent_from: Option<String>,
    /// The environment of the last send; `None` = none.
    pub sent_environment: Option<String>,
    /// `{{variables}}` missing from the environment at the last send.
    pub unresolved: Vec<String>,
    /// Bumped per send; a result of an older send (or a cancelled one) is dropped.
    pub send_generation: u64,
    pub send_cancel: SendCancel,
    pub _subs: Vec<Subscription>,
}

impl RequestTab {
    pub fn title(&self) -> String {
        self.path.as_ref().map(|p| p.name().to_string()).unwrap_or_else(|| "New request".into())
    }

    /// A request directly in the workspace root and a draft have none.
    pub fn collection(&self) -> Option<String> {
        self.path.as_ref().and_then(|path| path.parent().map(|_| path.collection().to_string()))
    }

    /// `doc` is in the file at `path`, and the tab is about that file from now on.
    pub fn now_saved_at(&mut self, path: &ItemPath, doc: RequestDoc) {
        self.path = Some(path.clone());
        self.saved = doc;
        self.preview = false;
        self.dirty = false;
        self.changed_on_disk = false;
    }

    /// The request as the inputs describe it. A query typed in the URL box counts as params.
    pub fn to_doc(&self, cx: &App) -> RequestDoc {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let (url, typed_params) = split_url_query(text(&self.url).trim());
        let mut params = self.params.to_pairs(cx);
        params.extend(typed_params);
        let body = match self.body_kind {
            BodyKind::None => RequestBody::None,
            BodyKind::Raw => RequestBody::Raw { content_type: self.content_type.clone(), text: self.body.read(cx).value().to_string() },
            BodyKind::Form => RequestBody::Form { fields: self.form.to_pairs(cx) },
            BodyKind::Multipart => RequestBody::Multipart { parts: self.multipart_parts(cx) },
            BodyKind::Binary => RequestBody::Binary { path: self.binary_path.clone(), content_type: text(&self.binary_type) },
            BodyKind::Graphql => self.graphql.to_body(cx),
        };
        let auth = match self.auth_kind {
            AuthKind::None => AuthConfig::None,
            AuthKind::Inherit => AuthConfig::Inherit,
            AuthKind::Bearer => AuthConfig::Bearer { token: text(&self.token) },
            AuthKind::Basic => AuthConfig::Basic { username: text(&self.username), password: text(&self.password) },
            AuthKind::Oauth2 => AuthConfig::Oauth2,
            AuthKind::ApiKey => AuthConfig::ApiKey { key: text(&self.api_key), value: text(&self.api_value), in_query: self.api_in_query },
        };
        let hooks = self.hook_pane.read(cx).now(cx);
        RequestDoc {
            method: self.method.clone(),
            path_variables: path_variable_rows(&url, &self.path_variables.to_pairs(cx)),
            url,
            params,
            headers: self.headers.to_pairs(cx),
            body,
            auth,
            docs: self.docs.read(cx).value().to_string(),
            settings: self.sending_settings(cx),
            captures: self.capture_rules(cx),
            assertions: self.assertion_rules(cx),
            run: self.run_rules(cx),
            hooks: hooks.hooks,
            skip_inherited: hooks.skip,
        }
    }

    /// The single-line inputs on screen right now.
    pub fn visible_inputs(&self) -> Vec<Entity<InputState>> {
        let mut inputs = vec![self.url.clone()];
        let table = match self.section {
            Section::Params => Some(&self.params),
            Section::Headers => Some(&self.headers),
            Section::Body if self.body_kind == BodyKind::Form => Some(&self.form),
            _ => None,
        };
        if let Some(table) = table.filter(|t| !t.is_bulk()) {
            inputs.extend(table.rows.iter().flat_map(|r| [r.key.clone(), r.value.clone(), r.description.clone()]));
        }
        if self.section == Section::Params {
            inputs.extend(self.path_variables.rows.iter().flat_map(|r| [r.value.clone(), r.description.clone()]));
        }
        match (self.section, self.body_kind) {
            (Section::Body, BodyKind::Multipart) => inputs.extend(self.parts.iter().flat_map(|r| [r.key.clone(), r.value.clone(), r.content_type.clone()])),
            (Section::Body, BodyKind::Binary) => inputs.push(self.binary_type.clone()),
            (Section::Assertions, _) => inputs.extend(self.assertions.iter().map(|r| r.expected.clone())),
            (Section::Body, BodyKind::Graphql) => inputs.push(self.graphql.operation.clone()),
            (Section::Settings, _) => inputs.push(self.proxy_url.clone()),
            _ => {}
        }
        if self.section == Section::Auth {
            inputs.extend(match self.auth_kind {
                AuthKind::None | AuthKind::Inherit | AuthKind::Oauth2 => Vec::new(),
                AuthKind::Bearer => vec![self.token.clone()],
                AuthKind::Basic => vec![self.username.clone()],
                AuthKind::ApiKey => vec![self.api_key.clone(), self.api_value.clone()],
            });
        }
        inputs
    }
}
