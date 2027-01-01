//! `read_response_body`: an agent reads a long answer page by page or picks a part of it, over the real MCP server.
//! No page, no picked part and no border between two pages shows a secret.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, contains};
use mcp_common::{Agent, Server};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::secret_guess_guard::{RESPONSE_WITHHELD, is_locked, unlock_agents};
use serde_json::{Value, json};

const PAGE: usize = 20_000;
const OTHER: &str = "other-collection-secret-77";

/// Answers every request with `body`, a session cookie and a token header.
fn site(body: String) -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = |name: &str, value: &str| tiny_http::Header::from_bytes(name, value).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(body.clone()).with_header(header("Set-Cookie", "sid=made-by-the-server-1234567")).with_header(header("X-Auth-Token", "made-by-the-server-7654321")));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

struct Shop {
    f: Fixture,
    base: String,
    server: Server,
    agent: Agent,
}

fn shop(body: String) -> Shop {
    let f = Fixture::new();
    let (base, port) = site(body);
    f.shop_dev(&base, port);
    std::fs::create_dir_all(f.ws.root().join("billing")).unwrap();
    f.environments("billing").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("zz", OTHER)], ..Default::default() }).unwrap();
    let server = Server::start(&f, McpPermissions::default());
    let agent = Agent::without_session(&server);
    Shop { f, base, server, agent }
}

impl Shop {
    fn json(&self, tool: &str, args: Value) -> Value {
        let (text, failed) = self.agent.call(tool, args);
        assert!(!failed, "{text}");
        serde_json::from_str(&text).unwrap()
    }

    fn sent(&self) -> Value {
        self.json("send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/x"}}))
    }

    /// Every page from the start to the end.
    fn pages(&self, sent: &Value, limit: usize) -> Vec<String> {
        let (mut pages, mut offset) = (Vec::new(), Some(0));
        while let Some(at) = offset {
            let page = self.json("read_response_body", json!({"response_id": sent["response_id"], "offset": at, "limit": limit}));
            pages.push(page["body"].as_str().unwrap().to_string());
            offset = page["next_offset"].as_u64();
        }
        pages
    }
}

#[test]
fn an_agent_reads_on_where_the_answer_was_cut() {
    let whole: String = (0..12_000).map(|n| format!("{n:05} \u{20ac}\n")).collect();
    let s = shop(whole.clone());
    let sent = s.sent();
    assert_eq!((sent["next_offset"].as_u64(), sent["truncated"].as_bool()), (Some(PAGE as u64), Some(true)));
    let first = sent["body"].as_str().unwrap();
    assert_eq!(first.chars().count(), PAGE);
    let rest = s.json("read_response_body", json!({"response_id": sent["response_id"], "offset": PAGE}));
    assert_eq!(rest["total_chars"].as_u64(), Some(whole.chars().count() as u64));
    assert!(whole.starts_with(&format!("{first}{}", rest["body"].as_str().unwrap())));
    assert_eq!(s.pages(&sent, 7_001).concat(), whole);
    // A short answer has nothing to read on.
    assert!(shop("ok".into()).sent().get("next_offset").is_none());
}

/// The log keeps 256 KB; the agent may read up to 2 MB of the same answer.
#[test]
fn a_body_longer_than_the_log_keeps_can_be_read_and_searched() {
    let rows: Vec<Value> = (0..9_000).map(|n| json!({"id": n, "name": format!("customer number {n}"), "note": "x".repeat(30)})).collect();
    let s = shop(json!({"rows": rows, "key": TOKEN}).to_string());
    let sent = s.sent();
    let last = s.json("read_response_body", json!({"response_id": sent["response_id"], "json_path": "$.rows[-1].name"}));
    assert_eq!((last["body"].as_str(), last["matches"].as_u64()), (Some("\"customer number 8999\""), Some(1)));
    let key = s.json("read_response_body", json!({"response_id": sent["response_id"], "json_path": "$.key"}));
    assert_eq!(key["body"], "\"{{token}}\"");
    assert!(s.server.bytes_of_the_log(&s.f).iter().all(|bytes| !contains(bytes, "customer number 8999")));
}

