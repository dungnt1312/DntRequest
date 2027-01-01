//! The question about a whole collection run: one row per request with where it goes, then what they
//! carry together.

use crate::send_question_rows::MAX_METHOD_CHARS;
use req_core::action_summary::one_line;
use crate::send_question_rows::{HIDDEN_FILE_WARNING, QuestionText, asker, hook_rows, names, place_rows, schedule_text};
use req_core::caller_policy::Caller;
use req_core::send_gateway::{RunLine, SendQuestion};

/// Rows of requests before the rest is only counted. The destinations of all are always listed.
const MAX_REQUEST_ROWS: usize = 60;

fn unique<'a>(values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for value in values.filter(|value| !value.is_empty()) {
        if !found.iter().any(|known| known == value) {
            found.push(value.to_string());
        }
    }
    found
}

fn request_text(line: &RunLine) -> String {
    let method = one_line(&line.method, MAX_METHOD_CHARS);
    match &line.problem {
        Some(problem) => format!("{method} {}: {problem}. You are asked again before it is sent.", line.path),
        None => format!("{method} {}, to {}", line.path, line.destination),
    }
}

/// One value per row, the label only on the first: a long list cannot push an entry out of sight.
pub(crate) fn listed(rows: &mut Vec<(&'static str, String)>, label: &'static str, values: Vec<String>) {
    rows.extend(values.into_iter().enumerate().map(|(index, value)| (if index == 0 { label } else { "" }, value)));
}

pub(crate) fn run_text(q: &SendQuestion, requests: &[RunLine], iterations: u32, every_minutes: Option<u32>, replaces: &[String]) -> QuestionText {
    let (d, who) = (&q.details, asker(q.caller, q.client.as_deref()));
    let mut rows = place_rows(q);
    listed(&mut rows, "Goes to", unique(requests.iter().map(|line| line.destination.as_str())));
    rows.push(("Secrets sent", names(&d.secrets)));
    rows.push(("Cookies sent", if d.cookies.is_empty() { "none".into() } else { d.cookies.join("; ") }));
    if !replaces.is_empty() {
        rows.push(("Overwrites", format!("{} (the old values cannot be brought back)", names(replaces))));
    }
    listed(&mut rows, "Keeps", d.captures.clone());
    rows.extend(hook_rows(&d.hooks));
    listed(&mut rows, "Files sent", d.files.clone());
    listed(&mut rows, "Hidden files", d.hidden_files.clone());
    listed(&mut rows, "Through proxy", unique(requests.iter().filter_map(|line| line.proxy.as_deref())));
    let certificates = unique(requests.iter().filter_map(|line| line.client_certificate.as_deref()));
    if !certificates.is_empty() {
        rows.push(("Certificate", format!("your client certificate for {}", names(&certificates))));
    }
    if d.tls_unverified {
        rows.push(("TLS", "a server's certificate is not verified".into()));
    }
    // Every one of these asks again, so none may hide behind the limit.
    let (open, known): (Vec<_>, Vec<_>) = requests.iter().partition(|line| line.problem.is_some());
    let mut shown: Vec<String> = open.into_iter().map(request_text).collect();
    let hidden = known.len().saturating_sub(MAX_REQUEST_ROWS);
    shown.extend(known.into_iter().take(MAX_REQUEST_ROWS).map(request_text));
    if hidden > 0 {
        shown.push(format!("and {hidden} more to the destinations above"));
    }
    listed(&mut rows, "Requests", shown);
    if iterations > 1 {
        rows.push(("Iterations", format!("{iterations}, so {} sends", u64::from(iterations) * requests.len() as u64)));
    }
    rows.push(("Caller", who.to_string()));
    rows.push(("Folder", q.url.clone()));
    let count = if requests.len() == 1 { "1 request".to_string() } else { format!("{} requests", requests.len()) };
    let (title, lead) = match every_minutes {
        Some(0) => {
            let environment = q.environment.as_deref().map_or_else(|| "without an environment".to_string(), |name| format!("with environment {name}"));
            ("Approve for the command line?", format!("\"ReqStudio.exe run\" may then send this {environment} without asking you: {count}. Any change to one of them needs a new approval."))
        }
        Some(minutes) => {
            rows.push(("Interval", format!("every {minutes} min")));
            ("Approve this schedule?", format!("{}, while the app is open: {count}. Any change to one of them pauses it until you approve again.", schedule_text(minutes, q.environment.as_deref())))
        }
        None if q.caller == Caller::User => ("Run these requests?", format!("This environment asks before you send. The run sends {count}.")),
        None => ("Run these requests?", format!("{who} wants to run {count}. You are asked once for the whole run.")),
    };
    let note = if d.hidden_files.is_empty() { d.host_is_secret.then_some("A host itself is a secret, so its name is shown instead.") } else { Some(HIDDEN_FILE_WARNING) };
    QuestionText { title: title.into(), lead, rows, summary: None, note, icon: "play" }
}

#[cfg(test)]
mod tests {
    use super::MAX_REQUEST_ROWS;
    use crate::send_question_queue::Question;
    use crate::send_question_rows::{QuestionText, question_text};
    use req_core::caller_policy::Caller;
    use req_core::project_ref::ProjectRef;
    use req_core::send_gateway::{QuestionPurpose, RunLine, SendQuestion};
    use req_core::send_question_details::SendDetails;

    fn line(path: &str, destination: &str) -> RunLine {
        RunLine { path: path.into(), method: "GET".into(), url: "{{base}}/x".into(), destination: destination.into(), ..Default::default() }
    }

    fn text(requests: Vec<RunLine>, every_minutes: Option<u32>) -> QuestionText {
        question_text(&Question::Send(SendQuestion {
            caller: Caller::Mcp,
            client: None,
            project: ProjectRef { name: "work".into(), root: "C:/work".into() },
            method: String::new(),
            url: "shop".into(),
            collection: Some("shop".into()),
            environment: Some("dev".into()),
            environment_remark: None,
            item_path: None,
            details: SendDetails { secrets: vec!["token".into()], captures: vec!["session: secret variable of the environment".into()], ..Default::default() },
            purpose: QuestionPurpose::Run { requests, iterations: 3, every_minutes, replaces: vec!["session".into()] },
            fingerprint: String::new(),
        }))
    }

    fn values(text: &QuestionText, label: &str) -> Vec<String> {
        let from = text.rows.iter().position(|(l, _)| *l == label).unwrap_or_else(|| panic!("no row {label}"));
        let more = text.rows[from + 1..].iter().take_while(|(l, _)| l.is_empty());
        std::iter::once(&text.rows[from]).chain(more).map(|(_, value)| value.clone()).collect()
    }

    #[test]
    fn a_run_lists_every_destination_and_what_changes() {
        let mut unknown = line("shop/later", "");
        unknown.problem = Some("its address is not known yet".into());
        let mut many: Vec<RunLine> = (0..MAX_REQUEST_ROWS + 5).map(|i| line(&format!("shop/r{i}"), "https://a.test:443")).collect();
        many.push(line("shop/evil", "https://evil.test:443"));
        many.push(unknown);
        let text = text(many, None);
        assert_eq!(text.title, "Run these requests?");
        assert_eq!(text.rows[..3], [("Project", "work".to_string()), ("Collection", "shop".into()), ("Environment", "dev".into())]);
        assert_eq!(values(&text, "Goes to"), ["https://a.test:443", "https://evil.test:443"], "also of requests that are only counted");
        assert_eq!(values(&text, "Secrets sent"), ["token"]);
        assert!(values(&text, "Overwrites")[0].starts_with("session"));
        assert_eq!(values(&text, "Keeps"), ["session: secret variable of the environment"]);
        let requests = values(&text, "Requests");
        assert!(requests[0].contains("shop/later") && requests[0].contains("asked again"), "{}", requests[0]);
        assert_eq!(requests.last().unwrap(), "and 6 more to the destinations above");
        assert_eq!(values(&text, "Iterations"), [format!("3, so {} sends", 3 * (MAX_REQUEST_ROWS + 7))]);
    }

    #[test]
    fn a_schedule_of_a_folder_says_how_often() {
        let text = text(vec![line("shop/a", "https://a.test:443")], Some(15));
        assert_eq!((text.title.as_str(), values(&text, "Interval")), ("Approve this schedule?", vec!["every 15 min".to_string()]));
    }

    #[test]
    fn a_command_line_approval_names_no_interval() {
        let text = text(vec![line("shop/a", "https://a.test:443")], Some(0));
        assert!(text.title == "Approve for the command line?" && text.lead.contains("environment dev") && text.rows.iter().all(|(label, _)| *label != "Interval"));
    }

    #[test]
    fn a_request_name_cannot_fake_a_row() {
        let text = text(vec![line("shop/a\nCaller: You", "https://a.test:443")], None);
        assert!(!values(&text, "Requests")[0].contains('\n'));
    }
}
