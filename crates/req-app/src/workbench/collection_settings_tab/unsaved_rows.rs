//! What was typed in the variables of an environment and cannot be saved yet (a secret that is too short, a value without a
//! name), while other rows take its place in the tab. In memory only, and never under another environment.

use super::CollectionSettingsView;
use super::variable_editor::Editor;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::environment_store::EnvVar;

/// Of one environment. Not `Debug`: it holds values.
pub(super) struct UnsavedRows {
    /// As they stand in the table.
    rows: Vec<EnvVar>,
    /// The file as it was when they were typed.
    base: Vec<EnvVar>,
}

impl UnsavedRows {
    /// The rows of the file with what was typed in them, and the names where the file has a newer value than the typed one:
    /// that value stays in its row, and the typed one stands at the end without a name.
    fn onto(self, disk: &[EnvVar]) -> (Vec<EnvVar>, Vec<String>) {
        let Self { rows, base } = self;
        if disk == base {
            return (rows, Vec::new());
        }
        let place = |list: &[EnvVar], name: &str| list.iter().position(|var| var.key.trim() == name);
        let (mut used, mut result, mut nameless, mut newer) = (vec![false; rows.len()], Vec::new(), Vec::new(), Vec::new());
        for now in disk {
            let name = now.key.trim();
            let before = place(&base, name);
            let unchanged = before.is_some_and(|at| base[at] == *now);
            let Some(at) = place(&rows, name) else {
                if !unchanged {
                    result.push(now.clone());
                } else if let Some(at) = before.filter(|at| rows.len() == base.len() && !used[*at] && place(&base, &rows[*at].key).is_none()) {
                    // Renamed: a command follows its variable by the place.
                    used[at] = true;
                    result.push(rows[at].clone());
                }
                continue;
            };
            used[at] = true;
            let typed = &rows[at];
            if unchanged {
                result.push(typed.clone());
                continue;
            }
            result.push(now.clone());
            if !typed.value.is_empty() && typed.value != now.value && before.is_none_or(|at| base[at].value != typed.value) {
                nameless.push(EnvVar { key: String::new(), ..typed.clone() });
                newer.push(name.to_string());
            }
        }
        // Those that are new, or that the file has no longer.
        let rest = rows.into_iter().zip(used).filter(|(row, used)| !used && !base.contains(row)).map(|(row, _)| row);
        result.extend(rest);
        result.extend(nameless);
        (result, newer)
    }
}

impl CollectionSettingsView {
    /// Closes the rows that are shown. What is not saved of them comes back with `take_unsaved`.
    pub(super) fn put_away(&mut self, cx: &App) {
        if let Some(editor) = self.editor.take()
            && editor.is_unsaved(cx)
        {
            let rows = UnsavedRows { rows: editor.typed(cx), base: editor.base };
            self.unsaved.insert(editor.name, rows);
        }
    }

    /// The rows to show for an environment whose file has these.
    pub(super) fn take_unsaved(&mut self, environment: &str, disk: &[EnvVar], cx: &mut App) -> Vec<EnvVar> {
        let Some(unsaved) = self.unsaved.remove(environment) else { return disk.to_vec() };
        let (rows, newer) = unsaved.onto(disk);
        for name in newer {
            ui_toast::show(Toast::info(format!("\"{name}\" was changed by another program. What you typed is in a row without a name, not saved.")), cx);
        }
        rows
    }

    /// Of an environment that is not shown.
    pub(super) fn is_unsaved(&self, environment: &str) -> bool {
        self.unsaved.contains_key(environment)
    }

    /// Something in any environment that saving now does not save.
    pub(crate) fn has_unsaved_rows(&self, cx: &App) -> bool {
        !self.unsaved.is_empty() || self.editor.as_ref().is_some_and(|editor| editor.has_unnamed(cx) || editor.is_held_back(cx))
    }
}

impl Editor {
    fn is_unsaved(&self, cx: &App) -> bool {
        self.has_unnamed(cx) || self.variables(cx) != self.base
    }

    /// The variable is about to be read from the file: its row gives way.
    pub fn forget(&mut self, name: &str, cx: &App) {
        self.rows.retain(|row| row.key.read(cx).value().trim() != name);
        self.base.retain(|var| var.key.trim() != name);
    }
}

#[cfg(test)]
mod tests {
    use super::UnsavedRows;
    use req_core::environment_store::EnvVar;

    fn vars(list: &[(&str, &str)]) -> Vec<EnvVar> {
        list.iter().map(|(name, value)| EnvVar::new(*name, *value)).collect()
    }

    fn onto(base: &[(&str, &str)], rows: &[(&str, &str)], disk: &[(&str, &str)]) -> (Vec<(String, String)>, Vec<String>) {
        let (rows, newer) = UnsavedRows { rows: vars(rows), base: vars(base) }.onto(&vars(disk));
        (rows.into_iter().map(|var| (var.key, var.value)).collect(), newer)
    }

    fn expect(rows: &[(&str, &str)], newer: &[&str]) -> (Vec<(String, String)>, Vec<String>) {
        (rows.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(), newer.iter().map(|name| name.to_string()).collect())
    }

    #[test]
    fn the_file_gives_every_row_that_was_not_touched() {
        let base = [("a", "1"), ("b", "2"), ("c", "3")];
        assert_eq!(onto(&base, &[("a", "1"), ("b", "x"), ("c", "3"), ("", "y")], &[("d", "4"), ("b", "2"), ("a", "9")]), expect(&[("d", "4"), ("b", "x"), ("a", "9"), ("", "y")], &[]));
    }

    #[test]
    fn a_newer_value_stays_and_the_typed_one_stands_apart() {
        assert_eq!(onto(&[("a", "1")], &[("a", "x")], &[("a", "9")]), expect(&[("a", "9"), ("", "x")], &["a"]));
        assert_eq!(onto(&[], &[("a", "x")], &[("a", "9")]), expect(&[("a", "9"), ("", "x")], &["a"]), "added on both sides");
        assert_eq!(onto(&[("a", "1")], &[("a", "x")], &[("a", "x")]), expect(&[("a", "x")], &[]), "the same one");
        assert_eq!(onto(&[("a", "1")], &[("a", "")], &[("a", "9")]), expect(&[("a", "9")], &[]), "nothing was typed");
        assert_eq!(onto(&[("a", "1"), ("b", "2")], &[("a", "x"), ("b", "2")], &[("b", "2")]), expect(&[("b", "2"), ("a", "x")], &[]), "gone from the file");
    }

    #[test]
    fn a_deleted_row_does_not_come_back_unless_it_is_newer_and_a_renamed_one_keeps_its_place() {
        let base = [("a", "1"), ("b", "2")];
        assert_eq!(onto(&base, &[("b", "x")], &[("a", "1"), ("b", "2"), ("c", "3")]), expect(&[("b", "x"), ("c", "3")], &[]));
        assert_eq!(onto(&base, &[("b", "x")], &[("a", "9"), ("b", "2")]), expect(&[("a", "9"), ("b", "x")], &[]));
        assert_eq!(onto(&base, &[("new", "1"), ("b", "x")], &[("a", "1"), ("b", "2"), ("c", "3")]), expect(&[("new", "1"), ("b", "x"), ("c", "3")], &[]));
    }
}
