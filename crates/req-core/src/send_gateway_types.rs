//! What goes into the send gateway and what comes out of it.

use crate::agent_call_trail::SentRows;
use crate::agent_environment_choice::{AgentEnvironments, environment_with_remark};
use crate::api_tool_registry::ToolContext;
use crate::caller_policy::Caller;
use crate::environment_store::Environment;
use crate::event_stream_log::StreamWatch;
use crate::folder_settings::Inherited;
use crate::hook_inner_send::FromHook;
use crate::http_request_sender::{ResponseData, UpgradeSlot};
use crate::project_ref::ProjectRef;
use crate::request_captures::Capture;
use crate::request_hooks::HookSlot;
use crate::request_log_store::RequestLog;
use crate::run_scope::RunScope;
use crate::send_question_details::SendDetails;
use crate::send_record::MaskedSendRecord;
use crate::staged_environments::StagedEnvironments;
use crate::workspace_store::Workspace;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// What a yes means.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum QuestionPurpose {
    /// This one send.
    #[default]
    Send,
    /// Sending it again and again as `Caller::Schedule` while the app is open.
    Schedule { every_minutes: u32 },
    /// An agent gives the secret variable `name` another value; nothing is sent.
    ReplaceSecret { name: String },
    /// Several at once, by one call.
    ReplaceSecrets { names: Vec<String> },
    /// Every request of a collection run, once each per iteration. `SendQuestion::url` is the folder
    /// and its details are those of all requests together.
    Run {
        requests: Vec<RunLine>,
        iterations: u32,
        /// Again and again as `Caller::Schedule`.
        every_minutes: Option<u32>,
        /// Secret variables that get another value.
        replaces: Vec<String>,
    },
}

/// One request of a run in the question about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunLine {
    pub path: String,
    pub method: String,
    /// With `{{names}}`.
    pub url: String,
    pub destination: String,
    pub proxy: Option<String>,
    pub client_certificate: Option<String>,
    /// Why the rest is not known yet; the user is asked again when this request is sent.
    pub problem: Option<String>,
}

/// What the user is asked to approve. `url` shows `{{names}}`, not values.
#[derive(Clone, Debug, PartialEq)]
pub struct SendQuestion {
    pub caller: Caller,
    /// What an MCP agent calls itself (`caller_policy::mcp_agent_text`).
    pub client: Option<String>,
    /// Where it is noted when nobody answers.
    pub project: ProjectRef,
    pub method: String,
    pub url: String,
    pub collection: Option<String>,
    pub environment: Option<String>,
    /// "the panel uses dev", when an agent named another one.
    pub environment_remark: Option<String>,
    /// The saved request it is about.
    pub item_path: Option<String>,
    pub details: SendDetails,
    pub purpose: QuestionPurpose,
    /// Hash of all it is about (`question_fingerprint`), and of the tool call it belongs to. Empty = not known, so a yes
    /// to it cannot be kept for later (`one_time_pass`).
    pub fingerprint: String,
}

impl SendQuestion {
    /// `dev`, `none` or `production (the panel uses dev)`.
    pub fn environment_text(&self) -> String {
        environment_with_remark(self.environment.as_deref(), self.environment_remark.as_deref())
    }
}

