//! "Copy as code": one request written in a shell or a programming language. It works from the
//! request with secrets as `{{name}}`; the real values never get here.

use crate::code_snippet_fetch::fetch;
use crate::code_snippet_go::net_http;
use crate::code_snippet_python::requests;
use crate::code_snippet_rust::reqwest_blocking;
use crate::code_snippet_shell::{curl_powershell, http_message};
use crate::curl_arguments::curl_arguments;
use crate::curl_command::bash_command;
use crate::http_request_sender::ResolvedRequest;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::request_payload::RequestPayload;
use crate::send_gateway::SendContext;
use crate::sent_echo::{MaskedRequest, masked_with_basic};
use crate::variable_substitution::{VarMap, unresolved};
use anyhow::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnippetLanguage {
    CurlBash,
    CurlPowerShell,
    Http,
    JavaScript,
    Python,
    Go,
    Rust,
}

impl SnippetLanguage {
    pub const ALL: [Self; 7] = [Self::CurlBash, Self::CurlPowerShell, Self::Http, Self::JavaScript, Self::Python, Self::Go, Self::Rust];

    pub fn label(self) -> &'static str {
        match self {
            Self::CurlBash => "cURL (bash)",
            Self::CurlPowerShell => "cURL (PowerShell)",
            Self::Http => "HTTP",
            Self::JavaScript => "JavaScript fetch",
            Self::Python => "Python requests",
            Self::Go => "Go net/http",
            Self::Rust => "Rust reqwest",
        }
    }
}

/// A request that holds no secret value.
pub struct SnippetRequest {
    pub(crate) request: ResolvedRequest,
    /// User name and password of Basic auth, `{{name}}` where secret.
    pub(crate) basic: Option<(String, String)>,
    pub(crate) from_command: Vec<String>,
}

impl SnippetRequest {
    /// Of the request as it is being edited; nothing is sent.
    pub fn new(ctx: &SendContext, collection: Option<&str>, path: Option<&ItemPath>, environment: Option<&str>, doc: &RequestDoc) -> Result<Self> {
        masked_with_basic(ctx, collection, path, environment, doc).map(|MaskedRequest { request, basic, from_command }| Self { request, basic, from_command })
    }

    /// Without the ones a snippet writes in its own way.
    pub(crate) fn headers(&self) -> impl Iterator<Item = (&str, &str)> {
        let multipart = matches!(self.request.body, Some(RequestPayload::Multipart { .. }));
        self.request
            .headers
            .iter()
            .filter(move |(name, _)| !(multipart && name.eq_ignore_ascii_case("content-type")) && !(self.basic.is_some() && name.eq_ignore_ascii_case("authorization")))
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// Names still to be filled in: secrets, and variables without a value.
    pub fn placeholders(&self) -> Vec<String> {
        let request = &self.request;
        let mut texts = vec![request.url.clone(), request.method.clone()];
        texts.extend(self.headers().map(|(name, value)| format!("{name}: {value}")));
        texts.extend(self.basic.iter().map(|(username, password)| format!("{username}:{password}")));
        texts.extend(request.body.as_ref().map(RequestPayload::shown_text));
        unresolved(&texts.join("\n"), &VarMap::new())
    }

    /// Fails when the language cannot say this request safely.
    pub fn code(&self, language: SnippetLanguage) -> Result<String> {
        let mut comments = Vec::new();
        let names = self.placeholders();
        if !names.is_empty() {
            let shown = |name: &String| format!("{{{{{name}}}}}{}", if self.from_command.contains(name) { " (from a command)" } else { "" });
            let names: Vec<String> = names.iter().map(shown).collect();
            comments.push(format!("Fill in before running: {}", names.join(", ")));
        }
        let curl = || curl_arguments(&self.request, self.basic.as_ref());
        let code = match language {
            SnippetLanguage::CurlBash | SnippetLanguage::CurlPowerShell => {
                let arguments = curl()?;
                if arguments.part_type_dropped {
                    comments.push("curl cannot safely be told the content type of a text part, so it is left out here".into());
                }
                if language == SnippetLanguage::CurlBash { bash_command(&arguments) } else { curl_powershell(&arguments) }
            }
            // No comment is possible in a message.
            SnippetLanguage::Http => return http_message(self),
            SnippetLanguage::JavaScript => fetch(self),
            SnippetLanguage::Python => requests(self),
            SnippetLanguage::Go => net_http(self),
            SnippetLanguage::Rust => reqwest_blocking(self),
        };
        let mark = match language {
            SnippetLanguage::JavaScript | SnippetLanguage::Go | SnippetLanguage::Rust => "//",
            _ => "#",
        };
        Ok(comments.iter().map(|text| comment(mark, text)).chain([code]).collect::<Vec<_>>().join("\n"))
    }
}

/// One line, whatever `text` holds.
fn comment(mark: &str, text: &str) -> String {
    format!("{mark} {}", text.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect::<String>())
}
