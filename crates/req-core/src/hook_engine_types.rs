//! What goes into one run of a hook script and what comes out, its limits, and the ways it can fail.
//! These hold real values, secrets included, so none of them has `Debug`.

use crate::secret_mask::SecretSet;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookStage {
    Before,
    After,
}

pub(crate) struct HookInput {
    pub stage: HookStage,
    pub script: String,
    pub request: HookRequest,
    /// Only for `HookStage::After`.
    pub response: Option<HookResponse>,
    pub secrets: HookSecrets,
}

/// What `HookOutcome::read` is made with.
#[derive(Clone, Default)]
pub(crate) struct HookSecrets {
    /// Everything that is hidden, to find it in what the script reads.
    pub known: SecretSet,
    /// Names of the secrets the request was made with. One that is not found in it (too short, or in a file) counts as
    /// read with any part of the request or of an answer.
    pub carried: Vec<String>,
}

/// The request with its variables filled in.
#[derive(Clone, PartialEq)]
pub(crate) struct HookRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: HookBody,
}

#[derive(Clone, PartialEq)]
pub(crate) enum HookBody {
    None,
    Text(String),
    /// A file or a multipart form: scripts neither see nor replace it.
    NotText,
}

#[derive(Clone)]
pub(crate) struct HookResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Arc<str>,
    pub time_ms: u64,
}

/// Why the host does not do what a script asks for.
pub(crate) enum HookRefusal {
    /// Thrown inside the script, which may catch it and go on; so the text must hold no secret.
    Thrown(String),
    /// Ends the script whatever it catches.
    Stop(HookError),
}

impl From<String> for HookRefusal {
    fn from(text: String) -> Self {
        Self::Thrown(text)
    }
}

pub(crate) type HookReply<T> = Result<T, HookRefusal>;

/// What scripts have got at so far; see the fields of the same names in `HookOutcome`.
#[derive(Clone, Default)]
pub(crate) struct HookReads {
    pub read: BTreeSet<String>,
    pub secrets: BTreeSet<String>,
    pub derived: Vec<String>,
}

/// The only ways out of a script. Called on the thread that called `run_hook`, one call at a time. `reads`: those of the
/// running script, which may stand in what it hands over.
pub(crate) trait HookHost {
    /// `vars.get`: `None` when there is no such variable.
    fn value(&mut self, name: &str) -> HookReply<Option<String>>;
    fn set_value(&mut self, name: &str, value: &str, reads: &HookReads) -> HookReply<()>;
    fn refresh(&mut self, name: &str) -> HookReply<()>;
    /// `path` of a saved request of the same collection, `vars` for this send only.
    fn send(&mut self, path: &str, vars: &[(String, String)], reads: &HookReads) -> HookReply<HookResponse>;
}

/// Everything in here is as the script made it. Show or log `report` instead.
pub(crate) struct HookOutcome {
    /// As the script left it; unchanged when the hook failed.
    pub request: HookRequest,
    /// The script returned `retry()`.
    pub retry: bool,
    pub console: Vec<String>,
    /// More was printed than is kept.
    pub console_cut: bool,
    /// Every signature and hash the script made, in the spellings it could have asked for.
    pub derived: Vec<String>,
    /// Variables the script got a value of, and every secret in what it read of the request, the response and the answers
    /// of `send`.
    pub read: BTreeSet<String>,
    /// Those of `read` that are secrets for certain, found by their value: a visible variable of the environment may
    /// have the name of a secret of another one.
    pub secrets: BTreeSet<String>,
    /// Variables it wrote.
    pub set: Vec<String>,
    /// Paths it sent, also those that failed.
    pub sent: Vec<String>,
    /// Waiting for the host included.
    pub time_ms: u64,
    pub error: Option<HookError>,
}

#[derive(Clone, PartialEq)]
pub(crate) enum HookError {
    Threw { message: String, line: Option<u32> },
    Syntax { message: String, line: Option<u32>, column: Option<u32> },
    TimedOut,
    OutOfMemory,
    TooManySends,
    TooManyRefreshes,
    TooManyCalls,
    /// A limit all hooks of one send share: "sent" more than 10 "requests".
    TooManyInAll { did: &'static str, limit: usize, what: &'static str },
    /// An agent's call made the script handle a guess of a secret.
    Refused(String),
    TooMuchOutput,
    ScriptTooLong,
    /// Awaits a promise nobody settles.
    NeverFinished,
    /// Did not react to its time limit; its thread was given up.
    Stuck,
    /// Too many threads were given up, so nothing was run.
    TurnedOff,
    Cancelled,
    /// The engine itself failed.
    Engine(String),
}

impl fmt::Display for HookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let limits = HookLimits::DEFAULT;
        match self {
            Self::Threw { message, line: Some(line) } => write!(f, "Line {line}: {message}"),
            Self::Threw { message, line: None } => f.write_str(message),
            Self::Syntax { message, line: Some(line), column: Some(column) } => write!(f, "Line {line}, column {column}: {message}"),
            Self::Syntax { message, line: Some(line), .. } => write!(f, "Line {line}: {message}"),
            Self::Syntax { message, .. } => f.write_str(message),
            Self::TimedOut => write!(f, "The hook ran longer than {} s", limits.run_time.as_secs()),
            Self::OutOfMemory => write!(f, "The hook used more than {} MB of memory", limits.memory >> 20),
            Self::TooManySends => write!(f, "The hook sent more than {} requests", limits.sends),
            Self::TooManyRefreshes => write!(f, "The hook refreshed more than {} variables, or one of them twice", limits.refreshes),
            Self::TooManyCalls => write!(f, "The hook asked for variables and requests more than {} times", limits.host_calls),
            Self::TooManyInAll { did, limit, what } => write!(f, "The hooks of this send {did} more than {limit} {what} in all"),
            Self::Refused(reason) => f.write_str(reason),
            Self::TooMuchOutput => write!(f, "The hook printed more than {} KB", limits.console_bytes >> 10),
            Self::ScriptTooLong => write!(f, "The hook is longer than {} KB", limits.script_bytes >> 10),
            Self::NeverFinished => f.write_str("The hook waits for something that never happens"),
            Self::Stuck => f.write_str("The hook did not stop after its time limit"),
            Self::TurnedOff => f.write_str("Hooks are off: two of them did not stop. They come back when those end, at the latest after a restart of the app"),
            Self::Cancelled => f.write_str("The hook was cancelled"),
            Self::Engine(reason) => write!(f, "The hook could not run: {reason}"),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct HookLimits {
    /// Without the time spent waiting for the host.
    pub run_time: Duration,
    /// How long after `run_time` (or a cancel) the thread may stay silent before it is given up.
    pub grace: Duration,
    /// Of the engine, and once more for what a script piles up outside of it.
    pub memory: usize,
    pub sends: usize,
    /// Runs of a command by `vars.refresh`, each for another variable. They take no run time of the script.
    pub refreshes: usize,
    /// Calls of `vars` and `send`, answered or refused.
    pub host_calls: usize,
    pub console_bytes: usize,
    pub script_bytes: usize,
    /// Signatures and hashes: they are kept outside the memory of the engine, and each one slows the mask down.
    pub derived: usize,
}

impl HookLimits {
    pub const DEFAULT: Self = Self {
        run_time: Duration::from_secs(5),
        grace: Duration::from_secs(2),
        memory: 32 << 20,
        sends: 5,
        refreshes: 3,
        host_calls: 10_000,
        console_bytes: 256 << 10,
        script_bytes: 64 << 10,
        derived: 100,
    };
}
