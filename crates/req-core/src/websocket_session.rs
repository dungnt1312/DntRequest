//! A WebSocket connection of the user. The handshake goes through the send gateway (policy, egress
//! guard, cookies, certificates, proxy); afterwards every message is checked before it leaves. No
//! caller can be named: agents have no way to connect. One masked log row per connection.

use crate::app_paths::now_ms;
use crate::caller_policy::Caller;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::cookie_session::add_cookie;
use crate::egress_guard::url_allowed;
use crate::environment_store::Environment;
use crate::http_request_sender::UpgradeSlot;
use crate::http_transfer::spawn_transfer;
use crate::item_path::ItemPath;
use crate::secret_mask::SecretSet;
use crate::send_gateway::{SendContext, SendOutcome, send, send_saved};
use crate::send_gateway_commands::{CommandVariables, commands_in};
use crate::send_log::log_record;
use crate::send_record::{MAX_RECORD_BODY_BYTES, MaskedSendRecord};
use crate::send_record_request::secrets_in;
use crate::send_target::load_target;
use crate::variable_substitution::substitute;
use crate::websocket_messages::{Direction, MessageLog, WebSocketMessage};
use crate::websocket_request::{WEBSOCKET_METHOD, WebSocketDoc};
use anyhow::{Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

/// Shown with a connection below folders that have hooks.
pub const NO_HOOKS: &str = "Hooks do not run for WebSocket";
const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Why there is no connection. Holds no secret.
#[derive(Debug)]
pub struct ConnectError {
    pub message: String,
    /// The host pattern that would let a blocked connection through.
    pub add_host: Option<String>,
}

/// Closes the connection when dropped.
pub struct WebSocketSession {
    outbox: UnboundedSender<(String, String)>,
    log: Arc<Mutex<MessageLog>>,
    scope: Environment,
    secrets: SecretSet,
    commands: CommandVariables,
    /// The host is one of the collection's allowed hosts.
    trusted: bool,
    /// The folders above have hooks, which no handshake runs.
    pub without_hooks: bool,
    /// The one the server chose.
    pub subprotocol: Option<String>,
}

/// Writes the log row when the connection ends, however that happens.
struct Row {
    log: Arc<Mutex<MessageLog>>,
    ctx: SendContext,
    record: Box<MaskedSendRecord>,
    capture: crate::trusted_collection_store::CaptureMode,
    mask: SecretSet,
    without_hooks: bool,
    started: Instant,
}

fn lock(log: &Mutex<MessageLog>) -> MutexGuard<'_, MessageLog> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The handshake is an HTTP request; the row and the screen speak of a WebSocket.
fn as_websocket(record: &mut MaskedSendRecord) {
    record.method = WEBSOCKET_METHOD.into();
    if let Some(rest) = record.url.strip_prefix("http") {
        record.url = format!("ws{rest}");
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        let mut log = lock(&self.log);
        log.closed.get_or_insert_with(|| "the connection broke".into());
        let (mut body, cut) = self.mask.mask_capped(&log.summary(), MAX_RECORD_BODY_BYTES);
        // What became a secret while the connection was open.
        if let Ok(now) = workspace_secrets(&self.ctx.workspace) {
            body = now.mask(&body);
        }
        if self.without_hooks {
            body = format!("{NO_HOOKS}.\n{body}");
        }
        self.record.response_body = Some(body);
        self.record.response_truncated = cut;
        self.record.response_bytes = log.received_bytes;
        self.record.duration_ms = self.started.elapsed().as_millis() as u64;
        if let Some(log) = &self.ctx.log {
            log.append(log_record(&self.record, &self.ctx, self.capture));
        }
    }
}

/// Blocks until the server answered. `ctx.cancel` gives up.
pub fn connect(ctx: &SendContext, path: Option<&ItemPath>, environment: Option<&str>, doc: &WebSocketDoc) -> Result<WebSocketSession, ConnectError> {
    let failed = |message: String| ConnectError { message, add_host: None };
    let collection = path.filter(|p| p.parent().is_some()).map(ItemPath::collection);
    let environment = environment.filter(|_| collection.is_some());
    let (request, key) = doc.handshake().map_err(|e| failed(format!("{e:#}")))?;
    let slot = UpgradeSlot::default();
    // The gateway would log the handshake alone; the row is written here, once.
    let target = load_target(ctx, collection, path, environment).map_err(|e| failed(format!("{e:#}")))?;
    let also_fetch = commands_in(&[&doc.message], &target.inherited.scope(target.environment.as_ref()));
    let quiet = SendContext { log: None, stream: None, upgrade: Some(slot.clone()), also_fetch, ..ctx.clone() };
    let started = Instant::now();
    let mut outcome = match path {
        Some(path) => send_saved(&quiet, path, &request, environment, Caller::User),
        None => send(&quiet, &request, None, None, Caller::User),
    };
    let (SendOutcome::Sent { record, .. } | SendOutcome::Blocked { record, .. } | SendOutcome::Denied { record, .. } | SendOutcome::Failed { record, .. }) = &mut outcome;
    as_websocket(record);
    let log_now = |record: &MaskedSendRecord| {
        if let Some(log) = &ctx.log {
            log.append(log_record(record, ctx, target.capture));
        }
    };
    let (response, mut record) = match outcome {
        SendOutcome::Sent { response, record } => (response, record),
        other => {
            log_now(other.record());
            return Err(match other {
                SendOutcome::Blocked { reason, add_host, .. } => ConnectError { message: reason, add_host },
                SendOutcome::Denied { reason, .. } => failed(reason),
                SendOutcome::Failed { error, .. } => failed(error),
                SendOutcome::Sent { .. } => failed("no connection".into()),
            });
        }
    };
    let taken = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    let accepted = response.header_values("sec-websocket-accept").next() == Some(derive_accept_key(key.as_bytes()).as_str());
    let Some(upgraded) = taken.filter(|_| accepted) else {
        let message = if response.status == 101 { "The server's answer is not that of a WebSocket server".to_string() } else { format!("The server answered {} {} instead of opening a WebSocket", response.status, response.status_text) };
        record.error = Some(message.clone());
        log_now(&record);
        return Err(failed(message));
    };
    // With the values the commands gave meanwhile.
    let target = load_target(ctx, collection, path, environment).unwrap_or(target);
    let trusted = reqwest::Url::parse(&response.final_url).is_ok_and(|url| url_allowed(&url, &target.allowed_hosts));
    let scope = target.inherited.scope(target.environment.as_ref());
    let log = Arc::new(Mutex::new(MessageLog::default()));
    let (outbox, inbox) = unbounded_channel();
    let subprotocol = response.header_values("sec-websocket-protocol").next().map(String::from);
    let secrets = target.mask.clone();
    let mut row_mask = target.mask;
    // Known only since the answer, and the server may repeat them in its messages.
    for (name, value) in response.header_values("set-cookie").filter_map(|cookie| cookie.split(';').next()?.split_once('=')) {
        add_cookie(&mut row_mask, name.trim(), value.trim());
    }
    let without_hooks = !target.inherited.hooks.is_empty();
    let row = Row { log: log.clone(), ctx: ctx.clone(), record, capture: target.capture, mask: row_mask, without_hooks, started };
    spawn_transfer(async move {
        let end = match upgraded.upgrade().await {
            Ok(io) => {
                let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE_BYTES)).max_frame_size(Some(MAX_MESSAGE_BYTES));
                run(WebSocketStream::from_raw_socket(io, Role::Client, Some(config)).await, inbox, &row.log).await
            }
            Err(_) => "the connection broke".to_string(),
        };
        lock(&row.log).closed = Some(end);
    })
    .map_err(|e| failed(format!("{e:#}")))?;
    Ok(WebSocketSession { outbox, log, scope, secrets, commands: target.commands, trusted, without_hooks, subprotocol })
}

