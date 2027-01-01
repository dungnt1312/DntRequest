//! Builds the inputs of a tab from a `RequestDoc`, and rebuilds them in place (undo, draft
//! restore, a file changed on disk).

use super::Workbench;
use super::docs_section::docs_state;
use super::workbench_lookups::new_tab_id;
use super::graphql_section::{GraphqlInputs, SchemaState};
use super::key_value_table::TableKind;
use super::request_tab::{AuthKind, BodyKind, RequestTab, ResponseState, Section, SendCancel};
use super::response_state::ResponsePanel;
use super::variables::{SuggestRole, SuggestTarget};
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::*;
use req_core::graphql_schema::read_schema;
use req_core::hook_editor_state::HookTexts;
use req_core::item_path::ItemPath;
use req_core::request_model::{AuthConfig, RequestBody, RequestDoc};
use req_core::request_settings::ProxySetting;

fn language_of(content_type: &str) -> &'static str {
    if content_type.contains("json") { "json" } else { "text" }
}

impl Workbench {
    pub(crate) fn build_tab(&mut self, path: Option<ItemPath>, doc: RequestDoc, window: &mut Window, cx: &mut Context<Self>) -> RequestTab {
        self.build_tab_as(new_tab_id(), path, doc, window, cx)
    }

    /// Builds the inputs of tab `id` from `doc`; every edit calls `on_tab_edited(id)`.
    fn build_tab_as(&mut self, id: u64, path: Option<ItemPath>, doc: RequestDoc, window: &mut Window, cx: &mut Context<Self>) -> RequestTab {
        // As `to_doc` gives it back.
        let doc = doc.with_path_variables_of_url();
        let mut subs = Vec::new();
        let mut input = |value: &str, placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            let value = value.to_string();
            let entity = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder).masked(masked);
                state.set_value(value, window, cx);
                state
            });
            subs.push(cx.subscribe_in(&entity, window, move |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.on_tab_edited(id, window, cx);
                    this.suggest_for(SuggestTarget::Input(input.clone()), &SuggestRole::Variables, window, cx);
                }
                InputEvent::PressEnter { .. } => this.send_tab(id, window, cx),
                InputEvent::Blur => {
                    this.close_suggestions(cx);
                    // A query typed into the URL box moves to the params table once the box is left.
                    if this.tab(id).is_some_and(|t| t.url == *input) {
                        this.absorb_typed_query(id, window, cx);
                    }
                }
                InputEvent::Focus => {}
            }));
            entity
        };
        let url = input(&doc.url, "https://api.example.com/users or {{base_url}}/users", false, window, cx);
        let (token, username, password, api_key, api_value, api_in_query) = match &doc.auth {
            AuthConfig::Bearer { token } => (token.as_str(), "", "", "", "", false),
            AuthConfig::Basic { username, password } => ("", username.as_str(), password.as_str(), "", "", false),
            AuthConfig::ApiKey { key, value, in_query } => ("", "", "", key.as_str(), value.as_str(), *in_query),
            AuthConfig::None | AuthConfig::Inherit | AuthConfig::Oauth2 => ("", "", "", "", "", false),
        };
        let token = input(token, "Token ({{variables}} allowed)", false, window, cx);
        let username = input(username, "Username", false, window, cx);
        let password = input(password, "Password", true, window, cx);
        let api_key = input(api_key, "Header or parameter name, e.g. X-API-Key", false, window, cx);
        let api_value = input(api_value, "Value", false, window, cx);
        let (body_kind, content_type, body_text, form_fields) = match &doc.body {
            RequestBody::None => (BodyKind::None, "application/json".to_string(), String::new(), Vec::new()),
            RequestBody::Raw { content_type, text } => (BodyKind::Raw, content_type.clone(), text.clone(), Vec::new()),
            RequestBody::Form { fields } => (BodyKind::Form, "application/json".to_string(), String::new(), fields.clone()),
            RequestBody::Multipart { .. } => (BodyKind::Multipart, "application/json".to_string(), String::new(), Vec::new()),
            RequestBody::Binary { .. } => (BodyKind::Binary, "application/json".to_string(), String::new(), Vec::new()),
            RequestBody::Graphql { .. } => (BodyKind::Graphql, "application/json".to_string(), String::new(), Vec::new()),
        };
        let parts = match &doc.body {
            RequestBody::Multipart { parts } => parts.as_slice(),
            _ => &[],
        };
        let (binary_path, binary_type) = match &doc.body {
            RequestBody::Binary { path, content_type } => (path.clone(), content_type.as_str()),
            _ => Default::default(),
        };
        let (query, variables, operation) = match &doc.body {
            RequestBody::Graphql { query, variables, operation_name } => (query.clone(), variables.clone(), operation_name.as_str()),
            _ => Default::default(),
        };
        let operation = input(operation, "Only when the query holds several", false, window, cx);
        let binary_type = input(binary_type, "Automatic, from the file name", false, window, cx);
        let settings = &doc.settings;
        let timeout = input(&settings.timeout_seconds.map(|s| s.to_string()).unwrap_or_default(), "Default", false, window, cx);
        let max_redirects = input(&settings.max_redirects.to_string(), "10", false, window, cx);
        let proxy_url = match &settings.proxy {
            ProxySetting::Url { url } => url.as_str(),
            _ => "",
        };
        let proxy_url = input(proxy_url, "http://127.0.0.1:8888", false, window, cx);
        let language = language_of(&content_type);
        let mut editor = |text: String, language: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let editor = cx.new(|cx| {
                let mut state = EditorState::new(window, cx).language(language).line_number(true).soft_wrap(true);
                state.set_value(text, window, cx);
                state
            });
            subs.push(cx.subscribe_in(&editor, window, move |this, editor, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.on_tab_edited(id, window, cx);
                    this.suggest_for(SuggestTarget::Editor(editor.clone()), &SuggestRole::Variables, window, cx);
                }
                InputEvent::Blur => this.close_suggestions(cx),
                _ => {}
            }));
            editor
        };
        let body = editor(body_text, language, window, cx);
        let schema = self.workspace.as_ref().zip(path.as_ref()).filter(|_| body_kind == BodyKind::Graphql).and_then(|(ws, path)| read_schema(ws, path));
        let graphql = GraphqlInputs {
            query: editor(query, "text", window, cx),
            variables: editor(variables, "json", window, cx),
            operation,
            schema: schema.map(|schema| SchemaState::of(&schema)).unwrap_or_default(),
        };
        let body_marks = body.update(cx, |body, cx| body.create_range_decorations_collection(Vec::new(), cx));
        let docs = cx.new(|cx| docs_state(&doc.docs, window, cx));
        subs.push(cx.subscribe_in(&docs, window, move |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_tab_edited(id, window, cx);
            }
        }));
        let response_view = cx.new(|cx| EditorState::new(window, cx).language("json").line_number(true).soft_wrap(true).searchable(true));
        let response_find = Self::watch_find(&response_view, window, cx);
        let workbench = cx.weak_entity();
        let response_panel = cx.new(|cx| ResponsePanel::new(workbench, response_view, response_find, window, cx));
        subs.push(Self::watch_find(&body, window, cx));
        let section = if body_kind != BodyKind::None { Section::Body } else { Section::Params };
        let (hook_pane, hook_sub) = self.hook_pane(id, path.clone(), HookTexts::of(&doc), window, cx);
        let mut tab = RequestTab {
            id,
            path,
            method: doc.method.clone(),
            url,
            params: Self::kv_table(id, TableKind::Params, &doc.params, window, cx),
            path_variables: Self::path_variables_table(id, &doc.path_variables, window, cx),
            headers: Self::kv_table(id, TableKind::Headers, &doc.headers, window, cx),
            form: Self::kv_table(id, TableKind::Form, &form_fields, window, cx),
            parts: Self::part_rows(id, parts, window, cx),
            binary_path,
            binary_type,
            timeout,
            max_redirects,
            proxy_url,
            settings: doc.settings.clone(),
            captures: Self::capture_rows(id, &doc.captures, window, cx),
            waiting: Vec::new(),
            captures_let_through: false,
            waiting_for: None,
            assertions: Self::assertion_rows(id, &doc.assertions, window, cx),
            run: Self::run_rules_inputs(id, &doc.run, window, cx),
            hook_pane,
            _hook_sub: hook_sub,
            body_kind,
            content_type,
            body,
            graphql,
            auth_kind: match doc.auth {
                AuthConfig::None => AuthKind::None,
                AuthConfig::Inherit => AuthKind::Inherit,
                AuthConfig::Bearer { .. } => AuthKind::Bearer,
                AuthConfig::Basic { .. } => AuthKind::Basic,
                AuthConfig::ApiKey { .. } => AuthKind::ApiKey,
                AuthConfig::Oauth2 => AuthKind::Oauth2,
            },
            token,
            username,
            password,
            api_key,
            api_value,
            api_in_query,
            docs,
            docs_preview: false,
            preview: false,
            history: Default::default(),
            body_marks,
            body_marked: false,
            saved: doc,
            dirty: false,
            changed_on_disk: false,
            section,
            response: ResponseState::Empty,
            response_panel,
            unresolved: Vec::new(),
            send_generation: 0,
            sent_from: None,
            sent_environment: None,
            send_cancel: SendCancel::default(),
            _subs: subs,
        };
        Self::ensure_trailing_rules(&mut tab, window, cx);
        // One button for both tables.
        tab.params.show_description |= tab.path_variables.show_description;
        tab.path_variables.show_description = tab.params.show_description;
        tab
    }

    /// Rebuilds the inputs of tab `id` to hold `doc`, keeping everything that is not part of the
    /// request (identity, response, section, history). The saved copy stays, so the dot is right.
    pub(crate) fn replace_tab_doc(&mut self, id: u64, doc: RequestDoc, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let path = self.tabs[index].path.clone();
        let mut fresh = self.build_tab_as(id, path, doc, window, cx);
        let old = &mut self.tabs[index];
        fresh.section = old.section;
        // The same scripts: their editors keep what was typed in them and what they started from.
        if old.hook_pane.read(cx).now(cx).is_same_everywhere(fresh.hook_pane.read(cx).start()) {
            std::mem::swap(&mut fresh.hook_pane, &mut old.hook_pane);
            std::mem::swap(&mut fresh._hook_sub, &mut old._hook_sub);
        }
        fresh.waiting = std::mem::take(&mut old.waiting);
        fresh.captures_let_through = old.captures_let_through;
        fresh.waiting_for = old.waiting_for.take();
        fresh.saved = std::mem::take(&mut old.saved);
        fresh.changed_on_disk = old.changed_on_disk;
        fresh.preview = old.preview;
        fresh.docs_preview = old.docs_preview;
        fresh.history = std::mem::take(&mut old.history);
        fresh.send_generation = old.send_generation;
        std::mem::swap(&mut fresh.send_cancel, &mut old.send_cancel);
        if !matches!(old.graphql.schema, SchemaState::None) {
            std::mem::swap(&mut fresh.graphql.schema, &mut old.graphql.schema);
        }
        std::mem::swap(&mut fresh.unresolved, &mut old.unresolved);
        fresh.sent_from = old.sent_from.take();
        fresh.sent_environment = old.sent_environment.take();
        std::mem::swap(&mut fresh.response, &mut old.response);
        std::mem::swap(&mut fresh.response_panel, &mut old.response_panel);
        for (new, old) in [(&mut fresh.params, &old.params), (&mut fresh.path_variables, &old.path_variables), (&mut fresh.headers, &old.headers), (&mut fresh.form, &old.form)] {
            new.show_description |= old.show_description;
        }
        fresh.dirty = fresh.to_doc(cx) != fresh.saved;
        self.tabs[index] = fresh;
        self.suggest = None;
        self.hover = None;
        cx.notify();
        self.schedule_draft_save(cx);
    }
}
