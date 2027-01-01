//! How the events of a running turn change the transcript, and what happens when it ends.

use super::{ChatEntry, ChatSidebar, ToolCard};
use anyhow::Result;
use req_core::llm_chat_agent_loop::{CANCELLED, ChatTurn, TurnEnd, TurnEvent};

impl ChatSidebar {
    pub(super) fn apply_turn_event(&mut self, turn: u64, event: TurnEvent, usage: &mut (u64, u64)) {
        match event {
            TurnEvent::Text(piece) => match self.conversation.entries.last_mut() {
                Some(ChatEntry::Assistant { raw }) => raw.push_str(&piece),
                _ => self.conversation.entries.push(ChatEntry::Assistant { raw: piece }),
            },
            TurnEvent::ToolStarted { id, name, label, args } => {
                self.conversation.entries.push(ChatEntry::Tool(Box::new(ToolCard::running(id, name, label, &args))));
            }
            TurnEvent::ToolFinished { id, result, failed } => {
                let journal = self.conversation.journal.lock().unwrap_or_else(|e| e.into_inner());
                let card = self.conversation.entries.iter_mut().rev().find_map(|e| match e {
                    ChatEntry::Tool(card) if card.call_id == id => Some(card),
                    _ => None,
                });
                if let Some(card) = card {
                    card.finish(&result, failed, journal.find(turn, &id));
                }
            }
            TurnEvent::Usage { prompt, completion } => {
                usage.0 += prompt;
                usage.1 += completion;
            }
        }
    }

    pub(super) fn finish_turn(&mut self, turn: u64, usage: (u64, u64), result: Result<ChatTurn>) {
        self.busy = false;
        self.cancel = None;
        self.pending_delete = None;
        match result {
            Ok(done) => {
                self.conversation.history.extend(done.new_messages);
                match done.end {
                    TurnEnd::Answered => {}
                    TurnEnd::Stopped => self.conversation.entries.push(ChatEntry::Step(CANCELLED.into())),
                    TurnEnd::Failed(error) => self.conversation.entries.push(ChatEntry::Error(error)),
                }
            }
            Err(err) => {
                // Nothing happened: drop the unanswered question so the next one starts clean.
                self.conversation.history.pop();
                let text = format!("{err:#}");
                self.conversation.entries.push(if text == CANCELLED { ChatEntry::Step(text) } else { ChatEntry::Error(text) });
            }
        }
        let changed = self.conversation.journal.lock().unwrap_or_else(|e| e.into_inner()).can_undo(turn);
        if changed || usage != (0, 0) {
            self.conversation.entries.push(ChatEntry::TurnEnd { turn, prompt: usage.0, completion: usage.1 });
        }
        self.persist();
    }
}
