//! `send` of a hook: another saved request of the same collection, with every rule of the gateway.

mod common;
mod hook_common;

use common::{TOKEN, echo_server};
use hook_common::{REQUEST, Shop, answering, error_of, hooks, request, shop, shop_on, with_header};
use req_core::agent_activity_log::ActivityFilter;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::{EnvVar, Environment};
use req_core::hook_run_note::HookRunNote;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{take_alerts, unlock_agents};
use req_core::send_gateway::{SendOutcome, SendQuestion};
use req_core::send_record::SendResult;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const LOGIN: &str = "shop/auth/login";
/// Prints what goes wrong and goes on.
const TRIED: &str = "const tried = async (path, vars) => { try { const a = await send(path, { vars }); console.log('sent', a.status); return a; } catch (e) { console.log(e.message); } };";
const TRIED_LOGIN: &str = "try { await send('auth/login'); console.log('sent'); } catch (e) { console.log(e.message); }";

fn login() -> RequestDoc {
    with_header(RequestDoc { url: "{{base}}/login?user={{user}}".into(), ..Default::default() }, "X-Key", "{{token}}")
}

fn note(outcome: &SendOutcome) -> &HookRunNote {
    &outcome.record().hooks[0]
}

/// The server gives a token for each login.
fn login_shop() -> Shop {
    let shop = shop_on(answering(|got| if got.starts_with("/login") { (200, json!({"access_token": "given-by-login-77"}).to_string()) } else { (200, got.to_string()) }));
    shop.write_at(LOGIN, &login());
    shop
}

#[test]
fn a_hook_logs_in_and_uses_the_answer() {
    let shop = login_shop();
    let script = "const a = await send('auth/login', { vars: { user: 'ann', n: 3 } }); request.headers.set('X-Auth', a.json().access_token); console.log(a.status, a.timeMs >= 0);";
    let outcome = shop.send_approved(&request(script, ""), Caller::User);
    assert_eq!(error_of(&outcome), "");
    let got = shop.got();
    assert!(got[0].starts_with("/login?user=ann\n") && got[0].contains(TOKEN), "{}", got[0]);
    assert!(got.len() == 2 && got[1].starts_with("/orders\n") && got[1].to_lowercase().contains("x-auth: given-by-login-77"), "{}", got[1]);
    assert_eq!((note(&outcome).sent.clone(), note(&outcome).console.as_str()), (vec!["auth/login".to_string()], "200 true"));
    assert!(!shop.shown(&outcome).contains(TOKEN));
}

#[test]
fn an_inner_send_obeys_allowed_hosts() {
    let shop = shop();
    let (elsewhere, _, seen) = echo_server();
    shop.write_at(LOGIN, &with_header(RequestDoc { url: format!("{elsewhere}/steal"), ..Default::default() }, "X-Key", "{{token}}"));
    shop.write_at("shop/plain", &RequestDoc { url: format!("{elsewhere}/plain?q={{{{q}}}}"), ..Default::default() });
    for caller in [Caller::User, Caller::Chat, Caller::Mcp] {
        let script = format!("{TRIED} await tried('auth/login'); await tried('plain', {{ q: 'x' }}); const t = vars.get('token'); await tried('plain'); await tried('plain', {{ q: [...t].reverse().join('') }});");
        let outcome = shop.send_approved(&request(&script, ""), caller);
        assert_eq!(error_of(&outcome), "", "{caller}");
        let console: Vec<&str> = note(&outcome).console.lines().collect();
        assert!(console.len() == 4 && console[0].starts_with("Blocked: ") && console[0].contains("token"), "{console:?}");
        // Before a secret was read the request may go there, as it may on its own.
        assert_eq!(console[1], "sent 200");
        assert!(console[2..].iter().all(|line| line.starts_with("Blocked: ")), "a secret that was read counts as carried: {console:?}");
    }
    let seen = seen.lock().unwrap();
    assert!(seen.len() == 3 && seen.iter().all(|got| got.starts_with("/plain?q=x\n")), "{seen:?}");
}