/// Until one side closes; returns how it ended.
async fn run<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(mut socket: WebSocketStream<S>, mut inbox: UnboundedReceiver<(String, String)>, log: &Mutex<MessageLog>) -> String {
    let received = |text: String, bytes: usize, binary: bool| lock(log).push(WebSocketMessage { at_ms: now_ms(), direction: Direction::Received, text, bytes, binary });
    loop {
        tokio::select! {
            order = inbox.recv() => match order {
                Some((shown, real)) => {
                    let bytes = real.len();
                    if socket.send(Message::text(real)).await.is_err() {
                        return "the connection broke".into();
                    }
                    lock(log).push(WebSocketMessage { at_ms: now_ms(), direction: Direction::Sent, text: shown, bytes, binary: false });
                }
                None => {
                    // The server gets to say goodbye, but not to keep the connection.
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), socket.close(None)).await;
                    return "closed by the user".into();
                }
            },
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => received(text.to_string(), text.len(), false),
                Some(Ok(Message::Binary(data))) => received(String::new(), data.len(), true),
                Some(Ok(Message::Close(frame))) => {
                    let code = frame.map(|f| format!(" (code {}{}{})", u16::from(f.code), if f.reason.is_empty() { "" } else { ": " }, f.reason)).unwrap_or_default();
                    // Drives the answer to the close out.
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), socket.next()).await;
                    return format!("closed by the server{code}");
                }
                // Pings are answered by the library.
                Some(Ok(_)) => {}
                Some(Err(WsError::Capacity(_))) => return format!("closed: a message was larger than {} MB", MAX_MESSAGE_BYTES / (1024 * 1024)),
                Some(Err(_)) | None => return "the connection broke".into(),
            },
        }
    }
}

impl WebSocketSession {
    /// Ends the connection; the messages stay readable.
    pub fn close(&mut self) {
        self.outbox = unbounded_channel().0;
    }

    pub fn log(&self) -> MutexGuard<'_, MessageLog> {
        lock(&self.log)
    }

    /// Fills in the variables of `text` and sends it, unless it would carry a secret to a host
    /// that is not allowed.
    pub fn send(&self, text: &str) -> Result<()> {
        if let Some(name) = commands_in(&[text], &self.scope).into_iter().find(|name| self.commands.is_open(name)) {
            bail!("Not sent: the value of \"{name}\" comes from a command, which runs when you connect. Connect again with this message in the box");
        }
        let real = substitute(text, &self.scope.vars());
        let secret = secrets_in(&[text], &self.scope).into_iter().next().or_else(|| self.secrets.find(&real).map(String::from));
        if let Some(name) = secret.filter(|_| !self.trusted) {
            bail!("Not sent: the message holds the secret {{{{{name}}}}}, and this server is not one of the collection's allowed hosts");
        }
        if self.log().closed.is_some() {
            bail!("the connection is closed");
        }
        self.outbox.send((self.secrets.mask(text), real)).map_err(|_| anyhow!("the connection is closed"))
    }
}
