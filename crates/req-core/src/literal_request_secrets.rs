//! Finds a secret that an agent wrote into a request instead of naming its variable: as it stands, or put
//! together from pieces the way `resolve_request` joins them.

use crate::environment_store::{Environment, VarMap};
use crate::request_model::{AuthConfig, RequestBody, RequestDoc};
use crate::secret_mask::SecretSet;
use crate::secret_mask_guesses::stays_in_url;
use crate::send_record_request::{enabled, templates, vars_without_secrets};
use crate::variable_substitution::tokens;
use std::collections::BTreeSet;
use std::ops::Range;

/// What an agent has to do with a request it sends.
#[derive(Clone, Copy, Default)]
pub(crate) struct Supplied<'a> {
    /// The request as it stands in the call; `None` = a saved one, of which the call only gave the path.
    pub inline: Option<&'a RequestDoc>,
    /// The base URL of a folder, which `Inherited::apply` puts in front of a URL.
    pub base_url: &'a str,
}

/// Name of a secret of `known` that an agent guessed in `doc`, which has everything it inherits. That is one the agent
/// wrote into the call, also when it only appears once visible variables are filled in, and a short one that forms where
/// several texts or values meet: the mask of an echo would tell that the guess was right. No guess is what stands as a
/// whole in a saved text or in the value of one variable, secret or not. The agent did not supply it with this call; when it
/// wrote it, that call was checked, and reading it shows the name of the secret as well. For a value that nobody knew before this
/// send see `refuse_late_guess`.
pub(crate) fn guessed_secret(doc: &RequestDoc, scope: &Environment, known: &SecretSet, supplied: Supplied) -> Option<String> {
    let (vars, bare) = (scope.vars(), vars_without_secrets(scope));
    let written = |text: &Pieces, keep: fn(char) -> bool| {
        let (filled, parts) = fill(text, &bare, &bare, keep);
        let values: Vec<_> = parts.into_iter().filter(|(_, from)| *from != Part::Text).map(|(part, _)| part).collect();
        known.find_guess_outside(&filled, &values).map(String::from)
    };
    let assembled = |text: &Pieces, keep: fn(char) -> bool| {
        let (filled, parts) = fill(text, &vars, &bare, keep);
        known.find_assembled(&filled, &parts.into_iter().map(|(part, _)| part).collect::<Vec<_>>()).map(String::from)
    };
    supplied.inline.and_then(|own| find_in(own, "", written)).or_else(|| find_in(doc, supplied.base_url, assembled))
}

fn find_in(doc: &RequestDoc, base_url: &str, find: impl Fn(&Pieces, fn(char) -> bool) -> Option<String>) -> Option<String> {
    let expected = doc.assertions.iter().filter(|a| a.enabled).map(|a| a.expected.as_str());
    let mut texts: Vec<Pieces> = templates(doc).into_iter().chain(expected).map(|text| vec![Piece::Kept(text)]).collect();
    texts.extend(joined_by_the_sender(doc, base_url));
    texts.iter().find_map(|text| find(text, |_| true)).or_else(|| find(&sent_url(doc, base_url), stays_in_url))
}

/// The secrets, by `Needle::value`, that stand in one saved text of `doc` or in one visible variable it uses. After
/// `guessed_secret` nothing of that is a guess.
pub(crate) fn secrets_in_saved_texts(doc: &RequestDoc, scope: &Environment, known: &SecretSet) -> BTreeSet<u64> {
    let (vars, bare) = (scope.vars(), vars_without_secrets(scope));
    let texts = templates(doc).into_iter().map(|text| fill(&vec![Piece::Kept(text)], &vars, &bare, |_| true));
    texts.flat_map(|(filled, parts)| {
        parts.into_iter().filter(|(_, from)| *from != Part::Secret).flat_map(|(part, _)| known.secrets_held_in(&filled[part]).into_keys().collect::<Vec<_>>()).collect::<Vec<_>>()
    }).collect()
}
/// Part of a text the sender puts together.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Kept(&'a str),
    /// Without white space around it once its variables are filled in.
    Trimmed(&'a str),
}