/// Whatever stands at the border of two pages: a secret of this collection, one of another, one that is learned later.
#[test]
fn a_secret_at_the_border_of_two_pages_never_comes_out_in_halves() {
    let later = "known-only-later-4711";
    for secret in [TOKEN, OTHER, later] {
        for before in [PAGE - 1, PAGE - secret.len() / 2, PAGE - secret.len() + 1] {
            let s = shop(format!("{}{secret}{}", "a".repeat(before), "b".repeat(500)));
            let sent = s.sent();
            if secret == later {
                s.f.environments("billing").set_variable("dev", "later", later, None).unwrap();
            }
            // The first page of `send_request` was read before the last secret was one.
            let first = if secret == later { String::new() } else { sent["body"].as_str().unwrap().to_string() };
            for limit in [PAGE, before + 3, 6] {
                let start = before.saturating_sub(10) / limit * limit;
                let pages: Vec<String> = (0..4).map(|n| start + n * limit).take_while(|at| *at <= before + 510).map(|at| s.agent.call("read_response_body", json!({"response_id": sent["response_id"], "offset": at, "limit": limit})).0).collect();
                for text in pages.iter().chain([&first]) {
                    let halves = (4..secret.len()).any(|n| text.contains(&secret[..n]) || text.contains(&secret[secret.len() - n..]));
                    assert!(!halves, "{secret} at {before}, pages of {limit}: {}", &text[text.len().saturating_sub(200)..]);
                }
            }
        }
    }
}

#[test]
fn json_path_returns_the_matching_part_only_and_masked() {
    let s = shop(format!(r#"{{"data":[{{"id":1,"pin":4821}},{{"id":2,"key":"{TOKEN}"}}],"note":"text"}}"#));
    s.f.environments("billing").set_variable("dev", "pin", "4821", None).unwrap();
    let sent = s.sent();
    let pick = |path: &str| s.json("read_response_body", json!({"response_id": sent["response_id"], "json_path": path}));
    assert_eq!((pick("$.data[*].id")["body"].as_str(), pick("$.data[*].id")["matches"].as_u64()), (Some("[1,2]"), Some(2)));
    assert_eq!((pick("$.data[0]")["body"].as_str(), pick("$.data[1].key")["body"].as_str()), (Some(r#"{"id":1,"pin":"{{pin}}"}"#), Some("\"{{token}}\"")));
    for (args, why) in [
        (json!({"json_path": "$.nothing"}), "nothing in the body matches"),
        (json!({"json_path": "$["}), ""),
        (json!({"offset": 100_000}), "behind the end"),
        (json!({"offset": -1}), "whole number"),
        (json!({"limit": 0}), "at least 1"),
    ] {
        let mut args = args;
        args["response_id"] = sent["response_id"].clone();
        let (text, failed) = s.agent.call("read_response_body", args.clone());
        assert!(failed && text.contains(why), "{args}: {text}");
    }
    let text = shop("no json".into());
    let (error, failed) = text.agent.call("read_response_body", json!({"response_id": text.sent()["response_id"], "json_path": "$.a"}));
    assert!(failed && error.contains("needs a JSON body"), "{error}");
}

#[test]
fn a_withheld_answer_stays_withheld_and_credentials_stay_redacted() {
    let s = shop(format!("{}{TOKEN}", "a".repeat(PAGE * 2)));
    s.f.trusted("shop").set_allowed_hosts(Vec::new()).unwrap();
    let sent = s.json("send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": format!("{}/x", s.base)}}));
    assert_eq!(sent["body"], RESPONSE_WITHHELD);
    assert_eq!(s.pages(&sent, PAGE), [RESPONSE_WITHHELD]);
    unlock_agents(s.f.ws.root());

    let s = shop("x".repeat(PAGE + 1));
    let sent = s.sent().to_string();
    assert!(sent.contains("<redacted>") && !sent.contains("made-by-the-server"), "{sent}");
}

/// Not of the other kind of agent, and not of another project; the text of the refusal is always the same.
#[test]
fn only_ones_own_answers_can_be_read() {
    let s = shop("x".repeat(PAGE + 1));
    let id = s.sent()["response_id"].clone();
    let chat = ChatWriteSession::new(s.f.context(Caller::Chat), false, SharedJournal::default(), 1);
    let refused = chat.run("1", "read_response_body", &json!({"response_id": id})).unwrap_err().to_string();
    assert_eq!((refused.as_str(), true), (s.agent.call("read_response_body", json!({"response_id": "response-0"})).0.as_str(), true));
    let other = shop("y".into());
    assert_eq!(other.agent.call("read_response_body", json!({"response_id": id})), (refused, true));
}

/// `20000` holds the PIN `2000`, and the app itself told the agent to ask for it.
#[test]
fn the_offset_of_a_page_is_no_guess() {
    let s = shop("x".repeat(PAGE * 3));
    s.f.environments("billing").set_variable("dev", "pin", "2000", None).unwrap();
    let sent = s.sent();
    assert_eq!(s.pages(&sent, PAGE).len(), 3);
    assert!(!is_locked(&s.f.ws, Caller::Mcp));
    // As text, or anywhere else, it is one.
    for args in [json!({"response_id": sent["response_id"], "offset": "2000"}), json!({"response_id": sent["response_id"], "json_path": "$.a2000"})] {
        let (text, failed) = s.agent.call("read_response_body", args);
        assert!(failed && text.starts_with("Refused:"), "{text}");
    }
    unlock_agents(s.f.ws.root());
}
