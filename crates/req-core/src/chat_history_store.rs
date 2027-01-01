//! Saved AI chat conversations: one JSON file per conversation in
//! `%APPDATA%\ReqStudio\chats\<id>.json` — the wire-format messages (to continue it) and the
//! shown entries (to redraw it). Screenshots are not kept: image parts become a note and the shown
//! entry keeps only how many there were. Local only, never sent anywhere, but plain text: `masked_for_disk`
//! takes the secrets out before a save.

use crate::chat_outbound_redaction::redact_messages;
use crate::llm_chat_protocol::message_text;
use crate::project_ref::ProjectKey;
use crate::secret_mask::SecretSet;
use crate::variable_edit::SET_VARIABLES;
use crate::app_paths::{app_data_dir as cache_dir, write_file_atomic};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Oldest conversations beyond this are deleted on save.
pub const MAX_SAVED_CONVERSATIONS: usize = 100;
const TITLE_CHARS: usize = 60;

/// One shown line of a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StoredEntry {
    User { text: String, images: usize },
    Step(String),
    /// Raw answer text (icons are re-added when shown).
    Assistant(String),
    Error(String),
    /// A tool card. `status` is what happened to it ("done", "failed", "applied"...); `diff` holds
    /// (`+`, `-` or space, line).
    Tool { label: String, target: String, status: String, diff: Vec<(char, String)> },
    /// Token usage at the end of a turn.
    Usage { prompt: u64, completion: u64 },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Conversation {
    /// Creation time in ms, as text (also the file name).
    pub id: String,
    pub title: String,
    /// The user's own title (`chat_history_library::rename_conversation`).
    #[serde(default)]
    pub custom_title: Option<String>,
    /// The project it is about: it is opened and exported only with the secrets of that one. `None` = saved by an older
    /// version.
    #[serde(default)]
    pub project: Option<ProjectKey>,
    pub updated_ms: u64,
    /// OpenAI-format messages (images replaced by a note).
    pub messages: Vec<Value>,
    pub entries: Vec<StoredEntry>,
}

/// List row of a saved conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversationInfo {
    pub id: String,
    pub title: String,
    /// `None` = saved by an older version.
    pub project: Option<ProjectKey>,
    pub updated_ms: u64,
}

/// One at a time: a chat read before `chat_history_cleaning` rewrote it must not be saved after it.
static HISTORY: Mutex<()> = Mutex::new(());

pub(crate) fn history_lock() -> MutexGuard<'static, ()> {
    HISTORY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn chats_dir() -> PathBuf {
    cache_dir().join("chats")
}

/// Ids are digits only (they become file names).
fn chat_file(id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).then(|| chats_dir().join(format!("{id}.json")))
}

/// Title from the first question (first line, shortened).
pub fn title_from(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Screenshot");
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        title.push('…');
    }
    title
}

/// Messages without image data (a note keeps the fact that images were sent).
fn without_images(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| match &m["content"] {
            Value::Array(parts) if parts.iter().any(|p| p["type"] == "image_url") => {
                let mut m = m.clone();
                m["content"] = Value::String(format!("{} [image sent earlier]", message_text(&m)).trim().to_string());
                m
            }
            _ => m.clone(),
        })
        .collect()
}

/// Tool and argument that bring values of variables. No vault knows them before the user applies the change, so no mask
/// would find them, and one that is discarded must leave nothing. With a third name the argument is a list, and that
/// field of each entry is the value.
const ARGUMENTS_WITH_VALUES: [(&str, &str, Option<&str>); 3] = [("set_environment_variable", "value", None), ("import_collection", "text", None), (SET_VARIABLES, "variables", Some("value"))];

/// Whatever has not the form it should have is hidden as a whole.
fn hide(value: &mut Value, field: Option<&str>) {
    match (value, field) {
        (Value::Array(entries), Some(field)) => {
            for entry in entries {
                match entry {
                    Value::Object(entry) => entry.get_mut(field).into_iter().for_each(|value| hide(value, None)),
                    entry => hide(entry, None),
                }
            }
        }
        (value, _) => *value = Value::String("(hidden)".into()),
    }
}

