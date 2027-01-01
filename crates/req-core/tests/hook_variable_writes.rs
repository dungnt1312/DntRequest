//! `vars.set` of a hook: always a secret, hidden before anything else, and stored only after the user's yes to this write.

mod command_common;
mod common;
mod hook_common;

use command_common::{VALUE, fixture_command};
use common::{TOKEN, path};
use hook_common::{REQUEST, Shop, error_of, hooks, request, shop, with_header};
use req_core::approvals_batch_review::{BatchReview, ReviewGroup};
use req_core::approvals_inbox::{PendingKind, dismiss, pending_approvals};
use req_core::caller_policy::Caller;
use req_core::collection_runner::{RunOptions, plan_run, run_collection};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::hook_approvals::{hooks_saved_by_user, waiting_hook};
use req_core::hook_write_approvals::{WaitingWrite, confirm_shown_write};
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{QuestionPurpose, SendQuestion, send, send_saved};
use std::sync::Arc;

/// Writes `session` under a name that does not stand in the script.
const MADE: &str = "vars.set('sess' + 'ion', 'value-made-by-a-hook')";
const MADE_VALUE: &str = "value-made-by-a-hook";

fn stored(shop: &Shop, environment: &str, name: &str) -> Option<EnvVar> {
    shop.f.environments("shop").load(environment).unwrap().variables.into_iter().find(|var| var.key == name)
}

fn waiting(shop: &Shop) -> Vec<WaitingWrite> {
    let writes = pending_approvals(&shop.f.ws).items.into_iter().filter_map(|item| if let PendingKind::HookWrite(write) = item.kind { Some(write) } else { None });
    writes.collect()
}

fn add_environment(shop: &Shop, name: &str) {
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", &shop.base) }, EnvVar::new("token", format!("token-of-{name}"))];
    shop.f.environments("shop").save(&Environment { name: name.into(), variables, ..Default::default() }).unwrap();
}

#[test]
fn the_first_write_waits_for_the_user() {
    let shop = shop();
    shop.write_folder("shop", MADE, "");
    let outcome = shop.send_approved(&request("", "console.log(vars.get('session') === 'value-made-by-a-hook')"), Caller::User);
    assert_eq!(error_of(&outcome), "");
    let note = &outcome.record().hooks[0];
    assert_eq!((note.waiting.clone(), note.set.len(), note.error.clone()), (vec!["session".to_string()], 0, None));
    assert_eq!(outcome.record().hooks[1].console, "true", "the send itself goes on with it");
    assert_eq!(stored(&shop, "dev", "session"), None);
    let inbox = pending_approvals(&shop.f.ws);
    let row = inbox.items.iter().find(|item| matches!(item.kind, PendingKind::HookWrite(_))).unwrap();
    assert_eq!((row.what.as_str(), row.place.as_str(), inbox.decisions()), ("collection before writes session", "shop · environment dev", 1));
    // The file of the inbox is encrypted; what the app shows of it has no value either.
    assert!(!format!("{inbox:?}{}", shop.shown(&outcome)).contains(MADE_VALUE));
    // Asked once however often it is sent.
    shop.send();
    let shown = waiting(&shop);
    assert_eq!(shown.len(), 1);
    confirm_shown_write(&shop.f.ws, &shown[0]).unwrap();
    assert!(waiting(&shop).is_empty() && stored(&shop, "dev", "session").is_none(), "the yes itself stores nothing");
    let outcome = shop.send();
    assert_eq!((outcome.record().hooks[0].set.clone(), outcome.record().hooks[0].waiting.len()), (vec!["session".to_string()], 0));
    assert_eq!(stored(&shop, "dev", "session").unwrap().value, MADE_VALUE);
    // Dismissing one is no yes: the next send asks again.
    shop.write_folder("shop", "vars.set('oth' + 'er', 'value-made-by-a-hook')", "");
    shop.approve();
    shop.send();
    let item = pending_approvals(&shop.f.ws).items.into_iter().find(|item| matches!(item.kind, PendingKind::HookWrite(_))).unwrap();
    dismiss(&shop.f.ws, &item).unwrap();
    assert!(waiting(&shop).is_empty());
    shop.send();
    assert!(waiting(&shop).len() == 1 && stored(&shop, "dev", "other").is_none());
}

