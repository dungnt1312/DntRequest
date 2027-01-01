//! A command secret: a variable whose value a command of the user prints. These are the definition, which lives in
//! the vault only (`command_secret_store`), what may go into one, and the ways a run can fail.

use crate::json_path_filter;
use crate::secret_mask::MIN_MASKED_SECRET;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

pub const DEFAULT_KEEP_MINUTES: u32 = 50;
pub const DEFAULT_TIME_LIMIT_SECONDS: u32 = 30;
const MAX_KEEP_MINUTES: u32 = 24 * 60;
/// No value is used for longer than this after it was got.
pub(crate) const MAX_KEPT_FOR: Duration = Duration::from_secs(MAX_KEEP_MINUTES as u64 * 60);
const MAX_TIME_LIMIT_SECONDS: u32 = 300;
pub(crate) const MAX_VALUE_BYTES: usize = 16 * 1024;

/// What of the output is the value.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Take {
    /// All of it, trimmed.
    #[default]
    Whole,
    /// The one text or number at this JSONPath.
    JsonPath(String),
}

/// What the user fills in, and what was found out when it was saved. An argument may be a password, so it has no
/// `Debug`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandSecret {
    /// As typed: a whole path, or a name that is looked up in PATH.
    pub program: String,
    /// The file `program` stood for when it was saved. This one is started, never the name.
    pub resolved: String,
    pub arguments: Vec<String>,
    /// `None` = an empty one of the app (`command_secret_folder`).
    pub working_folder: Option<String>,
    pub take: Take,
    pub keep_minutes: u32,
    pub time_limit_seconds: u32,
    /// Response statuses that make a kept value stale.
    pub refresh_on: Vec<u16>,
    /// SHA-256 of the files inside the project the command runs, by their path: a git pull must not change what runs.
    pub pinned: BTreeMap<String, String>,
}

impl Default for CommandSecret {
    fn default() -> Self {
        Self {
            program: String::new(),
            resolved: String::new(),
            arguments: Vec::new(),
            working_folder: None,
            take: Take::Whole,
            keep_minutes: DEFAULT_KEEP_MINUTES,
            time_limit_seconds: DEFAULT_TIME_LIMIT_SECONDS,
            refresh_on: vec![401],
            pinned: BTreeMap::new(),
        }
    }
}

impl CommandSecret {
    /// Whether the fields can be used at all; the program is looked for elsewhere (`command_secret_program`).
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.program.trim().is_empty(), "enter the program to run");
        let texts = [&self.program].into_iter().chain(&self.arguments).chain(&self.working_folder);
        ensure!(!texts.into_iter().any(|text| text.contains(['\0', '\r', '\n'])), "the program, its arguments and the folder must each be one line");
        ensure!((1..=MAX_KEEP_MINUTES).contains(&self.keep_minutes), "\"Keep for\" must be between 1 and {MAX_KEEP_MINUTES} minutes");
        ensure!((1..=MAX_TIME_LIMIT_SECONDS).contains(&self.time_limit_seconds), "\"Time limit\" must be between 1 and {MAX_TIME_LIMIT_SECONDS} seconds");
        ensure!(self.refresh_on.iter().all(|status| (400..=599).contains(status)), "\"Refresh on\" takes error statuses from 400 to 599");
        if let Take::JsonPath(path) = &self.take {
            json_path_filter::parse(path)?;
        }
        Ok(())
    }

    /// The value in what the command printed.
    pub(crate) fn value_of(&self, output: &[u8]) -> Result<String, CommandError> {
        let text = readable(output).ok_or(CommandError::NotText)?;
        let value = match &self.take {
            Take::Whole => text.trim().to_string(),
            Take::JsonPath(path) => at_path(&text, path).ok_or(CommandError::NotInOutput)?,
        };
        if value.is_empty() {
            return Err(CommandError::Empty);
        }
        if value.len() > MAX_VALUE_BYTES {
            return Err(CommandError::TooLong);
        }
        // It would break a header, and most likely is a message instead of a token.
        if value.chars().any(char::is_control) {
            return Err(CommandError::NotText);
        }
        if value.chars().count() < MIN_MASKED_SECRET {
            return Err(CommandError::TooShort);
        }
        Ok(value)
    }
}

