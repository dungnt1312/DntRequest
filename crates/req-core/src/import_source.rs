//! What `import_collection` reads: the text in the call, or a file inside a collection folder. A file may be as large as in
//! the user's own import, so what comes back about it is cut short.

use crate::api_tool_registry::{ToolContext, optional_str};
use crate::api_tool_save_requests::{MAX_BYTES_PER_CALL, MAX_ITEMS_PER_CALL};
use crate::request_file_access::read_file_of_collection;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Every one of them becomes a file, and a line of the question.
const MAX_FILE_ITEMS: usize = 2_000;
/// Rows of one list in the answer about a file.
const MAX_ANSWER_ROWS: usize = 100;

#[derive(Clone, Copy)]
pub(crate) struct ImportLimits {
    bytes: usize,
    items: usize,
}

impl ImportLimits {
    fn of(args: &Value) -> Self {
        if args["file"].is_string() { Self { bytes: MAX_FILE_BYTES as usize, items: MAX_FILE_ITEMS } } else { Self { bytes: MAX_BYTES_PER_CALL, items: MAX_ITEMS_PER_CALL } }
    }

    pub fn ensure_items_fit(self, count: usize) -> Result<()> {
        ensure!(count <= self.items, "these are {count} requests and folders; at most {} are possible in one call. Split it up", self.items);
        Ok(())
    }
}

/// The call with the content of its file as `text`, beside `file`, which goes on to say where it came from. `None` = it
/// names no file.
pub(crate) fn with_text_of_file(ctx: &ToolContext, args: &Value) -> Result<Option<Value>> {
    let Some(file) = optional_str(args, "file")? else { return Ok(None) };
    ensure!(args["text"].is_null(), "pass either \"text\" or \"file\", not both");
    let mut whole = args.clone();
    whole["text"] = json!(read_file_of_collection(&ctx.workspace, file, ctx.caller, MAX_FILE_BYTES)?);
    Ok(Some(whole))
}

pub(crate) struct ImportSource {
    pub text: String,
    pub limits: ImportLimits,
}

impl ImportSource {
    /// `args` as the agent wrote them, or as `with_text_of_file` made them.
    pub fn of(ctx: &ToolContext, args: &Value) -> Result<Self> {
        let limits = ImportLimits::of(args);
        let text = match (optional_str(args, "text")?, optional_str(args, "file")?) {
            (Some(text), _) => text.to_string(),
            (None, Some(file)) => read_file_of_collection(&ctx.workspace, file, ctx.caller, MAX_FILE_BYTES)?,
            (None, None) => bail!("missing argument \"text\" (or \"file\")"),
        };
        let bytes = text.len();
        ensure!(bytes <= limits.bytes, "this is {} KB of text; at most {} KB are possible in one call. Split it up, or pass the \"file\" that holds it", bytes.div_ceil(1024), limits.bytes >> 10);
        Ok(Self { text, limits })
    }
}

/// The lists of an answer about a file, cut to what an agent can use, with the number of all rows.
pub(crate) fn shortened(args: &Value, mut answer: Value) -> Value {
    if !args["file"].is_string() {
        return answer;
    }
    let mut cut = serde_json::Map::new();
    for (key, value) in answer.as_object_mut().into_iter().flatten() {
        if let Value::Array(rows) = value && rows.len() > MAX_ANSWER_ROWS {
            cut.insert(key.clone(), json!(rows.len()));
            rows.truncate(MAX_ANSWER_ROWS);
        }
    }
    if !cut.is_empty() {
        answer["only_the_first_listed_of"] = Value::Object(cut);
    }
    answer
}