#[test]
fn a_yes_is_for_this_script_and_this_environment() {
    let shop = shop();
    add_environment(&shop, "test");
    shop.write_folder("shop", MADE, "");
    shop.write_folder("shop/auth", MADE, "");
    shop.send_approved(&request("", ""), Caller::User);
    let shown = waiting(&shop);
    assert_eq!(shown.iter().map(WaitingWrite::title).collect::<Vec<_>>(), ["folder auth before writes session", "collection before writes session"]);
    confirm_shown_write(&shop.f.ws, &shown[1]).unwrap();
    let waits = |environment: &str| {
        let doc = shop.f.ws.read_request(&path(REQUEST)).unwrap();
        let outcome = send_saved(&shop.ctx, &path(REQUEST), &doc, Some(environment), Caller::User);
        outcome.record().hooks.iter().map(|note| !note.waiting.is_empty()).collect::<Vec<_>>()
    };
    assert_eq!(waits("dev"), [false, true], "the same text in another folder waits");
    assert_eq!(waits("test"), [true, true], "and in another environment");
    // Another text of the same hook, also after the user approved it: a name made while it runs is in no text.
    let old = waiting(&shop).into_iter().find(|write| write.title().starts_with("collection") && write.environment == "test").unwrap();
    shop.write_folder("shop", &format!("{MADE} // changed"), "");
    assert!(confirm_shown_write(&shop.f.ws, &old).unwrap_err().to_string().contains("is not what it was any more"));
    assert!(!waiting(&shop).iter().any(|write| write.title().starts_with("collection")), "a script that is gone asks for nothing");
    shop.approve();
    assert_eq!(waits("dev"), [true, true]);
}

/// Who approves a script reads the names that stand in it; the row lists them.
#[test]
fn approving_a_script_covers_the_names_in_its_text() {
    let shop = shop();
    let script = "vars.set('session', 'value-made-by-a-hook'); vars.set(\"user.id\", '12345');";
    shop.write_folder("shop", script, "");
    shop.write(&request("", ""));
    let PendingKind::Hook(shown) = pending_approvals(&shop.f.ws).items.remove(0).kind else { panic!() };
    assert_eq!(shown.writes(), ["session", "user.id"]);
    shop.approve();
    assert_eq!(error_of(&shop.send()), "");
    assert!(waiting(&shop).is_empty() && stored(&shop, "dev", "session").is_some() && stored(&shop, "dev", "user.id").is_some());
    // An environment that was not there then.
    add_environment(&shop, "later");
    let doc = shop.f.ws.read_request(&path(REQUEST)).unwrap();
    send_saved(&shop.ctx, &path(REQUEST), &doc, Some("later"), Caller::User);
    assert_eq!(waiting(&shop).len(), 2);
    // Typed and saved in the app: their own text.
    let place = HookPlace::request(&path(REQUEST), HookSlot::Before);
    shop.write(&request("vars.set('typed', 'value-made-by-a-hook')", ""));
    hooks_saved_by_user(&shop.f.ws, "shop", &place, "", "vars.set('typed', 'value-made-by-a-hook')").unwrap();
    assert_eq!(waiting_hook(&shop.f.ws, "shop", &place, "vars.set('typed', 'value-made-by-a-hook')").unwrap(), None);
    shop.send();
    assert!(stored(&shop, "dev", "typed").is_some());
}

/// The text in the user's own tab, not saved yet.
#[test]
fn what_the_user_has_just_typed_needs_no_yes() {
    let shop = shop();
    shop.write(&request("", ""));
    let doc = request(MADE, "");
    let send = |unconfirmed, caller| {
        let mut ctx = shop.ctx.clone();
        ctx.unconfirmed_hooks = Some(unconfirmed);
        send_saved(&ctx, &path(REQUEST), &doc, Some("dev"), caller)
    };
    assert!(error_of(&send(vec![HookSlot::Before], Caller::User)).starts_with("A hook is waiting"));
    assert!(error_of(&send(Vec::new(), Caller::Chat)).starts_with("A hook is waiting"), "only the user's own send");
    assert_eq!(error_of(&send(Vec::new(), Caller::User)), "");
    assert!(stored(&shop, "dev", "session").is_some() && waiting(&shop).is_empty());
}

#[test]
fn a_written_variable_is_always_secret() {
    let shop = shop();
    // `copy` is visible, and an agent can read visible variables.
    shop.f.environments("shop").set_variable("dev", "copy", "seen-by-all", Some(false)).unwrap();
    let outcome = shop.send_approved(&request("vars.set('copy', vars.get('token')); vars.set('half', vars.get('token').slice(0, 9))", ""), Caller::Chat);
    assert_eq!(error_of(&outcome), "");
    for name in ["copy", "half"] {
        assert!(stored(&shop, "dev", name).unwrap().secret, "{name}");
    }
    let file = shop.f.file("shop/environments/dev.env.json");
    assert!(!file.contains(&TOKEN[..9]), "{file}");
    let ctx = shop.f.context(Caller::Mcp);
    let seen = common::run(&ctx, "list_environments", serde_json::json!({"collection": "shop"})).to_string();
    assert!(!seen.contains(&TOKEN[..9]) && !shop.shown(&outcome).contains(&TOKEN[..9]), "{seen}");
}

