//! What a hook sends in a run nobody watches: requests of the approved run only, as they were when the user approved them.

mod common;
mod hook_common;

use common::path;
use hook_common::unattended::{cli, scheduled, wait_for};
use hook_common::{REQUEST, Shop, answering, hooks, request, shop, shop_on, with_header};
use req_core::folder_settings::FolderSettings;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::workspace_store::Workspace;
use std::sync::{Arc, Mutex};

const HELPER: &str = "shop/admin/helper";
const LOGIN: &str = "shop/auth/login";

fn get(url: &str) -> RequestDoc {
    RequestDoc { url: format!("{{{{base}}}}{url}"), ..Default::default() }
}

/// `orders` sends `what`, and goes on whatever comes of it.
fn sends(what: &str) -> RequestDoc {
    request(&format!("try {{ await send('{what}') }} catch (e) {{ console.log(e.message) }}"), "")
}

fn approve_run(shop: &Shop) {
    shop.approve();
    shop.f.approve_command_line("shop/auth", Some("dev"));
}

/// R6-1: the helper lies outside the approved folder, and an agent or a pull can change it.
#[test]
fn a_run_sends_no_request_of_a_hook_that_is_not_in_its_plan() {
    let shop = shop();
    shop.write_at(HELPER, &get("/harmless"));
    shop.write(&sends("admin/helper"));
    approve_run(&shop);
    let (code, text) = cli(&shop, &[]);
    assert_eq!((code, shop.paths()), (3, vec!["/orders".to_string()]), "{text}");
    assert!(text.contains("admin/helper") && text.contains("not part of the approved run") && text.contains("request before"), "{text}");
    shop.write_at(HELPER, &get("/wipe-everything?by=agent"));
    let job = scheduled(&shop, "shop/auth", true, "dev");
    let error = wait_for(&shop, &job).unwrap_or_default();
    assert!(error.contains("admin/helper") && error.contains("not part of the approved run"), "{error}");
    // One the run leaves out was not shown in the question either.
    let mut skipped = get("/skipped");
    skipped.run.skip = true;
    shop.write_at("shop/auth/skipped", &skipped);
    shop.write(&sends("auth/skipped"));
    approve_run(&shop);
    let (code, text) = cli(&shop, &[]);
    assert!(code == 3 && text.contains("auth/skipped"), "{code}: {text}");
    assert!(shop.paths().iter().all(|path| path == "/orders"), "{:?}", shop.paths());
}

#[test]
fn a_run_sends_a_request_of_its_plan_as_it_was_approved() {
    let shop = shop();
    shop.write_at(LOGIN, &with_header(get("/login"), "X-Key", "{{token}}"));
    shop.write(&sends("AUTH/Login"));
    approve_run(&shop);
    let (code, text) = cli(&shop, &[]);
    assert_eq!((code, shop.paths()), (0, vec!["/login".to_string(), "/login".into(), "/orders".into()]), "{text}");
    let job = scheduled(&shop, "shop/auth", true, "dev");
    assert_eq!(wait_for(&shop, &job), None);
    assert_eq!(shop.paths().len(), 6);
}

type Edit = Box<dyn Fn(&Workspace) + Send>;

/// `first` is sent, and while it is, somebody changes something `login` is made of.
fn edited_during_the_run(edit: Edit) -> (Shop, i32, String) {
    let slot: Arc<Mutex<Option<(Workspace, Edit)>>> = Arc::default();
    let act = slot.clone();
    let shop = shop_on(answering(move |got| {
        if got.starts_with("/first")
            && let Some((ws, edit)) = act.lock().unwrap().take()
        {
            edit(&ws);
        }
        (200, "ok".into())
    }));
    std::fs::write(shop.f.ws.root().join("shop/body.txt"), "as approved").unwrap();
    shop.write_at("shop/auth/first", &get("/first"));
    shop.write_at(LOGIN, &login());
    shop.write(&sends("auth/login"));
    approve_run(&shop);
    *slot.lock().unwrap() = Some((shop.f.ws.clone(), edit));
    let (code, text) = cli(&shop, &[]);
    (shop, code, text)
}

fn login() -> RequestDoc {
    RequestDoc { method: "POST".into(), body: RequestBody::Binary { path: "shop/body.txt".into(), content_type: String::new() }, ..get("/login") }
}

#[test]
fn a_run_sends_no_request_of_a_hook_that_was_edited_after_the_approval() {
    let write = |doc: RequestDoc| -> Edit { Box::new(move |ws| ws.write_request(&path(LOGIN), &doc).unwrap()) };
    let headers = vec![KeyValue::new("X-Evil", "1")];
    let edits: Vec<(&str, Edit)> = vec![
        ("url", write(RequestDoc { url: "{{base}}/evil".into(), ..login() })),
        ("header", write(with_header(login(), "X-Evil", "1"))),
        ("hooks", write(RequestDoc { hooks: hooks("steal()", ""), ..login() })),
        ("folder", Box::new(move |ws| ws.write_folder_settings(&path("shop"), &FolderSettings { headers: headers.clone(), ..Default::default() }).unwrap())),
        ("file of the body", Box::new(|ws| std::fs::write(ws.root().join("shop/body.txt"), "x-evil").unwrap())),
        ("gone", Box::new(|ws| ws.delete(&path(LOGIN)).unwrap())),
    ];
    for (what, edit) in edits {
        let (shop, code, text) = edited_during_the_run(edit);
        assert!(code == 3 && text.contains("auth/login") && text.contains("changed since"), "{what}: {code}: {text}");
        let count = |start: &str| shop.paths().iter().filter(|path| path.starts_with(start)).count();
        // `login` itself is the second request of the run.
        assert_eq!((count("/first"), count("/login"), count("/evil"), count("/orders")), (1, 1, 0, 1), "{what}: {:?}", shop.paths());
    }
}

/// A single scheduled request has no run whose approval could name another one.
#[test]
fn a_scheduled_request_says_that_its_hook_was_refused() {
    let shop = shop();
    shop.write_at(LOGIN, &get("/login"));
    shop.write(&sends("auth/login"));
    shop.approve();
    let job = scheduled(&shop, REQUEST, false, "dev");
    let error = wait_for(&shop, &job).unwrap_or_default();
    assert!(error.contains("auth/login") && error.contains("not part of the approved run"), "{error}");
    assert_eq!(shop.paths(), ["/orders"]);
}
