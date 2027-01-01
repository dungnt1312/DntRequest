//! Which hook scripts an agent has written with a tool, by hash. The setting "Agent approvals" is about these only: a script
//! that came with a copied folder, from git or out of another editor waits for the user in every setting. Being listed here is
//! no yes: with "Ask" it changes nothing.

use crate::api_tool_registry::ToolContext;
use crate::hook_approvals::{same_line_ends, sha256_of};
use crate::request_hooks::{HookPlace, HookSlot, is_no_script};
use crate::trusted_collection_store::TrustedCollection;
use anyhow::Result;

/// The oldest go; their scripts wait again.
const MAX_SCRIPTS: usize = 2_000;

/// A script counts wherever it stands, so that it may be moved. That there is none any more counts for the place.
fn hash_of(place: &HookPlace, text: &str) -> String {
    let removed_at = if is_no_script(text) { place.key() } else { String::new() };
    let text = if is_no_script(text) { "".into() } else { same_line_ends(text) };
    sha256_of(&["req-studio-agent-script-1", &removed_at, &text])
}

/// Which hooks a request skips is for the user only, so no agent has written that.
pub(crate) fn is_by_agent(scripts: &[String], place: &HookPlace, text: &str) -> bool {
    place.slot() != HookSlot::Skip && scripts.contains(&hash_of(place, text))
}

/// `written`: what a tool has put into the file of `collection`, or into the review copy of it.
pub(crate) fn note_agent_scripts(ctx: &ToolContext, collection: &str, written: &[(HookPlace, &str)]) -> Result<()> {
    let ws = ctx.real_workspace();
    // One that is only staged has no vault yet.
    if written.is_empty() || !ws.root().join(collection).is_dir() {
        return Ok(());
    }
    let new: Vec<String> = written.iter().map(|(place, text)| hash_of(place, text)).collect();
    TrustedCollection::open(ws, collection)?.update(|data| {
        data.agent_scripts.retain(|known| !new.contains(known));
        data.agent_scripts.extend(new);
        let surplus = data.agent_scripts.len().saturating_sub(MAX_SCRIPTS);
        data.agent_scripts.drain(..surplus);
    })
}