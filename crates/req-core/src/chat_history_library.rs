//! Finding and sharing saved conversations: rename, search by title or text, export as Markdown.

use crate::chat_history_store::{Conversation, ConversationInfo, StoredEntry, list_conversations, load_conversation, save_conversation};
use anyhow::{Context, Result, ensure};

/// Gives a conversation a title of the user's own; it survives later turns.
pub fn rename_conversation(id: &str, title: &str) -> Result<()> {
    let title = title.trim();
    ensure!(!title.is_empty(), "the title is empty");
    let mut conversation = load_conversation(id).context("the conversation is gone")?;
    conversation.custom_title = Some(title.to_string());
    save_conversation(&conversation)
}

fn texts(entry: &StoredEntry) -> Vec<&str> {
    match entry {
        StoredEntry::User { text, .. } => vec![text],
        StoredEntry::Assistant(text) | StoredEntry::Step(text) | StoredEntry::Error(text) => vec![text],
        StoredEntry::Tool { label, target, .. } => vec![label, target],
        StoredEntry::Usage { .. } => Vec::new(),
    }
}

/// Saved conversations whose title or text holds `query`, ignoring case; all when it is blank.
pub fn search_conversations(query: &str) -> Vec<ConversationInfo> {
    let query = query.trim().to_lowercase();
    let all = list_conversations();
    if query.is_empty() {
        return all;
    }
    let found = |text: &str| text.to_lowercase().contains(&query);
    all.into_iter()
        .filter(|info| found(&info.title) || load_conversation(&info.id).is_some_and(|c| c.entries.iter().flat_map(texts).any(found)))
        .collect()
}

/// The conversation as a Markdown document. Mask it before it leaves the app.
pub fn conversation_markdown(conversation: &Conversation) -> String {
    let title = conversation.custom_title.as_deref().unwrap_or(&conversation.title);
    let mut out = format!("# {title}\n");
    for entry in &conversation.entries {
        match entry {
            StoredEntry::User { text, images } => {
                out.push_str(&format!("\n## You\n\n{text}\n"));
                if *images > 0 {
                    out.push_str(&format!("\n_{images} image(s) not exported_\n"));
                }
            }
            StoredEntry::Assistant(text) => out.push_str(&format!("\n## AI\n\n{text}\n")),
            StoredEntry::Step(text) => out.push_str(&format!("\n_{text}_\n")),
            StoredEntry::Error(text) => out.push_str(&format!("\n> Error: {text}\n")),
            StoredEntry::Tool { label, target, status, diff } => {
                out.push_str(&format!("\n**{label}** ({status}) {target}\n"));
                if !diff.is_empty() {
                    out.push_str("\n````diff\n");
                    diff.iter().for_each(|(mark, line)| out.push_str(&format!("{mark}{line}\n")));
                    out.push_str("````\n");
                }
            }
            StoredEntry::Usage { .. } => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_keeps_questions_answers_and_diffs() {
        let conversation = Conversation {
            title: "First".into(),
            custom_title: Some("Users API".into()),
            entries: vec![
                StoredEntry::User { text: "add it".into(), images: 0 },
                StoredEntry::Tool { label: "Save request a".into(), target: String::new(), status: "applied".into(), diff: vec![('+', "x".into())] },
                StoredEntry::Assistant("done".into()),
            ],
            ..Default::default()
        };
        let text = conversation_markdown(&conversation);
        assert!(text.starts_with("# Users API\n"));
        assert!(text.contains("## You\n\nadd it") && text.contains("**Save request a** (applied)") && text.contains("+x\n") && text.contains("## AI\n\ndone"));
    }
}
