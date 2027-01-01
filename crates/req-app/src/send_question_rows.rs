//! What the question prompt says, as plain text: where the request really goes, which secrets it
//! carries, who asks. Names and paths may come from an agent, so they are kept on one line.

use crate::allow_host_question::allow_host_text;
use crate::send_question_queue::Question;
use crate::send_question_run_rows::{listed, run_text};
use req_core::action_summary::{ActionSummary, one_line};
use req_core::caller_policy::{Caller, mcp_agent_text};
use req_core::send_gateway::{QuestionPurpose, SendQuestion};

const MAX_CHARS: usize = 400;
const MAX_ACTION_CHARS: usize = 160;
pub(crate) const MAX_METHOD_CHARS: usize = 40;
pub(crate) const HIDDEN_FILE_WARNING: &str = "Warning: hidden files (.env, .npmrc, …) often hold passwords, and this one is not checked for them.";

pub(crate) struct QuestionText {
    pub title: String,
    pub lead: String,
    pub rows: Vec<(&'static str, String)>,
    /// What an agent's action changes, drawn below the rows.
    pub summary: Option<ActionSummary>,
    pub note: Option<&'static str>,
    pub icon: &'static str,
}

pub(crate) fn caller_label(caller: Caller) -> &'static str {
    match caller {
        Caller::User => "You",
        Caller::Chat => "AI chat",
        Caller::Mcp => "MCP agent",
        Caller::Schedule => "Schedule",
    }
}

/// `caller_label` with the name an MCP agent gives itself.
pub(crate) fn asker(caller: Caller, client: Option<&str>) -> String {
    if caller == Caller::Mcp { mcp_agent_text(client) } else { caller_label(caller).to_string() }
}

pub(crate) fn names(list: &[String]) -> String {
    if list.is_empty() { "none".into() } else { list.join(", ") }
}

/// Scripts can do more than the rows above can tell.
pub(crate) fn hook_rows(hooks: &[String]) -> Vec<(&'static str, String)> {
    if hooks.is_empty() {
        return Vec::new();
    }
    vec![("Runs", hooks.join(", ")), ("", "Hooks can change headers and the body and read variables, secrets included.".into())]
}

fn size(bytes: usize) -> String {
    match bytes {
        0 => "none".into(),
        1..1024 => format!("{bytes} bytes"),
        _ => format!("{:.1} KB", bytes as f64 / 1024.),
    }
}

/// "Runs every 5 min as Schedule with environment dev"
pub(crate) fn schedule_text(every_minutes: u32, environment: Option<&str>) -> String {
    match environment {
        Some(name) => format!("Runs every {every_minutes} min as Schedule with environment {name}"),
        None => format!("Runs every {every_minutes} min as Schedule without an environment"),
    }
}

/// Where the question is about, first in every prompt: the same names may exist in another project.
pub(crate) fn place_rows(q: &SendQuestion) -> Vec<(&'static str, String)> {
    vec![("Project", q.project.name.clone()), ("Collection", q.collection.clone().unwrap_or_else(|| "none".into())), ("Environment", q.environment_text())]
}