/// Takes the values of variables out of the arguments of a call of `tool`, for the chat's file and for its cards.
pub fn hide_argument_values(tool: &str, args: &mut Value) {
    let Some((_, argument, field)) = ARGUMENTS_WITH_VALUES.iter().find(|(name, ..)| *name == tool) else { return };
    if let Some(value) = args.get_mut(*argument) {
        hide(value, *field);
    }
}

fn hide_values_of_calls(messages: &mut [Value]) {
    for call in messages.iter_mut().filter_map(|message| message.get_mut("tool_calls")?.as_array_mut()).flatten() {
        let Some(function) = call.get_mut("function").and_then(Value::as_object_mut) else { continue };
        let Some((tool, ..)) = ARGUMENTS_WITH_VALUES.iter().find(|(tool, ..)| function.get("name").and_then(Value::as_str) == Some(*tool)) else { continue };
        let args = function.get("arguments").and_then(Value::as_str).and_then(|text| serde_json::from_str::<serde_json::Map<String, Value>>(text).ok());
        let mut args = Value::Object(args.unwrap_or_default());
        hide_argument_values(tool, &mut args);
        function.insert("arguments".into(), Value::String(args.to_string()));
    }
}

/// The conversation with `{{name}}` in place of every secret, also of one the user typed. Messages are
/// masked like those to the provider, since they go there when the chat is continued.
pub fn masked_for_disk(mut conversation: Conversation, secrets: &SecretSet) -> Conversation {
    hide_values_of_calls(&mut conversation.messages);
    let mut body = serde_json::json!({ "messages": std::mem::take(&mut conversation.messages) });
    redact_messages(&mut body, secrets);
    conversation.messages = body["messages"].as_array_mut().map(std::mem::take).unwrap_or_default();
    let mask = |text: &mut String| *text = secrets.mask(text);
    for entry in &mut conversation.entries {
        match entry {
            StoredEntry::User { text, .. } | StoredEntry::Step(text) | StoredEntry::Assistant(text) | StoredEntry::Error(text) => mask(text),
            StoredEntry::Tool { label, target, diff, .. } => [label, target].into_iter().chain(diff.iter_mut().map(|(_, line)| line)).for_each(mask),
            StoredEntry::Usage { .. } => {}
        }
    }
    // Made from the masked question: a title cut inside a secret would keep the first half of it.
    let question = conversation.entries.iter().find_map(|entry| if let StoredEntry::User { text, .. } = entry { Some(title_from(text)) } else { None });
    conversation.title = question.unwrap_or_else(|| secrets.mask(&conversation.title));
    conversation.custom_title = conversation.custom_title.map(|title| secrets.mask(&title));
    conversation
}

pub fn save_conversation(conversation: &Conversation) -> Result<()> {
    let _guard = history_lock();
    let path = chat_file(&conversation.id).context("invalid conversation id")?;
    std::fs::create_dir_all(chats_dir()).context("couldn't create the chats folder")?;
    // A save after a turn does not carry the title the user gave: keep the one on disk.
    let custom_title = conversation.custom_title.clone().or_else(|| read_conversation(&conversation.id).and_then(|c| c.custom_title));
    let stored = Conversation { messages: without_images(&conversation.messages), custom_title, ..conversation.clone() };
    write_file_atomic(&path, &serde_json::to_vec(&stored)?).context("couldn't write the conversation")?;
    prune_old();
    Ok(())
}

pub fn load_conversation(id: &str) -> Option<Conversation> {
    let _guard = history_lock();
    read_conversation(id)
}

fn read_conversation(id: &str) -> Option<Conversation> {
    serde_json::from_slice(&std::fs::read(chat_file(id)?).ok()?).ok()
}