/// Returns `true` to let the send go; it blocks the sending thread while the user decides.
pub type ConfirmSend = Arc<dyn Fn(&SendQuestion) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct SendContext {
    pub workspace: Workspace,
    pub timeout: Duration,
    pub confirm_send: ConfirmSend,
    /// Every outcome is appended here.
    pub log: Option<Arc<RequestLog>>,
    /// Chat conversation title or MCP client name, for the log.
    pub caller_detail: Option<String>,
    /// What the panel an agent works for shows. For the words of a question only: the environment is decided
    /// already (`agent_environment_choice`).
    pub(crate) environments: AgentEnvironments,
    /// Where folder settings are read: the chat's review copy, which grants no more than the
    /// workspace itself. `None` = `workspace`.
    pub definitions: Option<Workspace>,
    /// Folder settings already read, so that what was checked is what is sent. `None` = read now.
    pub(crate) inherited: Option<Inherited>,
    /// The environment as it was read when an approval was checked: that one is sent, whatever its file
    /// says by now. `None` = read now. See `send_target`.
    pub(crate) checked_environment: Option<Environment>,
    /// What the chat has staged for environments; see there for what counts of it. Not with `checked_environment`.
    pub(crate) staged: StagedEnvironments,
    /// Setting it aborts a running transfer.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Set by the editor for the user's own send: the captures in it that somebody else wrote and the
    /// user has not confirmed. All others in it are the user's. `None` = what the vault says.
    pub unconfirmed_captures: Option<Vec<Capture>>,
    /// The same for the hooks of the request itself: the places in it whose text waits for the user. The text of all
    /// others is the user's, saved or not. `None` = what the vault says. Counts for `Caller::User` only.
    pub unconfirmed_hooks: Option<Vec<HookSlot>>,
    /// The collection run this send is part of.
    pub(crate) run: Option<Arc<RunScope>>,
    /// Where the events of a streamed answer appear while it runs; used for the user's sends only.
    pub stream: Option<StreamWatch>,
    /// Set by `websocket_session` only.
    pub(crate) upgrade: Option<UpgradeSlot>,
    /// Command secrets whose values the messages of a WebSocket need, got before it is opened.
    pub(crate) also_fetch: Vec<String>,
    /// Set by `hook_inner_send` only: a hook of another send wants this one.
    pub(crate) from_hook: Option<Arc<FromHook>>,
    /// The tool call the send belongs to learns its log rows.
    pub(crate) sent: Option<SentRows>,
}

impl SendContext {
    pub fn new(workspace: Workspace, confirm_send: ConfirmSend) -> Self {
        Self { workspace, timeout: DEFAULT_TIMEOUT, confirm_send, log: None, caller_detail: None, environments: Default::default(), definitions: None, inherited: None, checked_environment: None, staged: Default::default(), cancel: None, unconfirmed_captures: None, unconfirmed_hooks: None, run: None, stream: None, upgrade: None, also_fetch: Vec::new(), from_hook: None, sent: None }
    }

    /// For the sends of a tool.
    pub(crate) fn of_tool(ctx: &ToolContext) -> Self {
        Self { log: ctx.log.clone(), cancel: ctx.cancel.clone(), caller_detail: ctx.agent.client.clone(), environments: ctx.environments.clone(), sent: Some(ctx.agent.sent.clone()), staged: ctx.agent.staged.clone(), ..Self::new(ctx.workspace.clone(), ctx.confirm_send.clone()) }
    }

    /// For questions: the detail of other callers is no name.
    pub(crate) fn client(&self, caller: Caller) -> Option<String> {
        self.caller_detail.clone().filter(|_| caller == Caller::Mcp)
    }
}

pub enum SendOutcome {
    Sent { response: ResponseData, record: Box<MaskedSendRecord> },
    /// `add_host` is for the user's "allow this host" button: the pattern that would let the send
    /// through, unless the host itself is a secret. Never part of what agents get.
    Blocked { reason: String, add_host: Option<String>, record: Box<MaskedSendRecord> },
    Denied { reason: String, record: Box<MaskedSendRecord> },
    /// Missing environment, invalid request or network error; `error` is masked.
    Failed { error: String, record: Box<MaskedSendRecord> },
}

impl SendOutcome {
    pub fn record(&self) -> &MaskedSendRecord {
        match self {
            Self::Sent { record, .. } | Self::Blocked { record, .. } | Self::Denied { record, .. } | Self::Failed { record, .. } => record,
        }
    }

    pub(crate) fn record_mut(&mut self) -> &mut MaskedSendRecord {
        match self {
            Self::Sent { record, .. } | Self::Blocked { record, .. } | Self::Denied { record, .. } | Self::Failed { record, .. } => record,
        }
    }
}

/// Shows the masked record only, so formatting an outcome cannot leak.
impl fmt::Debug for SendOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendOutcome").field("record", self.record()).finish()
    }
}