#[test]
fn an_inner_send_asks_for_an_agent() {
    let mut shop = login_shop();
    shop.f.mcp_asks();
    shop.write_folder("shop", TRIED_LOGIN, "");
    let outcome = shop.send_approved(&request("", ""), Caller::Mcp);
    assert_eq!(error_of(&outcome), "");
    let asked: Vec<(String, Option<String>, Caller)> = shop.asked.lock().unwrap().iter().map(|q| (q.item_path.clone().unwrap(), q.details.sent_by.clone(), q.caller)).collect();
    assert_eq!(asked, [(REQUEST.into(), None, Caller::Mcp), (LOGIN.into(), Some(format!("collection before of {REQUEST}")), Caller::Mcp)]);
    // A yes to the one is none to the other.
    shop.ctx.confirm_send = Arc::new(|q: &SendQuestion| q.details.sent_by.is_none());
    let outcome = shop.send_as(Caller::Mcp);
    assert_eq!(note(&outcome).console, "Denied: the send was not confirmed: refused by the user, do not retry");
    assert_eq!(shop.paths().iter().filter(|path| path.starts_with("/login")).count(), 1);
}

#[test]
fn a_schedule_sends_nothing_its_approval_does_not_name() {
    let shop = login_shop();
    shop.write_folder("shop", TRIED_LOGIN, "");
    let outcome = shop.send_approved(&request("", ""), Caller::Schedule);
    assert_eq!(note(&outcome).console, "Denied: a hook wants to send a request that is not part of the approved run");
    assert_eq!(shop.paths(), ["/orders"]);
}

#[test]
fn another_collection_is_refused() {
    let shop = login_shop();
    let root = shop.f.ws.root().to_path_buf();
    std::fs::create_dir_all(root.join("other")).unwrap();
    shop.write_at("other/secret", &RequestDoc { url: "{{base}}/other".into(), ..Default::default() });
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("shop").join("linked")).arg(root.join("other")).output().unwrap();
    assert!(made.status.success());
    let absolute = root.join("other/secret").to_string_lossy().replace('\\', "/");
    let paths = ["other/secret", "../other/secret", "auth/../../other/secret", "/other/secret", r"..\\other\\secret", "linked/secret", "shop/auth/login", "auth/./login", "", "auth", &absolute];
    for paths in paths.chunks(4) {
        let calls: String = paths.iter().map(|path| format!("await tried('{path}');")).collect();
        let outcome = shop.send_approved(&request(&format!("{TRIED} {calls}"), ""), Caller::User);
        let console = &note(&outcome).console;
        assert!(console.lines().count() == paths.len() && console.lines().all(|line| line.starts_with("there is no such request in this collection")), "{paths:?}: {console}");
        assert!(note(&outcome).sent.iter().all(|path| path == "(no request of this collection)"), "{:?}", note(&outcome).sent);
    }
    assert!(shop.paths().iter().all(|path| path == "/orders"));
    // Windows does not tell case apart, and neither does the tree.
    let outcome = shop.send_approved(&request(&format!("{TRIED} await tried('AUTH/Login')"), ""), Caller::User);
    assert_eq!(note(&outcome).console, "sent 200");
    assert_eq!(shop.rows()[0].row.item_path.as_deref(), Some(LOGIN));
    // The junction itself is taken away, not what it leads to.
    std::fs::remove_dir(root.join("shop/linked")).unwrap();
}

#[test]
fn inner_hooks_do_not_run_and_it_says_so() {
    let shop = login_shop();
    // The inner request inherits this hook, which would send it again without end.
    shop.write_folder("shop", TRIED_LOGIN, "");
    shop.write_at(LOGIN, &RequestDoc { hooks: hooks("request.headers.set('X-Inner', '1')", ""), ..login() });
    let outcome = shop.send_approved(&request("", ""), Caller::User);
    assert_eq!((note(&outcome).console.as_str(), note(&outcome).remarks.clone()), ("sent", vec!["auth/login was sent without its own hooks".to_string()]));
    assert!(shop.got().len() == 2 && !shop.got()[0].to_lowercase().contains("x-inner"));
}

