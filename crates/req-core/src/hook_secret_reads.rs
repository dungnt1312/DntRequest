//! Which secrets a script gets at without `vars.get`: `request` holds the values themselves, and an answer may repeat
//! them. Each getter notes the names in `HookTrace::read`. Rather one too many than one too few.

use crate::egress_guard::basic_pair;
use crate::hook_engine_types::{HookBody, HookRequest, HookSecrets};
use crate::hook_run_state::HookRun;
use crate::secret_mask::SecretSet;
use crate::url_query_codec::decode_component;
use std::collections::BTreeSet;
use std::sync::Arc;

type Names = BTreeSet<String>;

/// The names are looked up once, in the request as it came: a script can only put into it what it had already.
pub(crate) struct SecretReads {
    known: SecretSet,
    run: Arc<HookRun>,
    method: Names,
    url: Names,
    headers: Vec<(String, Names)>,
    body: Names,
    /// Secrets of the request that were found nowhere in it. They count with whatever is read.
    unlocated: Names,
}

fn names_in_header(known: &SecretSet, value: &str) -> Names {
    let mut names = known.names_in(value);
    names.extend(basic_pair(value).iter().flat_map(|pair| known.names_in(pair)));
    names
}

impl SecretReads {
    pub fn new(secrets: HookSecrets, request: &HookRequest, run: Arc<HookRun>) -> Self {
        let known = secrets.known;
        let mut url = known.names_in(&request.url);
        url.extend(decode_component(&request.url).iter().flat_map(|url| known.names_in(url)));
        let method = known.names_in(&request.method);
        let headers: Vec<(String, Names)> = request.headers.iter().map(|(name, value)| (name.clone(), names_in_header(&known, value))).collect();
        let body = if let HookBody::Text(text) = &request.body { known.names_in(text) } else { Names::new() };
        let is_located = |name: &String| [&method, &url, &body].into_iter().chain(headers.iter().map(|(_, names)| names)).any(|names| names.contains(name));
        let unlocated = secrets.carried.into_iter().filter(|name| !is_located(name)).collect();
        Self { known, run, method, url, headers, body, unlocated }
    }

    fn note<'a>(&'a self, names: impl IntoIterator<Item = &'a String>) {
        let names: Names = names.into_iter().chain(&self.unlocated).cloned().collect();
        let mut trace = self.run.trace();
        trace.secrets.extend(names.iter().cloned());
        trace.read.extend(names);
    }

    pub fn method(&self) {
        self.note(&self.method);
    }

    /// Also for one parameter: a secret with a `&` in it is spread over several.
    pub fn url(&self) {
        self.note(&self.url);
    }

    pub fn header(&self, name: &str) {
        self.note(self.headers.iter().filter(|(key, _)| key.eq_ignore_ascii_case(name)).flat_map(|(_, names)| names));
    }

    pub fn body(&self) {
        self.note(&self.body);
    }

    /// A part of an answer.
    pub fn answer(&self, text: &str) {
        self.note(&names_in_header(&self.known, text));
    }
}