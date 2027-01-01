//! The environments a panel remembers, by collection. Compared like the agents' side does (`name_match`): a collection
//! whose folder was renamed only in letter case, by git or the Explorer, is the same one.

use crate::name_match::same_name;
use std::collections::BTreeMap;

/// The choice for `collection`, "" for "No environment". The exact spelling comes first: an older version could
/// keep several.
pub fn choice_for<'a>(choices: &'a BTreeMap<String, String>, collection: &str) -> Option<&'a String> {
    choices.get(collection).or_else(|| choices.iter().find(|(known, _)| same_name(known, collection)).map(|(_, choice)| choice))
}

/// Replaces every spelling.
pub fn remember_choice(choices: &mut BTreeMap<String, String>, collection: &str, choice: String) {
    choices.retain(|known, _| !same_name(known, collection));
    choices.insert(collection.to_string(), choice);
}

/// The collection `from` is called `to` from now on.
pub fn rename_choice(choices: &mut BTreeMap<String, String>, from: &str, to: &str) {
    if let Some(choice) = choice_for(choices, from).cloned() {
        choices.retain(|known, _| !same_name(known, from));
        remember_choice(choices, to, choice);
    }
}