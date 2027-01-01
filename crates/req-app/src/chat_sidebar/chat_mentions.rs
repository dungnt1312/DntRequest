//! `@` mentions and "Attach last response": the list that follows what is typed after `@`, the
//! chips, and turning them into (masked) text of the next question.

use super::ChatSidebar;
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::Workbench;
use anyhow::{Result, anyhow, ensure};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::api_tool_registry::ToolContext;
use req_core::chat_context_attach::{Mention, filter_mentions, mention_candidates, mention_content, message_with_attachments, response_content};
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::http_request_sender::ResponseData;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;
use std::sync::Arc;

const PICKER_ROWS: usize = 8;

pub(crate) enum ContextChip {
    Mention(Mention),
    /// The response (or failure) of the active tab of this panel, read when the question is sent.
    LastResponse(WeakEntity<Workbench>),
}

impl ContextChip {
    pub fn label(&self) -> String {
        match self {
            ContextChip::Mention(mention) => format!("@{}", mention.label()),
            ContextChip::LastResponse(_) => "last response".into(),
        }
    }
}

pub(crate) struct MentionPicker {
    all: Vec<Mention>,
    query: String,
}

/// A response as text of a question about `project`; one of another project is refused, since only the secrets of
/// `project` are hidden.
fn response_text(project: &Workspace, from: Option<&Workspace>, request: &str, outcome: Result<Arc<ResponseData>, String>) -> Result<String> {
    ensure!(from.is_some_and(|from| ProjectKey::of(from) == ProjectKey::of(project)), "the attached response is of another project than this chat: remove the chip");
    let secrets = workspace_secrets(project)?;
    let body = match outcome {
        Ok(response) => response_content(&response, &secrets),
        Err(error) => secrets.mask(&format!("The send did not get a response: {error}")),
    };
    Ok(format!("{}\n{body}", secrets.mask(request)))
}

/// What follows the last `@` that starts a word, while it is being typed.
fn mention_query(text: &str) -> Option<(usize, &str)> {
    let at = text.rfind('@')?;
    let starts_word = text[..at].chars().next_back().is_none_or(char::is_whitespace);
    let query = &text[at + 1..];
    (starts_word && !query.contains('\n') && query.len() <= 60).then_some((at, query))
}

impl ChatSidebar {
    pub(crate) fn follow_mention_query(&mut self, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        match mention_query(&value) {
            Some((_, query)) => {
                let query = query.to_string();
                match &mut self.picker {
                    Some(picker) => picker.query = query,
                    None => {
                        self.picker = self.workspace(cx).map(|ws| MentionPicker { all: mention_candidates(&ws), query });
                    }
                }
            }
            None => self.picker = None,
        }
        cx.notify();
    }

