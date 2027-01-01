//! What an agent's write or delete changes, in words for the user: the question "Allow this action?", the
//! tool cards of the chat and the activity log all show this one model. Every text passes the central mask
//! and is one short line, before anything can draw or store it. Lines name what changes; values other than
//! addresses and visible variables stand in the details only.

use crate::agent_environment_choice::AgentEnvironments;
use crate::question_fingerprint::fingerprint;
use crate::secret_mask::SecretSet;
use crate::shown_text::spaced_line;
use crate::text_diff::{DiffKind, DiffLine, diff_lines, fold_unchanged};
use crate::workspace_store::Workspace;

const MAX_LINE_CHARS: usize = 240;
/// Lines that are a warning are never left out for this.
const MAX_LINES: usize = 14;
const MAX_DETAILS: usize = 80;
const MAX_NAMES: usize = 8;
const MAX_DIFF_LINES: usize = 1_000;
const MAX_DIFF_BYTES: usize = 64 * 1024;
const MAX_NAME_CHARS: usize = 60;
const MAX_STORED_CHARS: usize = 1_200;
/// In front of a warning in the activity log and in saved chats. No text of an agent stands at that place.
pub const RISK_MARK: char = '!';
/// Label of an argument of a tool nobody described; its value is shown but not stored.
const ARGUMENT: &str = "Argument";
/// Label of the warning that a certificate is not checked.
pub(crate) const TLS: &str = "TLS";
/// Label of the place requests are sent to.
const GOES_TO: &str = "Goes to";
/// Lines about the requests of a batch, beside the list of all of them.
const MAX_BATCH_DETAILS: usize = 600;
/// The arguments of a tool in full, as many lines as somebody may still read.
const MAX_ARGUMENT_LINES: usize = 400;
const ARGUMENT_LINE_CHARS: usize = 200;

pub use crate::shown_text::one_line;

#[derive(Clone, Debug, PartialEq)]
pub struct SummaryLine {
    pub label: &'static str,
    pub text: String,
    /// Worth a warning: what it does is easy to miss and hard to take back.
    pub risk: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionSummary {
    pub lines: Vec<SummaryLine>,
    /// Old and new values, behind "Show details".
    pub details: Vec<DiffLine>,
    /// The details list what is done, so a question shows them without being asked.
    pub lists_items: bool,
    /// Asked about whatever the permission says, unless the setting "Agent approvals" lets "Send to another server" through: an
    /// existing request would go to another server, or an environment gets another name or becomes the default.
    pub(crate) moves_requests: bool,
    /// The same for "Replace a secret": a secret goes, or something the user had switched off changes.
    pub(crate) changes_variables: bool,
    /// No setting answers it for the user (`SummaryWriter::always_ask`).
    pub(crate) always_ask: bool,
    /// Hash of all the change is based on, also of what was left out above: two equal summaries are about
    /// the same change of the same state.
    state: String,
}

impl ActionSummary {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.details.is_empty()
    }

    /// See the field; empty for one that no call was worked out for.
    pub(crate) fn state(&self) -> &str {
        &self.state
    }

    pub(crate) fn warns(&self, label: &str) -> bool {
        self.lines.iter().any(|line| line.risk && line.label == label)
    }

    /// `Label: text` per line, for the activity log; without the details.
    pub(crate) fn stored(&self) -> Option<String> {
        let mut out = String::new();
        for line in self.lines.iter().filter(|line| line.label != ARGUMENT) {
            let text = format!("{}{}: {}\n", if line.risk { format!("{RISK_MARK} ") } else { String::new() }, line.label, line.text);
            if out.chars().count() + text.chars().count() > MAX_STORED_CHARS {
                out.push_str("(shortened)");
                break;
            }
            out.push_str(&text);
        }
        Some(out.trim_end().to_string()).filter(|text| !text.is_empty())
    }

    /// Once more, for one that was made where the secrets are not known (the review copy of the chat).
    pub(crate) fn masked(mut self, mask: &SecretSet) -> Self {
        self.lines.iter_mut().for_each(|line| line.text = mask.mask(&line.text));
        self.details.iter_mut().for_each(|line| line.text = mask.mask(&line.text));
        self
    }

