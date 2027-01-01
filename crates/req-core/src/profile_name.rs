//! Names of profiles. A name is text a person typed, or somebody wrote into the list: it is cleaned before it is kept, and it
//! is never a path. Folders and server names are made from the slug.

use crate::shown_text::one_line;
use anyhow::{Result, ensure};

pub const MAX_NAME_CHARS: usize = 40;
pub const DEFAULT_NAME: &str = "Default";
pub const CUSTOM_FOLDER_NAME: &str = "Custom folder";
const MAX_SLUG: usize = 24;

/// One line without control, direction or invisible characters.
pub fn clean_name(typed: &str) -> Result<String> {
    let name = one_line(typed, usize::MAX);
    ensure!(!name.is_empty(), "A profile needs a name.");
    ensure!(name.chars().count() <= MAX_NAME_CHARS, "A name has at most {MAX_NAME_CHARS} characters.");
    Ok(name)
}

pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What the app calls something of its own.
pub fn is_reserved(name: &str) -> bool {
    same_name(name, DEFAULT_NAME) || same_name(name, CUSTOM_FOLDER_NAME)
}

/// Lower-case letters, digits and single `-` between them; no name Windows gives a meaning to.
pub fn slug_of(name: &str) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_ascii_lowercase).collect();
    let slug: String = words.join("-").chars().take(MAX_SLUG).collect();
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "profile".into()
    } else if is_device(slug) {
        format!("profile-{slug}")
    } else {
        slug.into()
    }
}

/// The slug, or it with the first number no other profile has.
pub fn free_slug(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let slug = slug_of(name);
    std::iter::once(slug.clone()).chain((2..).map(|n| format!("{slug}-{n}"))).find(|slug| !taken(slug)).expect("numbers do not end")
}

pub fn is_slug(text: &str) -> bool {
    let plain = text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    plain && (1..=MAX_SLUG + 4).contains(&text.len()) && !text.starts_with('-') && !text.ends_with('-') && !is_device(text)
}

fn is_device(name: &str) -> bool {
    let numbered = |start: &str| name.strip_prefix(start).is_some_and(|rest| rest.len() == 1 && rest.chars().all(|c| c.is_ascii_digit()));
    matches!(name, "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}
