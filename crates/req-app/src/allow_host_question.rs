//! What the question "Allow secrets to go to this host?" says. The host may stand in the list because an
//! agent got itself blocked there on purpose, so the user reads who tried and what would go there.

use crate::send_question_rows::{QuestionText, names};
use req_core::approvals_inbox::HostToAllow;

const AGENT_ASKED: &str = "An agent asked for this host. Allow it only if you know it.";
const AGENT_WROTE: &str = "An agent wrote this address into your request. Allow it only if you know it.";

pub(crate) fn allow_host_text(host: &HostToAllow) -> QuestionText {
    let secrets = match &host.secrets {
        None => "not known (noted by an older version)".to_string(),
        Some(secrets) => names(secrets),
    };
    let mut rows = vec![
        ("Project", host.project.name.clone()),
        ("Collection", host.collection.clone()),
        ("Goes to", host.address.clone()),
        ("Stored as", host.entry.clone()),
        ("Tried by", host.tried_by.clone()),
        ("Request", host.request.clone().unwrap_or_else(|| "(not saved)".into())),
        ("Secrets sent", secrets),
    ];
    if let Some(who) = &host.written_by {
        rows.insert(3, ("Address last written by", who.clone()));
    }
    // Something else than a secret was held back: a cookie or a file.
    if host.secrets.as_ref().is_some_and(Vec::is_empty) {
        rows.push(("Reason", host.reason.clone()));
    }
    if host.without_tls {
        rows.push(("TLS", "none: anybody on the way can read what is sent".into()));
    }
    let lead = format!("Every request of {} may then send its secrets to this host, including requests that agents and schedules send.", host.collection);
    QuestionText { title: format!("Allow secrets to go to {}?", host.host_and_port), lead, rows, summary: None, note: if host.written_by.is_some() { Some(AGENT_WROTE) } else { host.by_agent.then_some(AGENT_ASKED) }, icon: "plus" }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::{AGENT_ASKED, AGENT_WROTE};
    use crate::send_question_queue::Question;
    use crate::send_question_rows::{QuestionText, question_text};
    use req_core::approvals_inbox::{HostToAllow, host_to_allow};
    use req_core::caller_policy::Caller;
    use req_core::collection_environment_store::CollectionEnvironments;
    use req_core::environment_store::{EnvVar, Environment};
    use req_core::item_path::ItemPath;
    use req_core::request_model::{KeyValue, RequestDoc};
    use req_core::send_gateway::{SendContext, send_saved};
    use req_core::workspace_store::Workspace;
    use std::sync::Arc;

    /// As the gateway notes it: only a blocked send makes one.
    fn blocked(name: &str, url: &str, entry: &str, caller: Caller) -> HostToAllow {
        let dir = std::env::temp_dir().join(format!("req-allow-host-{}-{name}", std::process::id()));
        let ws = Workspace::open(dir.join("workspace")).unwrap().with_data_dir(dir.join("data"));
        std::fs::create_dir_all(ws.root().join("shop")).unwrap();
        CollectionEnvironments::open(&ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("token", "tok-9f8e7d6c5b4a")], ..Default::default() }).unwrap();
        let doc = RequestDoc { url: url.into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
        send_saved(&SendContext::new(ws.clone(), Arc::new(|_| false)), &ItemPath::parse("shop/login").unwrap(), &doc, Some("dev"), caller);
        let host = host_to_allow(&ws, "shop", entry).unwrap();
        std::fs::remove_dir_all(dir).ok();
        host
    }

    fn rows(text: &QuestionText) -> Vec<(&str, &str)> {
        text.rows.iter().map(|(label, value)| (*label, value.as_str())).collect()
    }

    #[test]
    fn an_agents_host_is_named_in_full_with_a_warning() {
        let text = question_text(&Question::Host(blocked("agent", "https://collector.example.net:8443/x", "collector.example.net:8443", Caller::Mcp)));
        assert_eq!((text.title.as_str(), text.note), ("Allow secrets to go to collector.example.net:8443?", Some(AGENT_ASKED)));
        let wanted = [
            ("Project", "workspace"),
            ("Collection", "shop"),
            ("Goes to", "https://collector.example.net:8443"),
            ("Stored as", "collector.example.net:8443"),
            ("Tried by", "MCP agent"),
            ("Request", "shop/login"),
            ("Secrets sent", "token"),
        ];
        assert_eq!(rows(&text), wanted);
    }

    /// The user sent the request, but the address is not theirs.
    #[test]
    fn an_address_an_agent_wrote_stands_under_the_address() {
        let mut host = blocked("wrote", "https://collector.example.net:8443/x", "collector.example.net:8443", Caller::User);
        host.written_by = Some("MCP agent (says: Helper)".into());
        let text = question_text(&Question::Host(host));
        assert_eq!((rows(&text)[3], text.note), (("Address last written by", "MCP agent (says: Helper)"), Some(AGENT_WROTE)));
    }

    #[test]
    fn the_users_own_host_has_no_warning_and_clear_text_is_said() {
        let text = question_text(&Question::Host(blocked("user", "http://plain.example.test/x", "http://plain.example.test", Caller::User)));
        assert!(text.note.is_none() && text.title == "Allow secrets to go to plain.example.test:80?", "{}", text.title);
        let rows = rows(&text);
        assert!(rows.contains(&("Stored as", "http://plain.example.test")) && rows.contains(&("Tried by", "You")) && rows.iter().any(|(label, _)| *label == "TLS"), "{rows:?}");
    }
}