    /// The "@" button: types it, which opens the list.
    pub(crate) fn start_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        let space = if value.is_empty() || value.ends_with(char::is_whitespace) { "" } else { " " };
        let value = format!("{value}{space}@");
        self.input.update(cx, |state, cx| {
            state.set_value(value, window, cx);
            state.focus(window, cx);
        });
        self.follow_mention_query(cx);
    }

    fn matches(&self) -> Vec<Mention> {
        self.picker.as_ref().map_or_else(Vec::new, |p| filter_mentions(&p.all, &p.query, PICKER_ROWS).into_iter().cloned().collect())
    }

    fn pick_mention(&mut self, mention: Mention, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        if let Some((at, _)) = mention_query(&value) {
            let value = value[..at].to_string();
            self.input.update(cx, |state, cx| {
                state.set_value(value, window, cx);
                state.focus(window, cx);
            });
        }
        self.picker = None;
        if !self.conversation.chips.iter().any(|c| matches!(c, ContextChip::Mention(m) if *m == mention)) {
            self.conversation.chips.push(ContextChip::Mention(mention));
        }
        cx.notify();
    }

    /// Enter with the list open; false when there is nothing to pick.
    pub(crate) fn pick_first_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(first) = self.matches().into_iter().next() else { return false };
        // Enter also put a line break in the input: the query is what precedes it.
        let value = self.input.read(cx).value().trim_end_matches(['\r', '\n']).to_string();
        self.input.update(cx, |state, cx| state.set_value(value, window, cx));
        self.pick_mention(first, window, cx);
        true
    }

    pub(crate) fn attach_last_response(&mut self, cx: &mut Context<Self>) {
        match self.focused_panel_of_project(cx) {
            None => {
                let reason = self.elsewhere(cx).map_or_else(|| "No panel is open".to_string(), |elsewhere| elsewhere.reason());
                ui_toast::show(Toast::info(reason), cx);
            }
            Some(panel) if panel.read(cx).last_response(cx).is_none() => ui_toast::show(Toast::info("The open request has no response yet"), cx),
            Some(panel) => {
                self.conversation.chips.retain(|c| !matches!(c, ContextChip::LastResponse(_)));
                self.conversation.chips.push(ContextChip::LastResponse(panel.downgrade()));
            }
        }
        cx.notify();
    }

    pub(crate) fn remove_chip(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.conversation.chips.len() {
            self.conversation.chips.remove(index);
        }
        cx.notify();
    }

    /// The typed text plus the content of every chip, secrets masked.
    pub(crate) fn question_with_context(&self, text: &str, ctx: Option<&ToolContext>, cx: &App) -> Result<String> {
        if self.conversation.chips.is_empty() {
            return Ok(text.to_string());
        }
        let ctx = ctx.ok_or_else(|| anyhow!("the workspace folder isn't open, so nothing can be attached"))?;
        let secrets = workspace_secrets(&ctx.workspace)?;
        let mut attached = Vec::new();
        for chip in &self.conversation.chips {
            let content = match chip {
                ContextChip::Mention(mention) => mention_content(ctx, mention, &secrets)?,
                ContextChip::LastResponse(panel) => {
                    let panel = panel.upgrade();
                    let panel = panel.as_ref().map(|panel| panel.read(cx));
                    let (request, outcome) = panel.and_then(|panel| panel.last_response(cx)).ok_or_else(|| anyhow!("the open request has no response any more: remove the chip"))?;
                    response_text(&ctx.workspace, panel.and_then(|panel| panel.workspace()).as_ref(), &request, outcome)?
                }
            };
            attached.push((chip.label(), content));
        }
        Ok(message_with_attachments(text, &attached))
    }

    pub(crate) fn render_mention_picker(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.picker.as_ref()?;
        let tk = tokens(cx);
        let matches = self.matches();
        let empty = matches.is_empty();
        let rows = matches.into_iter().enumerate().map(|(i, mention)| {
            div()
                .id(("chat-mention-row", i))
                .px(space::MD)
                .py(space::XS)
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(mention.label())
                .on_click(cx.listener(move |this, _, window, cx| this.pick_mention(mention.clone(), window, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let list = v_flex().p(space::XS).rounded(px(radius::MD)).bg(tk.surface_raised).border_1().border_color(tk.border_strong).text_size(px(text_size::caption())).children(rows);
        Some(if empty { list.child(div().px(space::MD).py(space::XS).text_color(tk.text_tertiary).child("Nothing matches")) } else { list })
    }
}

#[cfg(test)]
mod tests {
    use super::{mention_query, response_text};
    use req_core::collection_environment_store::CollectionEnvironments;
    use req_core::environment_store::{EnvVar, Environment};
    use req_core::workspace_store::Workspace;

    #[test]
    fn a_response_of_another_project_cannot_be_attached() {
        const SECRET: &str = "tok-9f8e7d6c5b4a-long";
        let dir = std::env::temp_dir().join(format!("req-chat-attach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let open = |name: &str| Workspace::open(dir.join(name)).unwrap().with_data_dir(dir.join("data"));
        let (shop, billing) = (open("shop"), open("billing"));
        std::fs::create_dir_all(shop.root().join("api")).unwrap();
        let environment = Environment { name: "dev".into(), variables: vec![EnvVar::new("token", SECRET)], ..Default::default() };
        CollectionEnvironments::open(&shop, "api").unwrap().save(&environment).unwrap();
        let failed = || Err(format!("no answer to {SECRET}"));
        let own = response_text(&shop, Some(&shop), &format!("GET /{SECRET}"), failed()).unwrap();
        assert!(own.contains("GET /{{token}}") && own.contains("no answer to {{token}}") && !own.contains(SECRET), "{own}");
        for from in [Some(&shop), None] {
            let refused = format!("{:#}", response_text(&billing, from, "GET /", failed()).unwrap_err());
            assert!(refused.contains("another project") && !refused.contains(SECRET), "{refused}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mention_starts_at_a_word_and_ends_at_a_line_break() {
        assert_eq!(mention_query("fix @log"), Some((4, "log")));
        assert_eq!(mention_query("@"), Some((0, "")));
        assert_eq!(mention_query("me@example"), None);
        assert_eq!(mention_query("@a\nmore"), None);
    }
}