#[test]
fn replacing_a_secret_asks_the_user_for_an_agent() {
    let mut shop = shop();
    let doc = request("try { vars.set('token', 'another-token-55') } catch (e) { console.log(e.message) }", "");
    shop.ctx.confirm_send = Arc::new(|q: &SendQuestion| q.purpose == QuestionPurpose::Send);
    let outcome = shop.send_approved(&doc, Caller::Mcp);
    assert_eq!(outcome.record().hooks[0].console, "the user did not confirm that the secret variable \"token\" gets another value: refused by the user, do not retry");
    assert_eq!(stored(&shop, "dev", "token").unwrap().value, TOKEN);
    let asked = shop.asked.clone();
    shop.ctx.confirm_send = Arc::new(move |q: &SendQuestion| {
        asked.lock().unwrap().push(q.clone());
        true
    });
    shop.send_as(Caller::Mcp);
    assert!(shop.asked.lock().unwrap().iter().any(|q| q.purpose == QuestionPurpose::ReplaceSecret { name: "token".into() }));
    assert_eq!(stored(&shop, "dev", "token").unwrap().value, "another-token-55");
    // The same value again is no change, and the user's own send needs no question.
    let before = shop.asked.lock().unwrap().len();
    shop.send_as(Caller::Chat);
    shop.send_approved(&request("vars.set('token', 'third-token-value')", ""), Caller::User);
    assert_eq!((shop.asked.lock().unwrap().len(), stored(&shop, "dev", "token").unwrap().value.as_str()), (before, "third-token-value"));
    // What it was stays hidden.
    let later = RequestDoc { url: "{{base}}/later?old=another-token-55".into(), ..Default::default() };
    let outcome = send_saved(&shop.ctx, &path("shop/later"), &later, Some("dev"), Caller::User);
    assert!(!format!("{:?}", outcome.record()).contains("another-token-55"));
}

#[test]
fn a_value_that_is_not_stored_is_masked_too() {
    for caller in [Caller::User, Caller::Chat, Caller::Mcp, Caller::Schedule] {
        let shop = shop();
        // The request holds the value already: by its own text, and in the answer that repeats it.
        let doc = with_header(request("", &format!("{MADE}; console.log('{MADE_VALUE}'); throw new Error('{MADE_VALUE}')")), "X-Copy", MADE_VALUE);
        let outcome = shop.send_approved(&doc, caller);
        let record = outcome.record();
        assert_eq!(record.hooks.first().map(|note| note.waiting.clone()), Some(vec!["session".to_string()]), "{caller}: {record:?}");
        let shown = format!("{record:?}{:?}", shop.rows());
        assert!(!shown.contains(MADE_VALUE) && record.response_body.as_ref().unwrap().contains("{{session}}"), "{caller}: {shown}");
        assert_eq!(stored(&shop, "dev", "session"), None);
        // It is remembered as one the user keeps secret: an agent that writes it into a call later is refused.
        let written = req_core::request_model::RequestDoc { hooks: Default::default(), ..doc.clone() };
        let refused = error_of(&send(&shop.ctx, &written, Some("shop"), Some("dev"), Caller::Mcp)).starts_with("Refused: this call contains");
        assert!(refused && shop.got().len() == 1, "{caller}");
    }
}
#[test]
fn a_command_variable_cannot_be_written() {
    let shop = shop();
    let file = shop.f.dir.join("runs");
    shop.f.environments("shop").save_command("dev", "key", fixture_command(&["count", file.to_str().unwrap(), "0", VALUE])).unwrap();
    let folder = path("shop/auth");
    shop.f.ws.write_folder_settings(&folder, &FolderSettings { variables: vec![KeyValue::new("tenant", "one")], ..Default::default() }).unwrap();
    let cases = [
        ("'key', 'some value'", "\"key\" gets its value from a command"),
        ("'tenant', 'some value'", "\"tenant\" is a variable of the folder shop/auth"),
        ("'oauth_access_token', 'some value'", "is filled in by the app"),
        ("'$guid', 'some value'", "is filled in by the app"),
        ("'a b', 'some value'", "cannot be a variable name"),
        ("'x', 'abc'", "too short to protect"),
        ("'x', 'y'.repeat(20000)", "longer than 16 KB"),
        ("vars.get('token'), 'some value'", "the name of a variable cannot hold a secret"),
    ];
    for (call, why) in cases {
        let outcome = shop.send_approved(&request(&format!("vars.set({call})"), ""), Caller::User);
        assert!(error_of(&outcome).contains(why) && !error_of(&outcome).contains(TOKEN), "{call}: {}", error_of(&outcome));
    }
    assert!(!file.exists() && shop.got().is_empty() && waiting(&shop).is_empty());
    let none = RequestDoc { url: format!("{}/x", shop.base), ..request("vars.set('x', 'some value')", "") };
    shop.write(&none);
    shop.approve();
    let outcome = send_saved(&shop.ctx, &path(REQUEST), &none, None, Caller::User);
    assert!(error_of(&outcome).contains("no environment is selected"), "{}", error_of(&outcome));
}

