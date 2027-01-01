//! The tab of a saved WebSocket: address, headers and message are saved as they are typed; the
//! connection lives as long as the tab. Connecting and sending go through `websocket_session`,
//! which keeps secrets on the allowed hosts.

mod view;

use super::Workbench;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::*;
use req_core::approvals_inbox::host_to_allow;
use req_core::item_path::ItemPath;
use req_core::request_model::{AuthConfig, KeyValue};
use req_core::send_gateway::SendContext;
use req_core::websocket_messages::WebSocketMessage;
use req_core::websocket_request::WebSocketDoc;
use req_core::websocket_session::{WebSocketSession, connect};
use req_core::workspace_store::Workspace;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TYPING_PAUSE: Duration = Duration::from_millis(500);
/// How often the message list is drawn again while connected.
const REFRESH: Duration = Duration::from_millis(120);

enum Link {
    Idle,
    /// The flag gives up.
    Connecting(Arc<AtomicBool>),
    /// Open, or closed with its messages still on screen.
    Session(WebSocketSession),
    Failed { message: String, add_host: Option<String> },
}

pub(crate) struct WebSocketView {
    /// The messages below the fields: the panel is narrow.
    pub stacked: bool,
    workbench: WeakEntity<Workbench>,
    workspace: Workspace,
    path: ItemPath,
    saved: WebSocketDoc,
    url: Entity<InputState>,
    subprotocols: Entity<InputState>,
    /// `Name: value` lines.
    headers: Entity<EditorState>,
    message: Entity<EditorState>,
    link: Link,
    chosen: Option<WebSocketMessage>,
    pending: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Drop for WebSocketView {
    fn drop(&mut self) {
        if let Link::Connecting(cancel) = &self.link {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// A row that is off is written with `#` in front.
fn headers_text(rows: &[KeyValue]) -> String {
    rows.iter().map(|row| format!("{}{}: {}", if row.enabled { "" } else { "# " }, row.key, row.value)).collect::<Vec<_>>().join("\n")
}

fn headers_of(text: &str) -> Vec<KeyValue> {
    let row = |line: &str| {
        let line = line.trim();
        let (enabled, line) = line.strip_prefix('#').map_or((true, line), |rest| (false, rest.trim()));
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        KeyValue { enabled, ..KeyValue::new(key.trim(), value.trim()) }
    };
    text.lines().map(row).filter(|row| !row.key.is_empty()).collect()
}

impl WebSocketView {
    pub(crate) fn new(workbench: WeakEntity<Workbench>, workspace: Workspace, path: ItemPath, doc: WebSocketDoc, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let mut input = |text: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_string();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(text, window, cx);
                state
            });
            subs.push(cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.schedule_save(window, cx),
                InputEvent::Blur => this.save_now(cx),
                _ => {}
            }));
            input
        };
        let url = input(&doc.url, "wss://api.example.com/live or {{base_url}}/live", window, cx);
        let subprotocols = input(&doc.subprotocols, "None, or names separated by commas", window, cx);
        let mut editor = |text: String, language: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let editor = cx.new(|cx| {
                let mut state = EditorState::new(window, cx).language(language).line_number(false).folding(false).soft_wrap(true);
                state.set_value(text, window, cx);
                state
            });
            subs.push(cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.schedule_save(window, cx),
                InputEvent::Blur => this.save_now(cx),
                _ => {}
            }));
            editor
        };
        let headers = editor(headers_text(&doc.headers), "text", window, cx);
        let message = editor(doc.message.clone(), "json", window, cx);
        Self { stacked: false, workbench, workspace, path, saved: doc, url, subprotocols, headers, message, link: Link::Idle, chosen: None, pending: None, _subs: subs }
    }

    fn current(&self, cx: &App) -> WebSocketDoc {
        WebSocketDoc {
            url: self.url.read(cx).value().trim().to_string(),
            subprotocols: self.subprotocols.read(cx).value().trim().to_string(),
            headers: headers_of(&self.headers.read(cx).value()),
            message: self.message.read(cx).value().to_string(),
            ..self.saved.clone()
        }
    }

    fn schedule_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
        cx.notify();
    }

    pub(crate) fn save_now(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        let current = self.current(cx);
        // A file deleted meanwhile must not come back.
        if current == self.saved || !self.workspace.is_websocket(&self.path) {
            return;
        }
        match self.workspace.write_websocket(&self.path, &current) {
            Ok(()) => self.saved = current,
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    pub(crate) fn set_path(&mut self, path: ItemPath, cx: &mut Context<Self>) {
        self.path = path;
        cx.notify();
    }

    fn use_folder_auth(&mut self, on: bool, cx: &mut Context<Self>) {
        let doc = WebSocketDoc { auth: if on { AuthConfig::Inherit } else { AuthConfig::None }, ..self.current(cx) };
        match self.workspace.write_websocket(&self.path, &doc) {
            Ok(()) => self.saved = doc,
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
        cx.notify();
    }

    fn is_open(&self) -> bool {
        matches!(&self.link, Link::Session(session) if session.log().closed.is_none())
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.is_open() || matches!(self.link, Link::Connecting(_)) {
            return;
        }
        self.save_now(cx);
        let collection = self.path.parent().map(|_| self.path.collection().to_string());
        let environment = collection.and_then(|c| self.workbench.upgrade()?.read(cx).selected_environment(&c));
        let cancel = Arc::new(AtomicBool::new(false));
        let mut context = SendContext::new(self.workspace.clone(), crate::send_question_queue::confirmer(cx, Some(cancel.clone())));
        context.cancel = Some(cancel.clone());
        context.log = crate::request_log_service::handle(cx).log();
        self.link = Link::Connecting(cancel.clone());
        self.chosen = None;
        cx.notify();
        let (path, doc) = (self.path.clone(), self.current(cx));
        let task = cx.background_spawn(async move { connect(&context, Some(&path), environment.as_deref(), &doc) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let open = this.update(cx, |this, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                let open = result.is_ok();
                this.link = match result {
                    Ok(session) => Link::Session(session),
                    Err(error) => Link::Failed { message: error.message, add_host: error.add_host },
                };
                cx.notify();
                open
            });
            let mut drawn = 0;
            while open.as_ref().is_ok_and(|open| *open) {
                cx.background_executor().timer(REFRESH).await;
                let going = this.update(cx, |this, cx| {
                    let Link::Session(session) = &this.link else { return false };
                    let (count, going) = {
                        let log = session.log();
                        (log.sent + log.received, log.closed.is_none())
                    };
                    if count != drawn || !going {
                        drawn = count;
                        cx.notify();
                    }
                    going
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        match &mut self.link {
            Link::Session(session) => session.close(),
            Link::Connecting(cancel) => {
                cancel.store(true, Ordering::Relaxed);
                self.link = Link::Idle;
            }
            _ => {}
        }
        cx.notify();
    }

    fn send_message(&mut self, cx: &mut Context<Self>) {
        self.save_now(cx);
        let text = self.message.read(cx).value().to_string();
        if let Link::Session(session) = &self.link
            && let Err(err) = session.send(&text)
        {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        cx.notify();
    }

    /// The user's click on "Allow …": asks whether the host may join the collection's allowed hosts; after
    /// a yes, connects.
    fn allow_host_and_connect(&mut self, host: String, cx: &mut Context<Self>) {
        let (ws, collection, allow) = (self.workspace.clone(), self.path.collection().to_string(), crate::send_question_queue::host_allower(cx));
        let task = cx.background_spawn(async move { allow(&ws, &host_to_allow(&ws, &collection, &host)?) });
        cx.spawn(async move |this, cx| {
            let allowed = task.await;
            this.update(cx, |this, cx| match allowed {
                Ok(true) => this.connect(cx),
                Ok(false) => {}
                Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{headers_of, headers_text};
    use req_core::request_model::KeyValue;

    #[test]
    fn headers_survive_their_text_form() {
        let rows = vec![KeyValue::new("X-Key", "a: b"), KeyValue { enabled: false, ..KeyValue::new("X-Off", "1") }];
        assert_eq!(headers_text(&rows), "X-Key: a: b\n# X-Off: 1");
        assert_eq!(headers_of(&format!("\n{}\n\n", headers_text(&rows))), rows);
    }
}