pub fn delete_conversation(id: &str) {
    if let Some(path) = chat_file(id) {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn chat_files() -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(chats_dir()) else { return Vec::new() };
    dir.flatten().map(|e| e.path()).filter(|path| path.extension().is_some_and(|x| x == "json")).collect()
}

/// Saved conversations, most recently updated first.
pub fn list_conversations() -> Vec<ConversationInfo> {
    let mut out: Vec<ConversationInfo> = chat_files()
        .iter()
        .filter_map(|file| serde_json::from_slice::<Conversation>(&std::fs::read(file).ok()?).ok())
        .map(|c| ConversationInfo { id: c.id, title: c.custom_title.unwrap_or(c.title), project: c.project, updated_ms: c.updated_ms })
        .collect();
    out.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
    out
}

fn prune_old() {
    for old in list_conversations().into_iter().skip(MAX_SAVED_CONVERSATIONS) {
        delete_conversation(&old.id);
    }
}

#[cfg(test)]
mod tests {
    use super::{Conversation, StoredEntry, masked_for_disk};
    use crate::secret_mask::SecretSet;
    use serde_json::json;

    #[test]
    fn nothing_saved_holds_a_secret_the_user_typed() {
        const SECRET: &str = "tok-9f8e7d6c5b4a-long";
        let mut secrets = SecretSet::default();
        secrets.add("token", SECRET);
        let question = format!("why does this request answer 401? my token is {SECRET}");
        let conversation = Conversation {
            title: question.chars().take(52).collect(),
            messages: vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": format!("use {SECRET}")})],
            entries: vec![
                StoredEntry::User { text: question.clone(), images: 0 },
                StoredEntry::Assistant(format!("use {SECRET}")),
                StoredEntry::Error(SECRET.into()),
                StoredEntry::Tool { label: SECRET.into(), target: SECRET.into(), status: "done".into(), diff: vec![('+', SECRET.into())] },
            ],
            ..Default::default()
        };
        let saved = masked_for_disk(conversation, &secrets);
        let text = serde_json::to_string(&saved).unwrap();
        assert!(!text.contains("tok-9f") && saved.title.ends_with("my token is {{token}}"), "{text}");
        assert_eq!(saved.messages[0]["role"], "user");
    }

    /// Only staged, so no vault has it and the mask does not know it.
    #[test]
    fn nothing_saved_holds_a_value_that_the_chat_staged() {
        const STAGED: &str = "staged-7a6b5c4d3e2f";
        let call = |name: &str, arguments: String| json!({"id": "1", "type": "function", "function": {"name": name, "arguments": arguments}});
        let calls = [
            call("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "key", "value": STAGED}).to_string()),
            call("import_collection", json!({"collection": "shop", "text": format!("[\"{STAGED}\"]")}).to_string()),
            call("set_environment_variable", format!("{{\"value\": \"{STAGED}")),
            call("send_request", json!({"path": "shop/ping"}).to_string()),
        ];
        let conversation = Conversation { messages: vec![json!({"role": "assistant", "content": null, "tool_calls": calls})], ..Default::default() };
        let saved = masked_for_disk(conversation, &SecretSet::default());
        let text = serde_json::to_string(&saved).unwrap();
        assert!(!text.contains(STAGED) && text.contains("(hidden)") && text.contains("shop/ping"), "{text}");
        let first: serde_json::Value = serde_json::from_str(saved.messages[0]["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
        assert_eq!((&first["key"], &first["value"]), (&json!("key"), &json!("(hidden)")));
    }

    /// Names and switches stay; an argument of another form than the tool asks for is hidden as a whole.
    #[test]
    fn nothing_saved_holds_a_value_of_several_variables() {
        const STAGED: &str = "staged-7a6b5c4d3e2f";
        let lists = [
            json!([{"key": "token", "value": STAGED, "secret": true}, {"key": "later"}, {"key": "seen", "value": [STAGED]}, STAGED]),
            json!(format!("[{{\"key\": \"token\", \"value\": \"{STAGED}\"}}]")),
            json!({"token": STAGED}),
        ];
        let calls: Vec<_> = lists.iter().map(|list| json!({"id": "1", "type": "function", "function": {"name": "set_variables", "arguments": json!({"collection": "shop", "variables": list}).to_string()}})).collect();
        let conversation = Conversation { messages: vec![json!({"role": "assistant", "content": null, "tool_calls": calls})], ..Default::default() };
        let saved = masked_for_disk(conversation, &SecretSet::default());
        assert!(!serde_json::to_string(&saved).unwrap().contains(STAGED), "{:?}", saved.messages);
        let variables = |call: usize| serde_json::from_str::<serde_json::Value>(saved.messages[0]["tool_calls"][call]["function"]["arguments"].as_str().unwrap()).unwrap()["variables"].take();
        assert_eq!(variables(0), json!([{"key": "token", "value": "(hidden)", "secret": true}, {"key": "later"}, {"key": "seen", "value": "(hidden)"}, "(hidden)"]));
        assert_eq!((variables(1), variables(2)), (json!("(hidden)"), json!("(hidden)")));
    }
}
