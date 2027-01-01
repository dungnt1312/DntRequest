//! Parts of a request in words: rows of a table, auth, captures and assertions. A credential that is
//! written out in a header or an auth field is no known secret, so it is not shown at all: only its
//! `{{names}}` are.

use crate::action_summary::{SummaryWriter, name_list};
use crate::request_assertions::{Assertion, AssertionSubject};
use crate::request_captures::{Capture, CaptureScope, CaptureSource};
use crate::request_model::{AuthConfig, KeyValue};
use crate::response_credential_headers::{REDACTED, is_hidden_header};
use crate::text_diff::DiffKind;
use crate::variable_substitution::tokens;

/// Text around `{{names}}` that says how to log in and nothing more.
const SCHEMES: [&str; 5] = ["bearer", "basic", "token", "apikey", "digest"];

/// `Bearer {{token}}` as it is; `Bearer abc123` without the value.
pub(crate) fn credential(text: &str) -> String {
    let (mut out, mut done) = (String::new(), 0);
    let literal = |text: &str, out: &mut String| {
        let word = text.trim();
        let harmless = word.is_empty() || SCHEMES.contains(&word.to_ascii_lowercase().as_str());
        match text.trim_start().split_once(' ').filter(|(scheme, _)| !harmless && SCHEMES.contains(&scheme.to_ascii_lowercase().as_str())) {
            Some((scheme, _)) => out.push_str(&format!("{scheme} {REDACTED}")),
            None => out.push_str(if harmless { text } else { REDACTED }),
        }
    };
    for (range, _) in tokens(text) {
        literal(&text[done..range.start], &mut out);
        out.push_str(&text[range.clone()]);
        done = range.end;
    }
    literal(&text[done..], &mut out);
    if out.is_empty() { "(empty)".into() } else { out }
}

/// `https://user:password@host` without the password.
pub(crate) fn without_password(url: &str) -> String {
    let start = url.find("://").map_or(0, |at| at + 3);
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |at| start + at);
    match url[start..end].rsplit_once('@').and_then(|(login, host)| Some((login.split_once(':')?, host))) {
        Some(((user, password), host)) => format!("{}{user}:{}@{host}{}", &url[..start], credential(password), &url[end..]),
        None => url.to_string(),
    }
}

fn row_text(row: &KeyValue) -> String {
    let name = row.key.trim();
    let hidden = is_hidden_header(name) || name.eq_ignore_ascii_case("cookie");
    let value = if hidden { credential(&row.value) } else { row.value.clone() };
    format!("{name}: {value}{}", if row.enabled { "" } else { " (off)" })
}

/// Those of `rows` without an equal one in `others`; repeated rows count.
fn only_in<'a, T: PartialEq>(rows: &'a [T], others: &[T]) -> Vec<&'a T> {
    let mut left: Vec<&T> = others.iter().collect();
    rows.iter()
        .filter(|row| match left.iter().position(|other| other == row) {
            Some(at) => {
                left.remove(at);
                false
            }
            None => true,
        })
        .collect()
}

/// "added X-One · changed Accept · removed X-Old"; the values stand in the details.
pub(crate) fn rows(w: &mut SummaryWriter, label: &'static str, before: &[KeyValue], after: &[KeyValue]) {
    let (removed, added) = (only_in(before, after), only_in(after, before));
    if removed.is_empty() && added.is_empty() {
        if before != after {
            w.say(label, "another order");
        }
        return;
    }
    let has = |rows: &[&KeyValue], row: &KeyValue| rows.iter().any(|other| other.key.trim().eq_ignore_ascii_case(row.key.trim()));
    let part = |word: &str, rows: Vec<&&KeyValue>| (!rows.is_empty()).then(|| format!("{word} {}", name_list(rows.iter().map(|row| if row.key.trim().is_empty() { "(no name)" } else { row.key.as_str() }))));
    let parts = [
        part("added", added.iter().filter(|row| !has(&removed, row)).collect()),
        part("changed", added.iter().filter(|row| has(&removed, row)).collect()),
        part("removed", removed.iter().filter(|row| !has(&added, row)).collect()),
    ];
    w.say(label, parts.into_iter().flatten().collect::<Vec<_>>().join(" · "));
    let texts: Vec<_> = removed.iter().map(|row| (DiffKind::Removed, row_text(row))).chain(added.iter().map(|row| (DiffKind::Added, row_text(row)))).collect();
    w.detail(label, texts.iter().map(|(kind, text)| (*kind, text.as_str())));
}

