//! Variables of an environment that one call sets, in the words of one question. One variable is described in lines; of
//! several, each stands in a list that is read to its end. A secret that gets another value has a warning of its own.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted};
use crate::action_summary_addresses::describe_variable_addresses;
use crate::environment_store::{EnvVar, Environment};
use crate::text_diff::DiffKind;
use crate::variable_address_use::address_use;
use crate::variable_edit::VariableEdit;

/// Label of the warning that a secret gets another value.
pub(crate) const SECRET_REPLACED: &str = "Secret";

const LOST: &str = "the old one is overwritten, and only \"Undo\" brings it back, until the app is closed";

/// One edit beside what is there now.
struct Row<'a> {
    edit: &'a VariableEdit,
    old: Option<&'a EnvVar>,
    was_secret: bool,
    secret: bool,
    /// Switched off by the user, and not any more.
    was_off: bool,
}

impl<'a> Row<'a> {
    fn of(edit: &'a VariableEdit, before: Option<&'a Environment>) -> Self {
        let old = before.and_then(|e| e.variables.iter().find(|v| edit.is_of(v)));
        let was_secret = old.is_some_and(|v| v.secret);
        let was_off = before.is_some_and(|e| edit.touches_switched_off(&e.variables));
        Self { edit, old, was_secret, was_off, secret: was_secret || edit.secret.unwrap_or(old.is_none_or(|old| old.secret)) }
    }

    fn kind(&self) -> &'static str {
        match (self.old, self.secret) {
            (None, true) => "new secret variable",
            (None, false) => "new visible variable",
            (Some(_), true) if self.was_secret => "secret variable",
            (Some(_), true) => "visible variable, becomes secret",
            (Some(_), false) => "visible variable",
        }
    }

    fn new_value(&self) -> &str {
        self.edit.value.as_deref().or(self.old.map(|old| old.value.as_str())).unwrap_or_default()
    }

    fn switches_off(&self) -> bool {
        self.edit.enabled == Some(false) && self.old.is_none_or(|old| old.enabled)
    }

    fn switched(&self) -> &'static str {
        match () {
            _ if self.switches_off() => ", switched off",
            _ if self.was_off => ", switched on",
            _ => "",
        }
    }

    /// Asked about unless the user's setting lets it through (`api_tool_environments::edits_let_through`).
    fn warn(&self, w: &mut SummaryWriter) {
        let key = &self.edit.key;
        if self.was_off {
            w.changes_variables();
            w.warn(if self.edit.remove { "Removes" } else { "Switched on" }, format!("{key}, which you had switched off{}", if self.edit.remove { "" } else { ": requests use it again" }));
        }
        match self.old {
            Some(_) if self.was_secret && self.edit.remove => {
                w.changes_variables();
                w.warn(SECRET_REPLACED, format!("{key} is removed with its value; only \"Undo\" brings it back, until the app is closed"));
            }
            Some(_) if self.was_secret && self.edit.value.is_some() => w.warn(SECRET_REPLACED, format!("{key} gets another value; {LOST}")),
            Some(_) if self.was_secret && self.switches_off() => w.warn(SECRET_REPLACED, format!("{key} is switched off, so requests go out without it; only you can switch it on again")),
            Some(_) if self.secret && !self.was_secret && self.edit.value.is_some() => w.warn(SECRET_REPLACED, format!("{key} gets another value and becomes a secret; {LOST}")),
            Some(_) if self.secret && !self.was_secret => w.warn(SECRET_REPLACED, format!("{key} becomes a secret; its value is not shown any more")),
            _ => {}
        }
    }

    fn list_kind(&self) -> DiffKind {
        match self.old {
            Some(_) if self.edit.remove => DiffKind::Removed,
            Some(_) => DiffKind::Same,
            None => DiffKind::Added,
        }
    }

    /// For the list of several.
    fn line(&self) -> String {
        if self.edit.remove {
            return format!("{}: {}, removed", self.edit.key, self.kind());
        }
        let value = match (self.old, self.secret) {
            (_, true) if self.edit.value.is_none() && self.old.is_none() => "without a value".to_string(),
            (_, true) => "value not shown".to_string(),
            (Some(old), false) if old.value == self.new_value() => "value stays as it is".to_string(),
            (Some(old), false) => format!("{} → {}", old.value, self.new_value()),
            (None, false) => self.new_value().to_string(),
        };
        format!("{}: {}, {value}{}", self.edit.key, self.kind(), self.switched())
    }
}

fn describe_one(w: &mut SummaryWriter, row: &Row, collection: &str, environment: &str) {
    w.say("Variable", format!("{} in {collection} › {environment}, {}{}", row.edit.key, row.kind(), if row.edit.remove { ", removed" } else { row.switched() }));
    row.warn(w);
    if row.edit.remove {
        // A secret has its warning.
        row.old.filter(|_| !row.was_secret).into_iter().for_each(|old| w.detail("Value", [(DiffKind::Removed, old.value.as_str())]));
        return;
    }    match row.old {
        // The warning says it.
        Some(_) if row.was_secret => {}
        // What was visible is a secret from now on, so it is not repeated.
        Some(_) if row.secret => w.say("Value", "replaced, not shown"),
        None if row.secret => w.say("Value", "not shown"),
        Some(old) if old.value == row.new_value() => w.say("Value", "stays as it is"),
        Some(old) => w.change("Value", &old.value, row.new_value()),
        None => {
            w.say("Value", row.new_value());
            w.detail("Value", [(DiffKind::Added, row.new_value())]);
        }
    }
}

pub(crate) fn describe_variables(w: &mut SummaryWriter, place: SummaryPlace, (collection, environment): (&str, &str), edits: &[VariableEdit], before: Option<&Environment>) {
    if before.is_none() {
        w.say("New environment", environment);
    }
    let rows: Vec<Row> = edits.iter().map(|edit| Row::of(edit, before)).collect();
    match &rows[..] {
        [row] => describe_one(w, row, collection, environment),
        rows => {
            let new = rows.iter().filter(|row| row.old.is_none()).count();
            let removed = rows.iter().filter(|row| row.edit.remove).count();
            let gone = if removed > 0 { format!(", {removed} removed") } else { String::new() };
            w.say("Sets", format!("{} in {collection} › {environment}: {new} new, {} changed{gone}", counted(rows.len(), "variable"), rows.len() - new - removed));
            rows.iter().for_each(|row| row.warn(w));
            let lines: Vec<(DiffKind, String)> = rows.iter().map(|row| (row.list_kind(), row.line())).collect();
            w.list("All variables", lines.iter().map(|(kind, text)| (*kind, text.as_str())));
        }
    }
    let name = before.map_or(environment, |found| found.name.as_str());
    let Some(was) = describe_variable_addresses(w, place, collection, name, before, edits) else { return };
    for row in rows.iter().filter(|row| row.old.is_some_and(|old| old.value != row.new_value()) || row.switches_off() || row.was_off || row.edit.remove) {
        let variable = if rows.len() > 1 { format!("{}: ", row.edit.key) } else { String::new() };
        match address_use(place.ws, &was, collection, name, &row.edit.key) {
            Ok(used) => used.text().into_iter().for_each(|text| w.warn("Used by", format!("{variable}{text}"))),
            Err(_) => w.warn("Used by", format!("{variable}not known: the approvals of the collection cannot be read")),
        }
    }
}