/// UTF-8, or UTF-16 that says so with a byte order mark (PowerShell). Guessing any other encoding would garble a token.
fn readable(output: &[u8]) -> Option<String> {
    if let Some(utf16) = output.strip_prefix(b"\xff\xfe") {
        let (units, rest) = utf16.as_chunks::<2>();
        return String::from_utf16(&units.iter().map(|unit| u16::from_le_bytes(*unit)).collect::<Vec<_>>()).ok().filter(|_| rest.is_empty());
    }
    String::from_utf8(output.strip_prefix(b"\xef\xbb\xbf").unwrap_or(output).to_vec()).ok()
}

fn at_path(text: &str, path: &str) -> Option<String> {
    let json: Value = serde_json::from_str(text.trim()).ok()?;
    match json_path_filter::parse(path).ok()?.select(&json)[..] {
        [Value::String(value)] => Some(value.trim().to_string()),
        [value @ Value::Number(_)] => Some(value.to_string()),
        _ => None,
    }
}

/// Why there is no value. Its text says nothing of what the command printed, so agents and the log may have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    /// The variable gets its value from a command, but this computer has none for it.
    NotSet,
    NotFound,
    /// A file it runs is not the one it was saved with.
    Changed,
    /// An argument that no batch file gets as it was typed.
    UnsafeForBatch,
    Failed { code: Option<i32> },
    TimedOut { seconds: u32 },
    Empty,
    NotText,
    TooShort,
    TooLong,
    NotInOutput,
    /// The vault did not take the value, so it could not be hidden after a restart.
    NotKept,
    /// The definition was saved again or removed while it ran.
    Replaced,
    Cancelled,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotSet => "it is not set on this computer",
            Self::NotFound => "its program or working folder was not found",
            Self::Changed => "its script changed since you set it",
            Self::UnsafeForBatch => "an argument cannot be passed safely to a batch file",
            Self::Failed { .. } => "the command failed",
            Self::TimedOut { seconds } => return write!(f, "it took longer than {seconds} s"),
            Self::Empty => "it printed nothing",
            Self::NotText => "its output is not one line of plain text",
            Self::TooShort => "its value is too short to keep secret",
            Self::TooLong => "its output is too long",
            Self::NotInOutput => "the path was not found in its output",
            Self::NotKept => "its value could not be stored to keep it hidden",
            Self::Replaced => "it was changed meanwhile",
            Self::Cancelled => "it was cancelled",
        })
    }
}

/// A failed run with what only the user may read. No `Debug`: `stderr` can hold anything.
#[derive(Clone)]
pub struct CommandFailure {
    pub error: CommandError,
    /// The end of what the command wrote to stderr, not masked yet.
    pub(crate) stderr: String,
}

impl From<CommandError> for CommandFailure {
    fn from(error: CommandError) -> Self {
        Self { error, stderr: String::new() }
    }
}

impl CommandFailure {
    /// For agents, the log and reports.
    pub(crate) fn public_text(&self, name: &str) -> String {
        format!("Couldn't get \"{name}\": {}", self.error)
    }

    /// For the user's own screen, to be masked.
    pub(crate) fn text_for_user(&self, name: &str) -> String {
        let code = match self.error {
            CommandError::Failed { code: Some(code) } => format!(" (exit code {code})"),
            _ => String::new(),
        };
        let stderr = self.stderr.trim();
        let said = if stderr.is_empty() { String::new() } else { format!("\n{stderr}") };
        format!("{}{code}{said}", self.public_text(name))
    }
}