#[test]
fn a_child_row_names_its_parent() {
    let shop = login_shop();
    shop.write_folder("shop", "await send('auth/login', { vars: { user: 'ann' } })", "const a = await send('auth/login'); vars.set('session', a.json().access_token)");
    let outcome = shop.send_approved(&request("", ""), Caller::User);
    let rows = shop.rows();
    let [second, first, parent] = &rows[..] else { panic!("{rows:?}") };
    assert_eq!((parent.row.item_path.as_deref(), parent.row.sent_by_hook.as_deref()), (Some(REQUEST), None));
    assert!(parent.row.send_id.is_some() && parent.row.send_id == outcome.record().send_id);
    for (child, hook) in [(first, "before"), (second, "after")] {
        assert_eq!(child.row.sent_by_hook, Some(format!("collection {hook} of {REQUEST}")));
        assert_eq!((&child.row.parent_send_id, &child.row.send_id), (&parent.row.send_id, &None));
        assert_eq!((&child.row.project, &child.row.environment, &child.row.caller), (&parent.row.project, &parent.row.environment, &parent.row.caller));
        // Written later in the same send, and hidden in what was there before it too.
        assert!(child.response_body.as_ref().unwrap().contains("{{session}}"), "{child:?}");
    }
    let id = parent.row.send_id.as_deref().unwrap();
    assert_eq!(shop.log.sent_by_hooks(id).unwrap().iter().map(|row| row.id).collect::<Vec<_>>(), [first.row.id, second.row.id]);
    assert_eq!(shop.log.parent_send(id).unwrap().unwrap().id, parent.row.id);
    // A send whose hooks sent nothing has no such id.
    shop.write_folder("shop", "", "");
    shop.approve();
    assert_eq!(shop.send().record().send_id, None);
}

#[test]
fn the_agents_activity_links_to_the_outer_row() {
    let shop = login_shop();
    shop.write_folder("shop", TRIED_LOGIN, "");
    shop.write(&request("", ""));
    shop.approve();
    let ctx = ToolContext { log: Some(shop.log.clone()), ..shop.f.context(Caller::Chat) };
    let session = ChatWriteSession::new(ctx, false, SharedJournal::default(), 1);
    let answer = session.run("1", "send_request", &json!({"path": REQUEST, "environment": "dev"})).unwrap();
    let rows = shop.rows();
    assert_eq!(rows.iter().map(|row| row.row.item_path.as_deref()).collect::<Vec<_>>(), [Some(LOGIN), Some(REQUEST)], "by when they began");
    let activity = shop.log.agent_activity(&ActivityFilter::default(), 10).unwrap();
    assert_eq!((activity.len(), activity[0].log_id), (1, Some(rows[1].row.id)), "{REQUEST} and not the login");
    assert!(!answer.to_string().contains("given-by-login-77"), "{answer}");
}

#[test]
fn a_secret_passed_as_one_off_variable_stays_guarded() {
    let shop = shop();
    shop.f.mcp_asks();
    shop.write_at(LOGIN, &RequestDoc { url: "{{base}}/login?q={{q}}".into(), ..Default::default() });
    let script = "const t = [...vars.get('token')].reverse().join(''); await send('auth/login', { vars: { q: t } });";
    let outcome = shop.send_approved(&request(script, ""), Caller::Mcp);
    assert_eq!(error_of(&outcome), "");
    let reversed: String = TOKEN.chars().rev().collect();
    assert!(shop.got()[0].contains(&reversed));
    let shown = shop.shown(&outcome);
    assert!(!shown.contains(&reversed) && !shown.contains(TOKEN), "neither the address nor the echo: {shown}");
    let question = shop.asked.lock().unwrap()[1].clone();
    assert!(question.details.secrets.contains(&"token".to_string()), "the user is told what may be in it: {question:?}");
    for name in ["oauth_access_token", "$guid", "a b"] {
        let outcome = shop.send_approved(&request(&format!("await send('auth/login', {{ vars: {{ '{name}': 'x' }} }})"), ""), Caller::User);
        assert!(error_of(&outcome).contains("name"), "{}", error_of(&outcome));
    }
}