pub(crate) fn auth_text(auth: &AuthConfig) -> String {
    match auth {
        AuthConfig::None => "none".into(),
        AuthConfig::Inherit => "from the folder".into(),
        AuthConfig::Bearer { token } => format!("Bearer {}", credential(token)),
        AuthConfig::Basic { username, password } => format!("Basic, user {username}, password {}", credential(password)),
        AuthConfig::ApiKey { key, value, in_query } => format!("API key {key} = {} in the {}", credential(value), if *in_query { "query" } else { "headers" }),
        AuthConfig::Oauth2 => "OAuth 2 token of the environment".into(),
    }
}

/// "body $.token, kept as {{token}} (secret of the environment)"
pub(crate) fn capture_text(capture: &Capture) -> String {
    let from = match capture.from {
        CaptureSource::Body if capture.path.trim().is_empty() => "whole body".to_string(),
        CaptureSource::Body => format!("body {}", capture.path.trim()),
        CaptureSource::Header => format!("header {}", capture.path.trim()),
        CaptureSource::Cookie => format!("cookie {}", capture.path.trim()),
        CaptureSource::Status => "status".to_string(),
    };
    let regex = if capture.regex.is_empty() { String::new() } else { format!(" by regex {}", capture.regex) };
    let scope = if capture.scope == CaptureScope::Run { "for one run" } else { "secret of the environment" };
    format!("{from}{regex}, kept as {{{{{}}}}} ({scope}){}", capture.into.trim(), if capture.enabled { "" } else { " (off)" })
}

fn assertion_text(assertion: &Assertion) -> String {
    let subject = match assertion.subject {
        AssertionSubject::Status => "status",
        AssertionSubject::Header => "header",
        AssertionSubject::Body => "body",
        AssertionSubject::Time => "time",
        AssertionSubject::Size => "size",
    };
    let words = [subject, assertion.path.trim(), assertion.operator.label(), assertion.expected.trim()];
    words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

/// `would_replace`: the secret exists already.
pub(crate) fn captures(w: &mut SummaryWriter, before: &[Capture], after: &[Capture], would_replace: impl Fn(&str) -> bool) {
    const SHOWN: usize = 4;
    let (removed, added) = (only_in(before, after), only_in(after, before));
    let replaced: Vec<&str> = added.iter().filter(|c| c.is_active() && c.scope == CaptureScope::Environment && would_replace(c.into.trim())).map(|c| c.into.trim()).collect();
    if !replaced.is_empty() {
        w.warn("Capture", format!("replaces the existing secret {} with what the server answers", name_list(replaced)));
    }
    for (word, list) in [("added", &added), ("removed", &removed)] {
        list.iter().take(SHOWN).for_each(|capture| w.say("Capture", format!("{word}: {}", capture_text(capture))));
        if list.len() > SHOWN {
            w.say("Capture", format!("{word}: {} more, into {}", list.len() - SHOWN, name_list(list.iter().skip(SHOWN).map(|c| c.into.as_str()))));
        }
    }
    if !(removed.is_empty() && added.is_empty()) {
        let texts: Vec<_> = removed.iter().map(|c| (DiffKind::Removed, capture_text(c))).chain(added.iter().map(|c| (DiffKind::Added, capture_text(c)))).collect();
        w.detail("Captures", texts.iter().map(|(kind, text)| (*kind, text.as_str())));
    }
}

pub(crate) fn assertions(w: &mut SummaryWriter, before: &[Assertion], after: &[Assertion]) {
    let (removed, added) = (only_in(before, after), only_in(after, before));
    let said: Vec<String> = [(added.len(), "added"), (removed.len(), "removed")].into_iter().filter(|(count, _)| *count > 0).map(|(count, word)| format!("{count} {word}")).collect();
    if said.is_empty() {
        return;
    }
    w.say("Assertions", said.join(", "));
    let texts: Vec<_> = removed.iter().map(|a| (DiffKind::Removed, assertion_text(a))).chain(added.iter().map(|a| (DiffKind::Added, assertion_text(a)))).collect();
    w.detail("Assertions", texts.iter().map(|(kind, text)| (*kind, text.as_str())));
}

#[cfg(test)]
mod tests {
    use super::{credential, without_password};

    #[test]
    fn a_written_out_credential_is_not_shown() {
        let cases = [("Bearer {{token}}", "Bearer {{token}}"), ("Bearer abc123", "Bearer <redacted>"), ("abc123", "<redacted>"), ("{{a}}-xyz", "{{a}}<redacted>"), ("sid=1; {{x}}", "<redacted>{{x}}"), ("", "(empty)")];
        for (value, wanted) in cases {
            assert_eq!(credential(value), wanted, "{value}");
        }
        assert_eq!(without_password("https://me:pw1@api.test/x"), "https://me:<redacted>@api.test/x");
        assert_eq!(without_password("https://{{user}}:{{pw}}@api.test?a=b:c@d"), "https://{{user}}:{{pw}}@api.test?a=b:c@d");
        assert_eq!(without_password("https://api.test/a:b@c"), "https://api.test/a:b@c");
    }
}