type Pieces<'a> = Vec<Piece<'a>>;

/// What `resolve_request` makes of several fields.
fn joined_by_the_sender<'a>(doc: &'a RequestDoc, base_url: &str) -> Vec<Pieces<'a>> {
    let mut texts = vec![sent_url(doc, base_url)];
    match &doc.auth {
        AuthConfig::Basic { username, password } => texts.push(vec![Piece::Kept(username), Piece::Kept(":"), Piece::Kept(password)]),
        AuthConfig::Bearer { token } => texts.push(vec![Piece::Kept("Bearer "), Piece::Trimmed(token)]),
        _ => {}
    }
    if let RequestBody::Form { fields } = &doc.body {
        texts.push(sent_rows(enabled(fields).map(|row| (row.key.as_str(), row.value.as_str())), ""));
    }
    texts
}

/// `before`: what stands in front of the first row.
fn sent_rows<'a>(rows: impl Iterator<Item = (&'a str, &'a str)>, before: &'a str) -> Pieces<'a> {
    rows.enumerate().flat_map(|(at, (key, value))| [Piece::Kept(if at == 0 { before } else { "&" }), Piece::Trimmed(key), Piece::Kept("="), Piece::Kept(value)]).collect()
}

fn sent_url<'a>(doc: &'a RequestDoc, base_url: &str) -> Pieces<'a> {
    let api_key = match &doc.auth {
        AuthConfig::ApiKey { key, value, in_query: true } => Some((key.as_str(), value.as_str())),
        _ => None,
    };
    let rows = enabled(&doc.params).map(|row| (row.key.as_str(), row.value.as_str())).chain(api_key);
    let mut address: Pieces = doc.url_with_path_values().into_iter().map(Piece::Kept).collect();
    // Two texts, though they look like one by now.
    if let Some(Piece::Kept(first)) = address.first().copied().filter(|_| !base_url.is_empty())
        && let Some(rest) = first.strip_prefix(base_url)
    {
        address.splice(..1, [Piece::Kept(&first[..base_url.len()]), Piece::Kept(rest)]);
    }
    [address, sent_rows(rows, if doc.url.contains('?') { "&" } else { "?" })].concat()
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Text,
    Visible,
    Secret,
}

/// `text` with its variables filled in and only the characters that `keep` lets through, and where each part of it comes
/// from. Text or a visible value that loses a character counts as two parts. `bare`: `vars_without_secrets`.
fn fill(text: &Pieces, vars: &VarMap, bare: &VarMap, keep: fn(char) -> bool) -> (String, Vec<(Range<usize>, Part)>) {
    let (mut filled, mut parts) = (String::new(), Vec::new());
    for piece in text {
        let (template, trims) = match piece {
            Piece::Kept(template) => (*template, false),
            Piece::Trimmed(template) => (*template, true),
        };
        let (mut part, mut inside, mut done) = (String::new(), Vec::new(), 0);
        let mut add = |text: &str, from: Part| {
            let mut start = part.len();
            for c in text.chars() {
                if keep(c) {
                    part.push(c);
                } else if from != Part::Secret {
                    inside.push((start..part.len(), from));
                    start = part.len();
                }
            }
            inside.push((start..part.len(), from));
        };
        for (token, name) in tokens(template) {
            add(&template[done..token.start], Part::Text);
            done = token.end;
            match vars.get(name) {
                Some(value) => add(value, if vars.get(name) == bare.get(name) { Part::Visible } else { Part::Secret }),
                None => add(&template[token], Part::Text),
            }
        }
        add(&template[done..], Part::Text);
        let shown = if trims { part.trim() } else { part.as_str() };
        let (cut, base) = (if trims { part.len() - part.trim_start().len() } else { 0 }, filled.len());
        let place = |at: usize| base + at.saturating_sub(cut).min(shown.len());
        parts.extend(inside.into_iter().map(|(range, from)| (place(range.start)..place(range.end), from)));
        filled.push_str(shown);
    }
    (filled, parts)
}