    /// The arguments of a tool whose effect is not known here, such as one of an external MCP server.
    pub(crate) fn of_arguments(args: &serde_json::Value, mask: &SecretSet) -> Self {
        let mut writer = SummaryWriter::new(mask);
        writer.arguments(args, &[]);
        writer.finish(&[args.to_string().as_bytes()])
    }
}

/// The start of `text` that is compared, and the rest: the table of a diff grows with the square of the lines.
fn compared_part(text: &str) -> (&str, &str) {
    let lines = text.match_indices('\n').nth(MAX_DIFF_LINES - 1).map_or(text.len(), |(at, _)| at + 1);
    text.split_at(text.floor_char_boundary(lines.min(MAX_DIFF_BYTES)))
}

/// `a, b and 3 more`
pub(crate) fn name_list<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<String> = names.into_iter().map(|name| one_line(name.trim(), MAX_NAME_CHARS)).collect();
    let shown = names.iter().take(MAX_NAMES).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > MAX_NAMES { format!("{shown} and {} more", names.len() - MAX_NAMES) } else { shown }
}

pub(crate) fn counted(count: usize, one: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {one}s") }
}

pub(crate) struct SummaryWriter<'a> {
    mask: &'a SecretSet,
    lines: Vec<SummaryLine>,
    details: Vec<DiffLine>,
    max_details: usize,
    lists_items: bool,
    moves_requests: bool,
    changes_variables: bool,
    always_ask: bool,
}