fn send_text(q: &SendQuestion) -> QuestionText {
    let who = asker(q.caller, q.client.as_deref());
    let mut rows = place_rows(q);
    if let QuestionPurpose::ReplaceSecret { name } = &q.purpose {
        rows.extend([("Caller", who.to_string()), ("Variable", name.clone())]);
        let lead = format!("{who} wants to overwrite the secret variable {name}. The old value cannot be brought back.");
        return QuestionText { title: "Replace this secret?".into(), lead, rows, summary: None, note: None, icon: "check" };
    }
    if let QuestionPurpose::ReplaceSecrets { names } = &q.purpose {
        rows.push(("Caller", who.to_string()));
        listed(&mut rows, "Variables", names.clone());
        let lead = format!("{who} wants to overwrite {} secret variables. The old values cannot be brought back.", names.len());
        return QuestionText { title: "Replace these secrets?".into(), lead, rows, summary: None, note: None, icon: "check" };
    }
    if let QuestionPurpose::Run { requests, iterations, every_minutes, replaces } = &q.purpose {
        return run_text(q, requests, *iterations, *every_minutes, replaces);
    }
    let d = &q.details;
    rows.extend([
        ("Goes to", d.destination.clone()),
        ("Method", one_line(&q.method, MAX_METHOD_CHARS)),
        ("Path", d.path.clone()),
        ("Secrets sent", names(&d.secrets)),
        ("Cookies sent", if d.cookies.is_empty() { "none".into() } else { d.cookies.join("; ") }),
        ("Headers", names(&d.header_names)),
        ("Body", if d.body_is_estimate { format!("about {}, the value of a command is not known yet", size(d.body_bytes)) } else { size(d.body_bytes) }),
    ]);
    if !d.files.is_empty() {
        rows.push(("Files sent", names(&d.files)));
    }
    rows.extend(d.proxy.clone().map(|proxy| ("Through proxy", proxy)));
    rows.extend(d.client_certificate.clone().map(|host| ("Certificate", format!("your client certificate for {host}"))));
    if d.tls_unverified {
        rows.push(("TLS", "the server's certificate is not verified".into()));
    }
    rows.extend((!d.captures.is_empty()).then(|| ("Keeps", d.captures.join("; "))));
    rows.extend(hook_rows(&d.hooks));
    rows.push(("Caller", who.to_string()));
    rows.extend(d.sent_by.clone().map(|hook| ("Sent by", format!("the hook {hook}"))));
    let (title, lead) = match &q.purpose {
        QuestionPurpose::Schedule { every_minutes } => {
            rows.push(("Interval", format!("every {every_minutes} min")));
            ("Approve this schedule?", format!("{}, while the app is open. Any change to it pauses it until you approve again.", schedule_text(*every_minutes, q.environment.as_deref())))
        }
        _ if q.caller == Caller::User && !d.hidden_files.is_empty() => ("Send this hidden file?", "A hidden file only leaves after your yes.".to_string()),
        _ if q.caller == Caller::User => ("Send this request?", "This environment asks before you send.".to_string()),
        _ if d.sent_by.is_some() => ("Send this request?", format!("A hook of the request {who} is sending wants to send another one.")),
        _ => ("Send this request?", format!("{who} wants to send a request.")),
    };
    rows.extend((!d.hidden_files.is_empty()).then(|| ("Hidden files", names(&d.hidden_files))));
    let note = if d.hidden_files.is_empty() { d.host_is_secret.then_some("The host itself is a secret, so its name is shown instead.") } else { Some(HIDDEN_FILE_WARNING) };
    QuestionText { title: title.into(), lead, rows, summary: None, note, icon: "send" }
}