/// Two panels of one project, each with its own environment, and a third on the first one's.
#[test]
fn two_sends_writing_at_once_lose_nothing() {
    let shop = shop();
    add_environment(&shop, "test");
    shop.write_folder("shop", "for (let i = 0; i < 4; i++) vars.set(`${vars.get('who')}-${i}`, `value ${i} of ${vars.get('token')}`)", "");
    let requests = [("shop/a", "dev", "ann"), ("shop/b", "test", "bob"), ("shop/c", "dev", "cem")];
    for (at, _, who) in requests {
        shop.write_at(at, &RequestDoc { url: "{{base}}/x".into(), hooks: hooks("", ""), ..Default::default() });
        shop.f.environments("shop").set_variable(if who == "bob" { "test" } else { "dev" }, "who", "none", Some(false)).unwrap();
    }
    // The name comes from the folder variable of each request's own folder.
    for (_, _, who) in requests {
        std::fs::create_dir_all(shop.f.ws.root().join("shop").join(who)).unwrap();
        shop.f.ws.write_folder_settings(&path(&format!("shop/{who}")), &FolderSettings { variables: vec![KeyValue::new("who", who)], ..Default::default() }).unwrap();
        shop.write_at(&format!("shop/{who}/go"), &RequestDoc { url: "{{base}}/x".into(), ..Default::default() });
    }
    shop.write(&request("", ""));
    shop.approve();
    let go = |at: &str, environment: &str| {
        let doc = shop.f.ws.read_request(&path(at)).unwrap();
        send_saved(&shop.ctx, &path(at), &doc, Some(environment), Caller::User)
    };
    let all_at_once = || {
        std::thread::scope(|threads| {
            for (_, environment, who) in requests {
                let go = &go;
                threads.spawn(move || assert_eq!(error_of(&go(&format!("shop/{who}/go"), environment)), ""));
            }
        });
    };
    all_at_once();
    let review = {
        let mut review = BatchReview::open(&shop.f.ws, ReviewGroup::HookWrites).unwrap();
        assert_eq!((review.rows().len(), review.selected()), (12, 0), "each is ticked by the user");
        (0..12).for_each(|row| review.toggle(row));
        review.confirm_selected(&shop.f.ws)
    };
    assert_eq!((review.confirmed.len(), review.skipped.len(), review.failed.len()), (12, 0, 0), "{review:?}");
    all_at_once();
    for (_, environment, who) in requests {
        let token = if environment == "dev" { TOKEN.to_string() } else { "token-of-test".to_string() };
        for i in 0..4 {
            assert_eq!(stored(&shop, environment, &format!("{who}-{i}")).unwrap().value, format!("value {i} of {token}"));
            let other = if environment == "dev" { "test" } else { "dev" };
            assert_eq!(stored(&shop, other, &format!("{who}-{i}")), None, "each writes to the environment of its own send");
        }
    }
}

/// Like a capture that waits: the run says so and is no success.
#[test]
fn a_run_tells_of_a_write_that_waits() {
    let shop = shop();
    shop.write_folder("shop", MADE, "");
    shop.write(&request("", ""));
    shop.approve();
    let folder = path("shop");
    let run = || run_collection(&shop.ctx, &folder, &plan_run(&shop.f.ws, &folder).unwrap(), &RunOptions { environment: Some("dev".into()), ..Default::default() }, Caller::User, |_| {}).unwrap();
    let report = run();
    let needs = report.summary().needs_the_user;
    assert_eq!((needs.hook_writes, needs.captures, report.is_success()), (1, 0, false));
    assert_eq!(report.results[0].note.as_deref(), Some("variable of a hook not stored (needs confirmation): session"));
    confirm_shown_write(&shop.f.ws, &waiting(&shop)[0]).unwrap();
    let report = run();
    assert!(report.is_success() && stored(&shop, "dev", "session").is_some(), "{report:?}");
}

#[test]
fn a_script_cannot_catch_the_limit_of_writes() {
    let shop = shop();
    let outcome = shop.send_approved(&request("for (let i = 0; i < 51; i++) try { vars.set('v' + i, 'value number ' + i) } catch {} console.log('went on')", ""), Caller::User);
    assert_eq!(outcome.record().hooks[0].error.as_deref(), Some("The hooks of this send wrote more than 50 variables in all"));
    assert!(outcome.record().hooks[0].console.is_empty() && shop.got().is_empty() && waiting(&shop).len() == 50);
}
