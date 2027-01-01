//! The request side of a send record once hooks have changed it. What a hook set is made from secrets more often than
//! not and in ways no mask can know, so it is recorded by name only. Scheme and host stay real.

use crate::hook_engine_types::{HookBody, HookRequest};
use crate::hook_run_note::{pair_name, query_pairs};
use crate::request_model::HTTP_METHODS;
use crate::request_payload::RequestPayload;
use crate::secret_mask::SecretSet;
use crate::send_record::MaskedSendRecord;
use reqwest::Url;

pub(crate) const SET_BY_HOOK: &str = "<set by hook>";

/// `https://host:port` of a recorded URL.
fn recorded_origin(shown: &str) -> Option<&str> {
    let host = shown.find("://")? + 3;
    Some(&shown[..host + shown[host..].find(['/', '?', '#']).unwrap_or(shown.len() - host)])
}

/// `shown` is what the record says about `before`.
fn recorded_url(before: &str, after: &str, shown: &str, mask: &SecretSet) -> String {
    let (Ok(old), Ok(new)) = (Url::parse(before), Url::parse(after)) else { return SET_BY_HOOK.to_string() };
    let origin = recorded_origin(shown).filter(|_| old.origin() == new.origin()).map_or_else(|| mask.mask(&new.origin().ascii_serialization()), String::from);
    let path = match recorded_origin(shown).filter(|_| old.path() == new.path()) {
        Some(start) => shown[start.len()..].split(['?', '#']).next().unwrap_or_default().to_string(),
        None => format!("/{SET_BY_HOOK}"),
    };
    let (old, shown) = (query_pairs(before), query_pairs(shown));
    let pair = |pair: &str| {
        let at = old.iter().position(|known| *known == pair).filter(|_| old.len() == shown.len());
        at.map_or_else(|| format!("{}={SET_BY_HOOK}", mask.mask(pair_name(pair))), |at| shown[at].to_string())
    };
    let query: Vec<String> = query_pairs(after).into_iter().map(pair).collect();
    format!("{origin}{path}{}{}", if query.is_empty() { "" } else { "?" }, query.join("&"))
}

impl MaskedSendRecord {
    /// The record describes `before` and gets what the hooks made of it. `masked_body` is the body as recorded.
    pub(crate) fn describe_hooked(&mut self, before: &HookRequest, after: &HookRequest, masked_body: Option<RequestPayload>, mask: &SecretSet) -> Option<RequestPayload> {
        if before.method != after.method {
            self.method = if HTTP_METHODS.contains(&after.method.as_str()) { after.method.clone() } else { SET_BY_HOOK.into() };
        }
        if before.url != after.url {
            self.url = recorded_url(&before.url, &after.url, &self.url, mask);
            let host = |url: &str| Url::parse(url).ok().and_then(|url| url.host_str().map(String::from));
            if host(&before.url) != host(&after.url) {
                self.host = host(&after.url).map(|host| mask.mask(&host)).unwrap_or_default();
            }
        }
        if before.headers != after.headers {
            let shown = std::mem::take(&mut self.request_headers);
            // Row by row the same request, or it is not known which row is which.
            let same = shown.len() == before.headers.len();
            let row = |row: &(String, String)| {
                let known = before.headers.iter().position(|old| old == row).filter(|_| same).map(|at| shown[at].clone());
                known.unwrap_or_else(|| (mask.mask(&row.0), SET_BY_HOOK.into()))
            };
            self.request_headers = after.headers.iter().map(row).collect();
        }
        if before.body == after.body {
            return masked_body;
        }
        let body = (after.body != HookBody::Text(String::new())).then(|| RequestPayload::from(SET_BY_HOOK.as_bytes().to_vec()));
        self.request_body = body.as_ref().map(RequestPayload::shown_text);
        // Not the real size: it can tell how long a secret is.
        self.request_bytes = body.as_ref().map_or(0, RequestPayload::size);
        body
    }
}

#[cfg(test)]
mod tests {
    use super::recorded_url;
    use crate::secret_mask::SecretSet;

    #[test]
    fn a_recorded_url_keeps_what_the_hook_left_alone() {
        let mut mask = SecretSet::default();
        mask.add("token", "s3cret-value");
        let url = |after: &str| recorded_url("https://api.test/a?x=1&key=s3cret-value", after, "https://api.test/a?x=1&key={{token}}", &mask);
        assert_eq!(url("https://api.test/a?x=1&key=s3cret-value&sig=abc"), "https://api.test/a?x=1&key={{token}}&sig=<set by hook>");
        assert_eq!(url("https://api.test/a?key=eulav-terc3s"), "https://api.test/a?key=<set by hook>");
        assert_eq!(url("https://api.test/eulav-terc3s"), "https://api.test/<set by hook>");
        assert_eq!(url("http://other.test:81/a"), "http://other.test:81/a");
    }
}