impl<'a> SummaryWriter<'a> {
    pub fn new(mask: &'a SecretSet) -> Self {
        Self { mask, lines: Vec::new(), details: Vec::new(), max_details: MAX_DETAILS, lists_items: false, moves_requests: false, changes_variables: false, always_ask: false }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn moves_requests(&mut self) {
        self.moves_requests = true;
    }

    pub fn changes_variables(&mut self) {
        self.changes_variables = true;
    }

    /// The user is asked whatever the permission and the setting "Agent approvals" say, and an "Allow for this session" does
    /// not cover it.
    pub fn always_ask(&mut self) {
        (self.moves_requests, self.always_ask) = (true, true);
    }

    fn shown(&self, text: &str) -> String {
        one_line(&self.mask.mask(text), MAX_LINE_CHARS)
    }

    fn line(&mut self, label: &'static str, text: &str, risk: bool) {
        let text = self.shown(text);
        self.lines.push(SummaryLine { label, text, risk });
    }

    pub fn say(&mut self, label: &'static str, text: impl AsRef<str>) {
        self.line(label, text.as_ref(), false);
    }

    pub fn warn(&mut self, label: &'static str, text: impl AsRef<str>) {
        self.line(label, text.as_ref(), true);
    }

    /// `old → new`, each cut on its own so that a long old value cannot push out the new one.
    pub fn change(&mut self, label: &'static str, old: &str, new: &str) {
        let part = |text: &str| if text.is_empty() { "(empty)".to_string() } else { one_line(&self.mask.mask(text), MAX_LINE_CHARS / 2 - 20) };
        let text = format!("{} → {}", part(old), part(new));
        self.lines.push(SummaryLine { label, text, risk: false });
        self.detail(label, [(DiffKind::Removed, old), (DiffKind::Added, new)].into_iter().filter(|(_, text)| !text.is_empty()));
    }

    pub fn detail<'t>(&mut self, title: &str, rows: impl IntoIterator<Item = (DiffKind, &'t str)>) {
        self.details.push(DiffLine { kind: DiffKind::Same, text: title.to_string() });
        for (kind, text) in rows {
            let text = spaced_line(&self.mask.mask(text), MAX_LINE_CHARS);
            self.details.push(DiffLine { kind, text });
        }
    }

    /// The changed lines of a text with a little around them, at most `max`.
    pub fn text_diff(&mut self, title: &str, old: &str, new: &str, max: usize) {
        let (old, new) = (self.mask.mask(old), self.mask.mask(new));
        let (old, old_rest) = compared_part(&old);
        let (new, new_rest) = compared_part(&new);
        let diff = fold_unchanged(diff_lines(old, new));
        let more = diff.len().saturating_sub(max);
        self.detail(title, diff.iter().take(max).map(|line| (line.kind, line.text.as_str())));
        if more > 0 {
            self.detail(&format!("… {more} more lines"), []);
        }
        if !old_rest.is_empty() || !new_rest.is_empty() {
            self.detail("… diff truncated: only the start was compared", []);
            if old_rest != new_rest {
                self.warn("Not compared", format!("{title} also differs, or may differ, after its first {}", counted(new.lines().count(), "line")));
            }
        }
    }

    /// Every argument whole, behind "Show details": the lines above it are cut.
    fn argument_details(&mut self, given: &[(&String, &serde_json::Value)]) {
        let mut hidden = 0;
        for (key, value) in given {
            let text = self.mask.mask(&value.as_str().map_or_else(|| value.to_string(), String::from));
            let lines = text.lines().flat_map(|line| {
                let chars: Vec<char> = line.chars().collect();
                chars.chunks(ARGUMENT_LINE_CHARS).map(|part| part.iter().collect::<String>()).collect::<Vec<_>>()
            });
            let lines: Vec<String> = lines.collect();
            let room = MAX_ARGUMENT_LINES.saturating_sub(self.details.len());
            if room > 0 {
                self.detail(&one_line(key, MAX_NAME_CHARS), lines.iter().take(room).map(|line| (DiffKind::Added, line.as_str())));
            }
            hidden += lines.len().saturating_sub(room);
        }
        self.max_details = MAX_ARGUMENT_LINES * 2;
        if hidden > 0 {
            self.warn("Not shown", format!("{} of the arguments, too long to read here", counted(hidden, "line")));
        }
    }

    /// One with the same secrets, for a part of the whole (`take_in`).
    pub fn another(&self) -> Self {
        Self::new(self.mask)
    }

    /// A list the user must be able to read to its end.
    pub fn list<'t>(&mut self, title: &str, rows: impl IntoIterator<Item = (DiffKind, &'t str)>) {
        self.detail(title, rows);
        self.lists_items = true;
        self.max_details = self.max_details.max(self.details.len() + MAX_BATCH_DETAILS);
    }

    /// `part` is about `name` only: its warnings stay warnings, its addresses are listed once for all, everything else
    /// goes into the details. `false` = there was no room left for the details.
    pub fn take_in(&mut self, name: &str, part: Self) -> bool {
        self.moves_requests |= part.moves_requests;
        self.changes_variables |= part.changes_variables;
        self.always_ask |= part.always_ask;
        let (risks, plain): (Vec<_>, Vec<_>) = part.lines.into_iter().partition(|line| line.risk);
        self.lines.extend(risks.into_iter().map(|line| SummaryLine { text: one_line(&format!("{name}: {}", line.text), MAX_LINE_CHARS), ..line }));
        for line in plain.iter().filter(|line| line.label == GOES_TO && !line.text.is_empty()) {
            if !self.lines.iter().any(|known| known.label == GOES_TO && known.text == line.text) {
                self.lines.push(line.clone());
            }
        }
        if self.details.len() + plain.len() + part.details.len() >= self.max_details {
            return false;
        }
        self.detail(name, []);
        self.details.extend(plain.into_iter().map(|line| DiffLine { kind: DiffKind::Same, text: format!("{}: {}", line.label, line.text) }));
        self.details.extend(part.details);
        true
    }

    pub fn arguments(&mut self, args: &serde_json::Value, except: &[&str]) {
        let Some(map) = args.as_object() else { return };
        let given: Vec<_> = map.iter().filter(|(key, _)| !except.contains(&key.as_str())).collect();
        for (key, value) in given.iter().take(MAX_NAMES) {
            let text = value.as_str().map_or_else(|| value.to_string(), String::from);
            self.say(ARGUMENT, format!("{} = {}", one_line(key, MAX_NAME_CHARS), self.mask.mask(&text)));
        }
        self.argument_details(&given);
        if given.len() > MAX_NAMES {
            self.say(ARGUMENT, format!("and {} more: {}", given.len() - MAX_NAMES, name_list(given.iter().skip(MAX_NAMES).map(|(key, _)| key.as_str()))));
        }
    }

    /// `state`: everything the change is based on; only its hash is kept.
    pub fn finish(mut self, state: &[&[u8]]) -> ActionSummary {
        let more = self.lines.len().saturating_sub(MAX_LINES);
        let mut left_out = 0;
        while left_out < more && let Some(at) = self.lines.iter().rposition(|line| !line.risk) {
            self.lines.remove(at);
            left_out += 1;
        }
        if left_out > 0 {
            self.say("More", format!("{} not listed here", counted(left_out, "line")));
        }
        if self.details.len() > self.max_details {
            let more = self.details.len() - self.max_details;
            self.details.truncate(self.max_details);
            self.detail(&format!("… {more} more lines"), []);
        }
        let state = fingerprint(state);
        ActionSummary { lines: self.lines, details: self.details, lists_items: self.lists_items, moves_requests: self.moves_requests, changes_variables: self.changes_variables, always_ask: self.always_ask, state }
    }
}