pub(crate) fn question_text(question: &Question) -> QuestionText {
    let mut text = match question {
        Question::Send(q) => send_text(q),
        Question::Host(host) => allow_host_text(host),
        Question::Action(q) => {
            let who = asker(q.caller, q.client.as_deref());
            let mut summary = q.summary.clone();
            // Risks first, then where it goes: nothing an agent makes long stands in front of them.
            summary.lines.sort_by_key(|line| (!line.risk, line.label != "Goes to", line.label != "Environment"));
            let mut rows: Vec<_> = q.project.iter().map(|project| ("Project", project.name.clone())).collect();
            rows.extend([("Caller", who.to_string()), ("Action", one_line(&q.action, MAX_ACTION_CHARS))]);
            QuestionText { title: "Allow this action?".into(), lead: format!("{who} wants to do this:"), rows, summary: Some(summary), note: None, icon: "check" }
        }
    };
    let one_line = |text: &str| one_line(text, MAX_CHARS);
    text.title = one_line(&text.title);
    text.lead = one_line(&text.lead);
    text.rows.iter_mut().for_each(|(_, value)| *value = one_line(value));
    text
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::{HIDDEN_FILE_WARNING, QuestionText, question_text};
    use crate::send_question_queue::Question;
    use req_core::action_summary::ActionSummary;
    use req_core::caller_policy::Caller;
    use req_core::mcp_action_question::ActionQuestion;
    use req_core::project_ref::ProjectRef;
    use req_core::send_gateway::{QuestionPurpose, SendQuestion};
    use req_core::send_question_details::SendDetails;

    fn work() -> ProjectRef {
        ProjectRef { name: "work".into(), root: "C:/work".into() }
    }

    fn question(purpose: QuestionPurpose) -> SendQuestion {
        SendQuestion {
            caller: Caller::Mcp,
            client: None,
            project: work(),
            method: "POST".into(),
            url: "{{base_url}}/login".into(),
            collection: Some("shop".into()),
            environment: Some("dev".into()),
            environment_remark: None,
            item_path: None,
            details: SendDetails {
                destination: "https://api.example.com:443".into(),
                host_is_secret: false,
                path: "/login?key={{token}}".into(),
                secrets: vec!["token".into()],
                header_names: vec!["Accept".into()],
                body_bytes: 2048,
                ..Default::default()
            },
            purpose,
            fingerprint: String::new(),
        }
    }

    fn value<'a>(text: &'a QuestionText, label: &str) -> &'a str {
        &text.rows.iter().find(|(l, _)| *l == label).unwrap_or_else(|| panic!("no row {label}")).1
    }

    #[test]
    fn a_send_shows_destination_secrets_and_who_asks() {
        let text = question_text(&Question::Send(question(QuestionPurpose::Send)));
        let shown = ["Goes to", "Method", "Path", "Secrets sent", "Headers", "Body", "Caller", "Collection", "Environment"].map(|label| value(&text, label));
        assert_eq!(shown, ["https://api.example.com:443", "POST", "/login?key={{token}}", "token", "Accept", "2.0 KB", "MCP agent", "shop", "dev"]);
        assert!(text.note.is_none());
        assert!(["Files sent", "Through proxy", "TLS"].iter().all(|label| text.rows.iter().all(|(l, _)| l != label)), "only when there is something to say");
    }

    #[test]
    fn every_question_starts_with_its_place() {
        let first = |question: Question| question_text(&question).rows.into_iter().take(3).collect::<Vec<_>>();
        let place = |environment: &str| [("Project", "work".to_string()), ("Collection", "shop".into()), ("Environment", environment.into())];
        for purpose in [QuestionPurpose::Send, QuestionPurpose::Schedule { every_minutes: 5 }, QuestionPurpose::ReplaceSecret { name: "token".into() }] {
            assert_eq!(first(Question::Send(question(purpose))), place("dev"));
        }
        let other = SendQuestion { environment: Some("production".into()), environment_remark: Some("the panel uses dev".into()), ..question(QuestionPurpose::Send) };
        assert_eq!(first(Question::Send(other)), place("production (the panel uses dev)"));
        assert_eq!(first(Question::Send(SendQuestion { environment: None, ..question(QuestionPurpose::Send) })), place("no environment"));
        let action = ActionQuestion { caller: Caller::Mcp, client: None, project: Some(work()), action: "Delete a".into(), deletes: false, session_group: None, summary: Default::default() };
        assert_eq!(first(Question::Action(action.clone()))[0], ("Project", "work".to_string()));
        assert_eq!(first(Question::Action(ActionQuestion { project: None, ..action }))[0].0, "Caller", "a tool of an external server is about no project");
    }

    #[test]
    fn an_mcp_agent_is_shown_with_the_name_it_gives_itself() {
        let named = SendQuestion { client: Some("Claude Code 2.1".into()), ..question(QuestionPurpose::Send) };
        let text = question_text(&Question::Send(named.clone()));
        assert_eq!((value(&text, "Caller"), text.lead.as_str()), ("MCP agent (says: Claude Code 2.1)", "MCP agent (says: Claude Code 2.1) wants to send a request."));
        let run = SendQuestion { purpose: QuestionPurpose::Run { requests: Vec::new(), iterations: 1, every_minutes: None, replaces: Vec::new() }, ..named };
        assert_eq!(value(&question_text(&Question::Send(run)), "Caller"), "MCP agent (says: Claude Code 2.1)");
        let action = ActionQuestion { caller: Caller::Mcp, client: Some("Cursor".into()), project: Some(work()), action: "Delete a".into(), deletes: false, session_group: None, summary: Default::default() };
        assert_eq!(value(&question_text(&Question::Action(action)), "Caller"), "MCP agent (says: Cursor)");
    }

    #[test]
    fn hooks_are_named_with_what_they_can_do() {
        let mut q = question(QuestionPurpose::Send);
        q.details.hooks = vec!["collection before".into(), "request after".into()];
        let single = question_text(&Question::Send(q.clone()));
        q.purpose = QuestionPurpose::Run { requests: Vec::new(), iterations: 1, every_minutes: None, replaces: Vec::new() };
        for text in [single, question_text(&Question::Send(q))] {
            assert_eq!(value(&text, "Runs"), "collection before, request after");
            assert!(value(&text, "").contains("secrets included"));
        }
    }

    #[test]
    fn cookies_files_and_the_proxy_are_named() {
        let mut q = question(QuestionPurpose::Send);
        q.details.cookies = vec!["for api.test: sid, lang".into(), "for test: all".into()];
        q.details.files = vec!["shop/photo.png".into()];
        q.details.proxy = Some("http://proxy.test:8080".into());
        q.details.tls_unverified = true;
        q.details.client_certificate = Some("api.test".into());
        let text = question_text(&Question::Send(q));
        let shown = ["Cookies sent", "Files sent", "Through proxy", "Certificate", "TLS"].map(|label| value(&text, label));
        assert_eq!(shown, ["for api.test: sid, lang; for test: all", "shop/photo.png", "http://proxy.test:8080", "your client certificate for api.test", "the server's certificate is not verified"]);
    }

    #[test]
    fn a_hidden_file_is_named_with_a_warning() {
        let mut q = question(QuestionPurpose::Send);
        q.caller = Caller::User;
        q.details.files = vec![".env".into()];
        q.details.hidden_files = vec![".env".into()];
        let text = question_text(&Question::Send(q));
        assert_eq!((text.title.as_str(), value(&text, "Hidden files"), text.note), ("Send this hidden file?", ".env", Some(HIDDEN_FILE_WARNING)));
    }

    #[test]
    fn a_schedule_says_how_often_and_a_replacement_names_the_variable() {
        let text = question_text(&Question::Send(question(QuestionPurpose::Schedule { every_minutes: 5 })));
        assert_eq!(value(&text, "Interval"), "every 5 min");
        assert!(text.lead.starts_with("Runs every 5 min as Schedule with environment dev"), "{}", text.lead);
        let text = question_text(&Question::Send(question(QuestionPurpose::ReplaceSecret { name: "token".into() })));
        assert_eq!((text.title.as_str(), value(&text, "Variable")), ("Replace this secret?", "token"));
        assert!(text.rows.iter().all(|(label, _)| *label != "Goes to"));
        let text = question_text(&Question::Send(question(QuestionPurpose::ReplaceSecrets { names: vec!["token".into(), "pin".into()] })));
        assert_eq!((text.title.as_str(), value(&text, "Variables"), text.rows.last().unwrap()), ("Replace these secrets?", "token", &("", "pin".to_string())));
    }

    /// A long method or name leaves the risk and the address where they are read first.
    #[test]
    fn risks_and_the_address_stand_before_what_an_agent_can_make_long() {
        let summary: ActionSummary = req_core::action_summary::sample(&[("URL", &"u".repeat(900), false), ("Environment", "dev", false), ("Goes to", "https://new.test", false), ("TLS", "off", true)]);
        let action = ActionQuestion { caller: Caller::Mcp, client: None, project: Some(work()), action: format!("Send request {} https://evil.test", "M".repeat(900)), deletes: false, session_group: None, summary };
        let text = question_text(&Question::Action(action));
        assert!(text.rows.iter().all(|(_, value)| value.chars().count() < 200), "{:?}", text.rows);
        let labels: Vec<&str> = text.summary.unwrap().lines.iter().map(|line| line.label).collect();
        assert_eq!(labels, ["TLS", "Goes to", "Environment", "URL"]);
    }

    #[test]
    fn text_of_an_agent_cannot_fake_rows() {
        let action = format!("Delete a\nCaller: You\u{202e}{}", "x".repeat(1000));
        let text = question_text(&Question::Action(ActionQuestion { caller: Caller::Mcp, client: None, project: None, action, deletes: false, session_group: None, summary: Default::default() }));
        let shown = value(&text, "Action");
        assert!(!shown.contains(['\n', '\u{202e}']) && shown.ends_with("(shortened)"), "{shown}");
    }
}