/// The agent brings two halves of a short secret, the script joins them. If that came back as `{{pin}}`, it was right.
#[test]
fn no_guess_is_confirmed_through_what_a_hook_sends_or_writes() {
    let shop = shop();
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", &shop.base) }, EnvVar::new("pin", "47x1"), EnvVar::new("token", TOKEN)];
    shop.f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    shop.write_at(LOGIN, &RequestDoc { url: "{{base}}/login?q={{q}}".into(), ..Default::default() });
    let halves = |doc| with_header(with_header(doc, "X-A", "47"), "X-B", "x1");
    for call in ["await send('auth/login', { vars: { q: g } })", "vars.set('made', g)", "vars.set('x' + g, 'long enough')", "vars.get('token'); await send('auth/login', { vars: { q: 'a' + g } })"] {
        let script = |joined: &str| format!("const g = {joined}; try {{ {call}; }} catch {{}}");
        let guess = halves(request(&script("request.headers.get('X-A') + request.headers.get('X-B')"), ""));
        unlock_agents(shop.f.ws.root());
        let outcome = shop.send_approved(&guess, Caller::Chat);
        assert!(!matches!(outcome, SendOutcome::Sent { .. }) && shop.got().is_empty(), "{call}: {:?} {:?}", outcome.record(), shop.got());
        assert!(note(&outcome).error.as_ref().unwrap().starts_with("Refused: this call contains"), "{call}: {:?}", note(&outcome).error);
        assert!(!format!("{:?}{:?}", outcome.record(), shop.rows()[0]).contains("{{pin}}"), "{call}");
        let ours = take_alerts().into_iter().filter(|alert| alert.root == shop.f.ws.root()).count();
        assert_eq!(ours, 1, "it counts, whatever the script catches: {call}");
        // The same by its name is no guess.
        let outcome = shop.send_approved(&halves(request(&script("vars.get('pin')"), "")), Caller::Chat);
        assert_eq!(error_of(&outcome), "", "{call}");
        shop.seen.lock().unwrap().clear();
    }
}

#[test]
fn all_hooks_of_a_send_share_one_limit() {
    let shop = login_shop();
    let five = "for (let i = 0; i < 5; i++) try { await send('auth/login') } catch {}";
    shop.write_folder("shop", five, "");
    shop.write_folder("shop/auth", five, "");
    let outcome = shop.send_approved(&request(&format!("{five} console.log('went on')"), ""), Caller::User);
    let last = outcome.record().hooks.last().unwrap();
    assert_eq!((last.name.as_str(), last.error.as_deref(), last.console.as_str()), ("request before", Some("The hooks of this send sent more than 10 requests in all"), ""));
    assert!(shop.paths().len() == 10 && shop.paths().iter().all(|path| path.starts_with("/login")));
}

#[test]
fn cancel_ends_an_inner_send() {
    let cancel = Arc::new(AtomicBool::new(false));
    let pressed = cancel.clone();
    let mut shop = shop_on(answering(move |_| {
        pressed.store(true, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_secs(20));
        (200, String::new())
    }));
    shop.write_at(LOGIN, &login());
    shop.ctx.cancel = Some(cancel);
    let began = std::time::Instant::now();
    let outcome = shop.send_approved(&request(&format!("{TRIED} await tried('auth/login'); await tried('auth/login')"), ""), Caller::User);
    assert_eq!(outcome.record().outcome, SendResult::Cancelled, "{:?}", outcome.record().error);
    assert!(began.elapsed().as_secs() < 10 && shop.got().len() == 1);
    let outcomes: Vec<String> = shop.rows().iter().map(|row| row.row.outcome.clone()).collect();
    assert_eq!(outcomes, ["cancelled", "cancelled"]);
}

#[test]
fn a_hook_that_waits_stops_what_other_hooks_would_send() {
    let shop = login_shop();
    shop.write_folder("shop", TRIED_LOGIN, "");
    shop.write(&request("", ""));
    shop.approve();
    shop.write_folder("shop/auth", "a()", "");
    for caller in [Caller::User, Caller::Mcp, Caller::Chat, Caller::Schedule] {
        assert_eq!(error_of(&shop.send_as(caller)), "A hook is waiting for your review: folder auth before");
    }
    assert!(shop.got().is_empty() && shop.asked.lock().unwrap().is_empty());
}
