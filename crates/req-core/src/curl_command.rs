//! cURL in and out: a pasted command becomes a `RequestDoc`, a resolved request becomes a
//! one-line bash command.

use crate::code_snippet_text::bash;
use crate::curl_arguments::{CurlArguments, curl_arguments};
use crate::curl_command_flags::CurlArgs;
use crate::curl_command_tokenizer::tokenize;
use crate::http_request_sender::ResolvedRequest;
use crate::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use crate::url_query_codec::{decode_pairs, split_url_query};
use anyhow::{Result, anyhow, ensure};

const FORM_TYPE: &str = "application/x-www-form-urlencoded";

/// A command read into a request, and what of it the request cannot hold.
pub(crate) struct CurlImport {
    pub request: RequestDoc,
    /// Options that were left out, as written.
    pub ignored: Vec<String>,
    /// `-L` was given. Without it the request keeps the app's default, which also follows.
    pub follow_redirects: bool,
}

pub fn parse_curl(text: &str) -> Result<RequestDoc> {
    import_curl(text).map(|import| import.request)
}

/// The leading `curl` word is optional; without it the text must still look like a URL or flags.
pub(crate) fn import_curl(text: &str) -> Result<CurlImport> {
    let mut words = tokenize(text)?;
    // A shell prompt copied along.
    if words.first().is_some_and(|w| w == "$") {
        words.remove(0);
    }
    let has_curl = words.first().is_some_and(|w| w.eq_ignore_ascii_case("curl") || w.eq_ignore_ascii_case("curl.exe"));
    if has_curl {
        words.remove(0);
    }
    let args = CurlArgs::read(&words)?;
    let url = args
        .url_flag
        .as_ref()
        .or_else(|| args.positionals.iter().find(|w| w.contains("://")))
        .or_else(|| args.positionals.first().filter(|w| args.positionals.len() == 1 || w.contains(['.', ':', '/', '{'])))
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| anyhow!("no URL found in the cURL command"))?;
    let looks_like_url = !url.contains(char::is_whitespace) && (url.contains("://") || url.contains("localhost") || url.contains("{{") || url.contains('.'));
    ensure!(has_curl || (looks_like_url && args.positionals.len() <= 1), "this is not a cURL command");

    let (url, mut params) = split_url_query(url);
    let mut doc = RequestDoc { url, ..Default::default() };
    if let Some(user) = &args.user {
        let (username, password) = user.split_once(':').unwrap_or((user, ""));
        doc.auth = AuthConfig::Basic { username: username.into(), password: password.into() };
    }
    for line in &args.headers {
        add_header(&mut doc, line);
    }

    doc.settings.verify_tls = !args.insecure;

    let data = args.data.join("&");
    if !args.form.is_empty() {
        ensure!(args.data.is_empty() && args.json.is_none(), "-F cannot be combined with -d or --json");
        doc.body = RequestBody::Multipart { parts: args.form };
    } else if let Some(json) = &args.json {
        for name in ["Content-Type", "Accept"] {
            if header_value(&doc, name).is_none() {
                doc.headers.push(KeyValue::new(name, "application/json"));
            }
        }
        doc.body = RequestBody::Raw { content_type: header_value(&doc, "Content-Type").unwrap_or_default(), text: json.clone() };
    } else if !args.data.is_empty() {
        if args.get {
            let added = decode_pairs(&data).ok_or_else(|| anyhow!("couldn't decode the -G data"))?;
            params.extend(added);
        } else {
            let content_type = header_value(&doc, "Content-Type").unwrap_or_else(|| FORM_TYPE.into());
            // Every value came with its name and unencoded, so the form table can show it.
            let is_form = content_type.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case(FORM_TYPE));
            doc.body = match args.plain_fields {
                fields if is_form && fields.len() == args.data.len() => RequestBody::Form { fields },
                _ => RequestBody::Raw { content_type, text: data },
            };
        }
    }
    doc.params = params;
    doc.method = match args.method {
        Some(method) => method.to_ascii_uppercase(),
        None if args.head => "HEAD".into(),
        None if doc.body != RequestBody::None => "POST".into(),
        None => "GET".into(),
    };
    Ok(CurlImport { request: doc, ignored: args.ignored, follow_redirects: args.follow_redirects })
}

/// `Name: value`; `Name;` sends an empty header; `Name:` (curl's "remove") is dropped.
fn add_header(doc: &mut RequestDoc, line: &str) {
    let (name, value) = match line.split_once(':') {
        Some((name, value)) if !value.trim().is_empty() => (name.trim(), value.trim()),
        Some(_) => return,
        None => match line.trim().strip_suffix(';') {
            Some(name) => (name, ""),
            None => return,
        },
    };
    if name.eq_ignore_ascii_case("authorization")
        && let Some((scheme, token)) = value.split_once(' ')
        && scheme.eq_ignore_ascii_case("bearer")
    {
        doc.auth = AuthConfig::Bearer { token: token.trim().into() };
        return;
    }
    doc.headers.push(KeyValue::new(name, value));
}

fn header_value(doc: &RequestDoc, name: &str) -> Option<String> {
    doc.headers.iter().find(|h| h.key.eq_ignore_ascii_case(name)).map(|h| h.value.clone())
}

/// `flag value` pairs quoted for bash, on one line.
pub(crate) fn bash_command(arguments: &CurlArguments) -> String {
    let mut out = "curl".to_string();
    for (flag, value) in &arguments.list {
        let value = value.as_ref().map(|value| {
            let plain = *flag == "-X" && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if plain { value.clone() } else { bash(value) }
        });
        for word in [Some(flag.to_string()).filter(|flag| !flag.is_empty()), value].into_iter().flatten() {
            out.push(' ');
            out.push_str(&word);
        }
    }
    out
}

/// Fails for a request that no cURL command can carry safely.
pub fn to_curl(req: &ResolvedRequest) -> Result<String> {
    Ok(bash_command(&curl_arguments(req, None)?))
}
