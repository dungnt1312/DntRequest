//! Whether a captured value is no secret, because agents can read it already. Kept as one it would hide ordinary text
//! everywhere: the host of the API, say, in every address. Nor is one that is too short to be found in a text, such as the
//! id 42: nothing could hide it.

use crate::captured_values::CapturedField;
use crate::collection_variable_write::ensure_protectable;
use crate::request_captures::{Capture, CaptureScope, CaptureSource};
use crate::response_credential_headers::is_hidden_header;
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_record_request::resolve_with_names;
use anyhow::{Result, ensure};
use reqwest::Url;

/// What became of such a value, for whoever sent the request.
const KEPT_VISIBLE: &str = "not kept as a secret but as a visible variable: the value already stands in the address of the request or in a visible variable";
const TOO_SHORT_TO_HIDE: &str = "kept as a visible variable, not as a secret: the value is too short to hide";

/// The texts agents read, as far as a value is compared with them.
pub(crate) struct ReadableTexts<'a> {
    job: &'a Job<'a>,
    /// The URL of the request, with `{{name}}` for secrets, its origin and its host.
    address: Vec<String>,
}

/// Agents never see what is in it.
fn is_credential(capture: &Capture) -> bool {
    capture.from == CaptureSource::Cookie || (capture.from == CaptureSource::Header && is_hidden_header(capture.path.trim()))
}

fn is_too_short(value: &str) -> bool {
    ensure_protectable("", value).is_err()
}

/// Whether `value` stands in `text` as a whole word, so that a short code is not found in a longer number.
fn stands_in(text: &str, value: &str) -> bool {
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    text.match_indices(value).any(|(at, _)| edge(text[..at].chars().next_back()) && edge(text[at + value.len()..].chars().next()))
}

impl<'a> ReadableTexts<'a> {
    pub fn of(job: &'a Job) -> Self {
        let url = resolve_with_names(job.doc, job.scope, None).ok().and_then(|shown| Url::parse(&shown.url).ok());
        let address = url.iter().flat_map(|url| {
            let host = url.host_str().unwrap_or_default();
            let origin = url.origin().ascii_serialization();
            let host_and_port = origin.split_once("://").map(|(_, rest)| rest.to_string()).unwrap_or_default();
            [host.to_string(), host_and_port, format!("{origin}{}", url.path()), origin, url.to_string()]
        });
        Self { job, address: address.collect() }
    }

    fn is_in_address(&self, value: &str) -> bool {
        self.address.iter().any(|text| text == value)
    }

    /// Of a field that was captured before and may hold a secret: only the address counts, which no agent can fill with guesses.
    pub fn show_again(&self, value: &str) -> Option<&'static str> {
        (self.is_in_address(value) || is_too_short(value)).then_some(KEPT_VISIBLE)
    }

    /// Why the value of a capture of the request itself is kept visible; `None` = it is a secret. Fails for one that has to
    /// be hidden and is too short for it.
    pub fn why_visible(&self, capture: &Capture, address: &str, value: &str, mask: &SecretSet) -> Result<Option<&'static str>> {
        if self.show(capture, address, value, mask) {
            return Ok(Some(KEPT_VISIBLE));
        }
        if !is_too_short(value) {
            return Ok(None);
        }
        let name = capture.into.trim();
        // A longer value that the same run took before is no secret of the user.
        let of_the_run = capture.scope == CaptureScope::Run && self.job.ctx.run.as_ref().is_some_and(|run| run.variables().contains_key(name));
        ensure!(!is_credential(capture) && (of_the_run || !self.is_secret(name)), "the value for \"{name}\" is too short to keep as a secret");
        Ok(Some(TOO_SHORT_TO_HIDE))
    }

    fn is_secret(&self, name: &str) -> bool {
        self.job.scope.variables.iter().any(|var| var.secret && var.key.trim() == name)
    }

    /// An agent can write a visible variable full of guesses, so one counts only where the agent
    /// could read the value without this capture as well: not when anything makes the app hide it already (`mask`, the
    /// variable, the field at `address`, a cookie or a credential header).
    fn show(&self, capture: &Capture, address: &str, value: &str, mask: &SecretSet) -> bool {
        if is_credential(capture) || self.is_secret(capture.into.trim()) {
            return false;
        }
        let same_field = |field: &CapturedField| field.address == address && (field.capture.from, &field.capture.path, &field.capture.regex) == (capture.from, &capture.path, &capture.regex);
        // Names with `$` are made anew for every send.
        let visible = || self.job.scope.variables.iter().filter(|var| !var.secret && var.enabled && !var.key.trim().starts_with('$'));
        self.is_in_address(value) || (mask.find(value).is_none() && !self.job.target.captured_fields.iter().any(same_field) && visible().any(|var| stands_in(&var.value, value)))
    }
}

#[cfg(test)]
mod tests {
    use super::stands_in;

    #[test]
    fn a_value_stands_in_a_text_as_a_whole_word() {
        assert!(stands_in("https://api.test:8443", "api.test") && stands_in("api.test", "api.test") && stands_in("12 1234", "1234"));
        assert!(!stands_in("https://api.test:12345", "1234") && !stands_in("xapi.test", "api.test") && !stands_in("", "api.test"));
    }
}