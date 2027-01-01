//! A cURL command pasted into the URL field of an open request: recognizing one, and the request it
//! turns that one into. Nothing is sent, run or read from disk here.

use crate::curl_command::import_curl;
use crate::request_model::RequestDoc;
use anyhow::Result;

pub struct CurlFill {
    pub request: RequestDoc,
    /// Options of the command that have no counterpart in a request, as written.
    pub ignored: Vec<String>,
}

impl CurlFill {
    /// Certificate checks go off with this command.
    pub fn turns_tls_off(&self) -> bool {
        !self.request.settings.verify_tls
    }

    pub fn message(&self) -> String {
        let mut said = vec!["Filled from cURL".to_string()];
        said.extend(self.turns_tls_off().then(|| "Certificate checks turned off by -k: anybody on the way could read this request".to_string()));
        said.extend((!self.ignored.is_empty()).then(|| format!("Ignored: {}", self.ignored.join(", "))));
        said.join(". ")
    }
}

/// `curl …` or `curl.exe …`, also after a copied `$ ` prompt.
pub fn is_curl_command(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_prefix('$').filter(|rest| rest.starts_with(char::is_whitespace)).unwrap_or(text).trim_start();
    text.split_once(char::is_whitespace).is_some_and(|(word, _)| word.eq_ignore_ascii_case("curl") || word.eq_ignore_ascii_case("curl.exe"))
}

/// `None` when `pasted` is no cURL command. What a command cannot say (notes, captures, assertions,
/// run rules, the other settings) stays as it is in `current`.
pub fn fill_from_curl(current: &RequestDoc, pasted: &str) -> Option<Result<CurlFill>> {
    is_curl_command(pasted).then(|| {
        let import = import_curl(pasted)?;
        let parsed = import.request;
        let mut request = current.clone();
        (request.method, request.url, request.params) = (parsed.method, parsed.url, parsed.params);
        // Filled in for another address.
        request.path_variables = parsed.path_variables;
        request = request.with_path_variables_of_url();
        (request.headers, request.body, request.auth) = (parsed.headers, parsed.body, parsed.auth);
        // Never left off from the request before: this may be another host.
        request.settings.verify_tls = parsed.settings.verify_tls;
        request.settings.follow_redirects |= import.follow_redirects;
        Ok(CurlFill { request, ignored: import.ignored })
    })
}
