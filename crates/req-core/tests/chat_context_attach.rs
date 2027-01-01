//! `@` mentions and the attached response never carry a secret value.

use req_core::api_tool_registry::ToolContext;
use req_core::chat_context_attach::{Mention, filter_mentions, mention_candidates, mention_content, message_with_attachments, response_content};
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::http_request_sender::ResponseData;
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;
use std::sync::Arc;

#[test]
fn attachments_show_names_of_secrets_never_values() {
    let dir = std::env::temp_dir().join(format!("req-chat-attach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ws = Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"));
    ws.write_request(&ItemPath::parse("shop/login").unwrap(), &Default::default()).unwrap();
    let mut host = EnvVar::new("base_url", "http://localhost:1");
    host.secret = false;
    let variables = vec![EnvVar::new("token", "very-secret-value"), host];
    CollectionEnvironments::open(&ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();

    let all = mention_candidates(&ws);
    let environment = Mention::Environment { collection: "shop".into(), name: "dev".into() };
    assert!(all.contains(&Mention::Folder("shop".into())) && all.contains(&environment));
    assert_eq!(filter_mentions(&all, "log", 5), [&Mention::Request("shop/login".into())]);

    let ctx = ToolContext {
        workspace: ws.clone(),
        environments: Default::default(),
        confirm_delete: Arc::new(|_| false),
        caller: req_core::caller_policy::Caller::Chat,
        confirm_send: Arc::new(|_| false),
        log: None,
        cancel: None,
        agent: Default::default(),
    };
    let secrets = workspace_secrets(&ws).unwrap();
    let env_text = mention_content(&ctx, &environment, &secrets).unwrap();
    assert!(env_text.contains("token") && env_text.contains("http://localhost:1"), "{env_text}");
    let response = ResponseData {
        status: 200,
        status_text: "OK".into(),
        headers: vec![("x-echo".into(), "very-secret-value".into())],
        body: br#"{"echo":"very-secret-value"}"#.to_vec(),
        elapsed_ms: 3,
        ..Default::default()
    };
    let message = message_with_attachments("explain", &[("env".into(), env_text), ("response".into(), response_content(&response, &secrets))]);
    assert!(!message.contains("very-secret-value"), "{message}");
    assert!(message.starts_with("explain\n\n<attached name=\"env\">"));
}

/// L2: a server that echoes the Authorization header shows the password as Base64.
#[test]
fn an_attached_response_hides_the_basic_pair() {
    let dir = std::env::temp_dir().join(format!("req-chat-attach-basic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ws = Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"));
    std::fs::create_dir_all(dir.join("ws/shop")).unwrap();
    let variables = vec![EnvVar::new("password", "correct-horse-battery")];
    CollectionEnvironments::open(&ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let secrets = workspace_secrets(&ws).unwrap();
    // Base64 of "<user>:correct-horse-battery" at each of the three alignments.
    for pair in ["YTpjb3JyZWN0LWhvcnNlLWJhdHRlcnk=", "YWI6Y29ycmVjdC1ob3JzZS1iYXR0ZXJ5", "YWJjOmNvcnJlY3QtaG9yc2UtYmF0dGVyeQ=="] {
        let response = ResponseData { status: 200, body: format!("{{\"authorization\":\"Basic {pair}\"}}").into_bytes(), ..Default::default() };
        let text = response_content(&response, &secrets);
        assert!(text.contains("{{password}}") && !text.contains(&pair[8..20]), "{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
