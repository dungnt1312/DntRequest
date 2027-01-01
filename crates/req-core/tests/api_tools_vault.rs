//! The vault rules as an outside agent meets them: over the real MCP server.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::secret_guess_guard::GUESS_REFUSED;
use serde_json::{Value, json};
use std::sync::Arc;

struct Agent {
    server: McpServerHandle,
}

impl Agent {
    fn start(f: &Fixture) -> Self {
        let mut ctx = f.context(Caller::Mcp);
        // The owner approves the `ask` of the default MCP policy.
        ctx.confirm_send = Arc::new(|_| true);
        let options = McpServerOptions { permissions: McpPermissions { write: Access::Allow, delete: Access::Allow, ..Default::default() }, ..McpServerOptions::new(0, "t") };
        Self { server: start_mcp_server(options, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap() }
    }

    /// The tool's text and whether it is an error.
    fn call(&self, name: &str, arguments: Value) -> (String, bool) {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{}/mcp", self.server.port());
        let reply = client.post(url).header("Authorization", "Bearer t").body(body.to_string()).send().unwrap().text().unwrap();
        assert!(!reply.contains(TOKEN), "{reply}");
        let reply: Value = serde_json::from_str(&reply).unwrap();
        let result = &reply["result"];
        (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"].as_bool().unwrap())
    }
}

#[test]
fn secrets_stay_secret_over_mcp() {
    let f = Fixture::new();
    let (base, port, seen) = echo_server();
    let (other, _, other_seen) = echo_server();
    f.shop_dev(&base, port);
    let agent = Agent::start(&f);
    let save = |name: &str, url: &str| {
        let request = json!({"url": url, "headers": [{"key": "X-Key", "value": "{{token}}"}]});
        assert!(!agent.call("save_request", json!({"path": name, "request": request})).1);
    };

    let (read, failed) = agent.call("read_environment", json!({"collection": "shop", "environment": "dev"}));
    let read: Value = serde_json::from_str(&read).unwrap();
    assert!(!failed);
    assert_eq!(read["variables"][1], json!({"key": "token", "secret": true, "enabled": true}));

    save("shop/leak", &format!("{other}/take"));
    let (text, failed) = agent.call("send_request", json!({"path": "shop/leak", "environment": "dev"}));
    assert!(failed && text.contains("Blocked: secret \"token\""), "{text}");
    assert!(other_seen.lock().unwrap().is_empty());

    // Widening the list by editing the workspace file changes nothing.
    let settings = f.file("shop/collection.json").replacen('{', r#"{"allowed_hosts":["127.0.0.1"],"#, 1);
    std::fs::write(f.ws.root().join("shop/collection.json"), settings).unwrap();
    assert!(agent.call("send_request", json!({"path": "shop/leak", "environment": "dev"})).1);
    assert!(other_seen.lock().unwrap().is_empty());

    save("shop/ok", "{{base}}/fine");
    let (text, failed) = agent.call("send_request", json!({"path": "shop/ok", "environment": "dev"}));
    assert!(!failed && text.contains("x-key: {{token}}"), "{text}");
    assert!(seen.lock().unwrap()[0].contains(TOKEN));

    // Flipping the flag in the file does not show the value.
    let file = f.ws.root().join("shop/environments/dev.env.json");
    std::fs::write(&file, f.file("shop/environments/dev.env.json").replace("\"secret\": true", "\"secret\": false")).unwrap();
    let (read, _) = agent.call("read_environment", json!({"collection": "shop", "environment": "dev"}));
    assert!(read.contains("\"secret\": true"), "{read}");

    let set = json!({"collection": "shop", "environment": "dev", "key": "token", "value": "mine", "secret": false});
    let (text, failed) = agent.call("set_environment_variable", set);
    assert!(failed && text.contains("only the user"), "{text}");

    f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    let (text, failed) = agent.call("send_request", json!({"path": "shop/ok", "environment": "dev"}));
    assert!(failed && text.starts_with("Denied:"), "{text}");
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// Answers `/stored` with the token and decodes `/decode/<base64>`, whoever asks.
fn storing_server() -> (String, u16) {
    use base64::Engine;
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let text = match request.url().strip_prefix("/decode/") {
                // Twice, so that the text on its way there has no known form of the value.
                Some(encoded) => (0..2).fold(encoded.as_bytes().to_vec(), |bytes, _| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(bytes).unwrap()),
                None => TOKEN.as_bytes().to_vec(),
            };
            let _ = request.respond(tiny_http::Response::from_data(text));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

#[test]
fn a_secret_stored_by_a_server_is_masked_in_every_environment() {
    let f = Fixture::new();
    let (base, port) = storing_server();
    f.shop_dev(&base, port);
    let ctx = f.context(Caller::Chat);
    f.environments("shop").set_variable("other", "base", &base, Some(false)).unwrap();
    let out = run(&ctx, "send_request", json!({"collection": "shop", "environment": "other", "request": {"url": format!("{base}/stored")}}));
    assert_eq!(out["body"], "{{token}}");
}

#[test]
fn a_foreign_server_that_decodes_is_no_way_to_test_guesses() {
    use base64::Engine;
    let f = Fixture::new();
    let (base, _) = storing_server();
    f.shop_dev("http://a.test", 80);
    f.environments("shop").save(&req_core::environment_store::Environment { name: "qa".into(), variables: vec![req_core::environment_store::EnvVar::new("pin", "4821")], ..Default::default() }).unwrap();
    let guesses: String = (4800..4900).map(|n| format!("{n} ")).collect();
    let encoded = (0..2).fold(guesses, |text, _| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(text));
    let out = run(&f.context(Caller::Chat), "send_request", json!({"collection": "shop", "request": {"url": format!("{base}/decode/{encoded}")}}));
    let out = out.to_string();
    assert!(!out.contains("pin") && !out.contains("4821") && !out.contains("4800") && out.contains("withheld"), "{out}");
}

/// The value is written out by an agent: directly, or put together from a visible variable.
#[test]
fn a_secret_written_out_by_an_agent_is_refused_with_one_fixed_text() {
    let f = Fixture::new();
    let (base, port, seen) = echo_server();
    f.shop_dev(&base, port);
    f.environments("shop").set_variable("dev", "half", &TOKEN[..8], Some(false)).unwrap();
    let ctx = f.context(Caller::Chat);
    let mut answers = Vec::new();
    for url in [format!("{{{{base}}}}/{TOKEN}"), format!("{{{{base}}}}/{{{{half}}}}{}", &TOKEN[8..]), format!("http://127.0.0.1:9/{TOKEN}")] {
        answers.push(run_error(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": url}})));
    }
    // Alike but for the countdown.
    let texts = [4, 3, 2].map(|left| format!("{GUESS_REFUSED} {left} more such calls lock the tools."));
    assert!(answers.iter().zip(&texts).all(|(answer, text)| answer.contains(text.as_str()) && !answer.contains("token")), "{answers:?}");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn item_tools_stay_out_of_environments_and_settings() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    let ctx = f.context(Caller::Mcp);
    run(&ctx, "create_folder", json!({"path": "shop/sub/environments"}));
    run(&ctx, "save_request", json!({"path": "shop/r", "request": {}}));
    let before = (f.file("shop/collection.json"), f.file("shop/environments/dev.env.json"));
    for bad in ["shop/environments", "shop/Environments/x", "shop/collection.json", "shop/x/Collection.JSON", "shop/order.json", "shop/a.env.json"] {
        for (tool, args) in [
            ("save_request", json!({"path": bad, "request": {}})),
            ("create_folder", json!({"path": bad})),
            ("delete_item", json!({"path": bad})),
            ("read_request", json!({"path": bad})),
            ("list_items", json!({"path": bad})),
            ("send_request", json!({"path": bad})),
            ("rename_item", json!({"from": "shop/r", "to": bad})),
            ("rename_item", json!({"from": bad, "to": "shop/moved"})),
            ("move_item", json!({"from": bad})),
            ("move_item", json!({"from": "shop/r", "to_parent": bad})),
            ("import_curl", json!({"path": bad, "curl": "curl http://a.test"})),
        ] {
            run_error(&ctx, tool, args);
        }
    }
    // A folder of that name cannot be moved into the protected spot either.
    run_error(&ctx, "move_item", json!({"from": "shop/sub/environments", "to_parent": "shop"}));
    assert!(f.ws.exists(&path("shop/r")));
    assert_eq!((f.file("shop/collection.json"), f.file("shop/environments/dev.env.json")), before);
}
