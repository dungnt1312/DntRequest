//! A changed hook script in the words of a question. The yes to the question is one to the text in the file; the script
//! itself waits for a yes of its own (`hook_approvals`), and the question says so.

use crate::action_summary::SummaryWriter;
use crate::hook_approvals::is_same_script;
use crate::request_hooks::{HookSlot, Hooks, is_no_script, skip_text};

/// More than of a body: this is code, and it is what the user has to judge.
const MAX_SCRIPT_LINES: usize = 60;

pub(crate) fn hooks(w: &mut SummaryWriter, old: &Hooks, new: &Hooks) {
    if old.imported != new.imported {
        // Removed only by replacing the whole request; written only by an import.
        w.say("Imported script", if new.imported == Default::default() { "removed. It never ran" } else { "kept as a note for you. It never runs" });
    }
    for (slot, label) in [(HookSlot::Before, "Hook before request"), (HookSlot::After, "Hook after response")] {
        let (before, after) = (old.script(slot), new.script(slot));
        if is_same_script(before, after) {
            continue;
        }
        let lines = after.lines().count();
        let text = match (is_no_script(before), is_no_script(after)) {
            (_, true) => "removed. Requests wait for your review when it was approved".to_string(),
            (true, _) => format!("new script, {lines} line{}. It waits for your review before it runs", if lines == 1 { "" } else { "s" }),
            _ => "script changed. It waits for your review before it runs".to_string(),
        };
        w.warn(label, text);
        w.text_diff(label, before, after, MAX_SCRIPT_LINES);
    }
}

/// No tool sets the list, but one that replaces the whole request drops it.
pub(crate) fn skipped(w: &mut SummaryWriter, old: &[String], new: &[String]) {
    let (old, new) = (skip_text(old), skip_text(new));
    if old != new {
        w.warn("Skipped hooks", "changed. The list waits for your review");
        w.text_diff("Skipped hooks", &old, &new, MAX_SCRIPT_LINES);
    }
}