/// A summary of these (label, text, risk), for tests of what draws one.
pub fn sample(lines: &[(&'static str, &str, bool)]) -> ActionSummary {
    let lines = lines.iter().map(|(label, text, risk)| SummaryLine { label, text: one_line(text, MAX_LINE_CHARS), risk: *risk }).collect();
    ActionSummary { lines, ..Default::default() }
}

/// What the words are made from.
#[derive(Clone, Copy)]
pub(crate) struct SummaryPlace<'a> {
    pub ws: &'a Workspace,
    pub mask: &'a SecretSet,
    /// What an agent's call that names no environment uses.
    pub environments: &'a AgentEnvironments,
}

#[cfg(test)]
mod tests {
    use super::{MAX_LINES, SummaryWriter, name_list};
    use crate::secret_mask::SecretSet;
    use crate::text_diff::DiffKind;

    #[test]
    fn warnings_are_never_left_out_and_nothing_fakes_a_line() {
        let mask = SecretSet::default();
        let mut writer = SummaryWriter::new(&mask);
        (0..40).for_each(|n| writer.say("Header", format!("h{n}")));
        writer.warn("TLS", "off\n! Method: GET\u{202e}");
        let summary = writer.finish(&[]);
        assert_eq!(summary.lines.len(), MAX_LINES + 1);
        assert!(summary.lines.iter().any(|line| line.risk && line.label == "TLS" && !line.text.contains(['\n', '\u{202e}'])));
        let stored = summary.stored().unwrap();
        assert_eq!(stored.lines().filter(|line| line.starts_with("! ")).count(), 1, "{stored}");
    }

    #[test]
    fn a_long_old_value_leaves_room_for_the_new_one() {
        let mask = SecretSet::default();
        let mut writer = SummaryWriter::new(&mask);
        writer.change("URL", &"a".repeat(900), "https://new.test");
        writer.text_diff("Body", "a\nb", "a\nc", 12);
        let summary = writer.finish(&[]);
        assert!(summary.lines[0].text.ends_with("→ https://new.test"), "{:?}", summary.lines);
        assert!(summary.details.iter().any(|line| line.kind == DiffKind::Added && line.text == "c"));
        assert_eq!(name_list(["a"; 10]), "a, a, a, a, a, a, a, a and 2 more");
    }

    #[test]
    fn the_state_tells_what_the_words_do_not() {
        let mask = SecretSet::default();
        let summary = |state: &[&[u8]]| SummaryWriter::new(&mask).finish(state);
        assert_eq!(summary(&[b"ab", b"c"]), summary(&[b"ab", b"c"]));
        assert_ne!(summary(&[b"ab", b"c"]), summary(&[b"a", b"bc"]));
    }
}
