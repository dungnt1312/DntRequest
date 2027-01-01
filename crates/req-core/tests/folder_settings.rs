//! What requests inherit from `folder.json` / `collection.json`, and that inheriting is no way
//! around the egress guard or a way for an agent to reach what only the user decides.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::folder_settings::{FolderSettings, Inherited};
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use serde_json::json;

fn row(key: &str, value: &str) -> KeyValue {
    KeyValue::new(key, value)
}

fn get(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..RequestDoc::new_inheriting() }
}

fn nested() -> Fixture {
    let f = Fixture::new();
    f.ws.create_folder(&path("shop/users/admin")).unwrap();
    let set = |at: &str, settings: FolderSettings| f.ws.write_folder_settings(&path(at), &settings).unwrap();
    set(
        "shop",
        FolderSettings {
            base_url: "http://top.test/v1/".into(),
            auth: AuthConfig::Bearer { token: "top".into() },
            headers: vec![row("X-Team", "shop"), row("X-Level", "1")],
            variables: vec![row("who", "top"), row("page", "1")],
            ..Default::default()
        },
    );
    set("shop/users", FolderSettings { auth: AuthConfig::Basic { username: "u".into(), password: "p".into() }, headers: vec![row("x-level", "2")], variables: vec![row("who", "users")], ..Default::default() });
    f
}

#[test]
fn nearest_folder_wins_and_own_values_win_over_all() {
    let f = nested();
    let inherited = Inherited::of_request(&f.ws, &path("shop/users/admin/list")).unwrap();
    assert_eq!(inherited.auth.as_ref().map(|a| a.folder.as_str()), Some("shop/users"));
    assert_eq!(inherited.base_url.as_ref().map(|b| b.folder.as_str()), Some("shop"));
    let doc = inherited.apply(&get("/list"));
    assert_eq!(doc.url, "http://top.test/v1/list");
    assert!(matches!(doc.auth, AuthConfig::Basic { .. }));
    assert_eq!(doc.headers, [row("x-level", "2"), row("X-Team", "shop")]);
    let vars = inherited.scope(None).vars();
    assert_eq!((vars["who"].as_str(), vars["page"].as_str()), ("users", "1"));

    let off = KeyValue { enabled: false, ..row("X-Team", "no") };
    let own = RequestDoc { url: "http://own.test/x".into(), headers: vec![row("X-LEVEL", "own"), off.clone()], auth: AuthConfig::None, ..Default::default() };
    let doc = inherited.apply(&own);
    assert_eq!((doc.url.as_str(), &doc.auth), ("http://own.test/x", &AuthConfig::None));
    assert_eq!(doc.headers, [row("X-LEVEL", "own"), off, row("X-Team", "shop")], "an unticked row does not hide the inherited one");
    assert_eq!(Inherited::load(&f.ws, None).unwrap().apply(&get("/list")).auth, AuthConfig::None);
}

#[test]
fn a_description_is_kept_in_the_settings_file_and_read_by_agents() {
    let f = nested();
    f.shop_dev("http://a.test", 80);
    let context = f.context(Caller::Mcp);
    for folder in ["shop", "shop/users"] {
        let before = f.ws.read_folder_settings(&path(folder)).unwrap();
        f.ws.write_folder_settings(&path(folder), &FolderSettings { docs: format!("# {folder}\nuses {TOKEN}"), ..before.clone() }).unwrap();
        let read = run(&context, "read_folder_settings", json!({"path": folder}));
        assert_eq!(read["settings"]["docs"], format!("# {folder}\nuses {{{{token}}}}"));
        run(&context, "save_folder_settings", json!({"path": folder, "settings": {"docs": "Short"}}));
        assert_eq!(f.ws.read_folder_settings(&path(folder)).unwrap(), FolderSettings { docs: "Short".into(), ..before });
    }
    assert!(f.file("shop/users/folder.json").contains("\"docs\": \"Short\"") && f.file("shop/collection.json").contains("\"docs\": \"Short\""));
    let doc = Inherited::of_request(&f.ws, &path("shop/users/list")).unwrap().apply(&get("/list"));
    assert_eq!(doc.docs, "", "a request does not take it over");
}

#[test]
fn files_stay_small_and_collection_fields_survive() {
    let f = nested();
    f.shop_dev("http://a.test", 1);
    let id = f.trusted("shop").id().to_string();
    let before = f.file("shop/collection.json");
    assert!(before.contains(&id) && before.contains("\"base_url\""));
    f.ws.write_folder_settings(&path("shop"), &FolderSettings::default()).unwrap();
    let after = f.file("shop/collection.json");
    assert!(after.contains(&id) && !after.contains("auth") && !after.contains("base_url"), "{after}");
    assert_eq!(f.trusted("shop").id(), id);
    std::fs::write(f.ws.root().join("shop/users/folder.json"), "{ not json").unwrap();
    assert!(Inherited::of_request(&f.ws, &path("shop/users/x")).is_err(), "a broken file is not skipped silently");
}

#[test]
fn folder_token_and_base_url_need_nothing_in_the_request() {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.ws.write_folder_settings(&path("shop"), &FolderSettings { base_url: "{{base}}/api".into(), auth: AuthConfig::Bearer { token: "{{token}}".into() }, ..Default::default() }).unwrap();
    f.ws.write_request(&path("shop/me"), &get("/me")).unwrap();
    let out = run(&f.context(Caller::Chat), "send_request", json!({"path": "shop/me", "environment": "dev"}));
    assert_eq!(out["status"], 200);
    assert!(out["body"].as_str().unwrap().contains("Bearer {{token}}") && !out.to_string().contains(TOKEN), "{out}");
    assert!(seen.lock().unwrap()[0].starts_with("/api/me") && seen.lock().unwrap()[0].contains(TOKEN));
}

/// Every way an agent could aim folder settings at its own server.
#[test]
fn folder_settings_cannot_carry_a_secret_to_another_host() {
    let (base, port, _) = echo_server();
    let (evil, _, stolen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.ws.create_folder(&path("shop/sub")).unwrap();
    let ctx = f.context(Caller::Chat);
    let token_header = json!([{"key": "X-Key", "value": "{{token}}"}]);
    let bearer = json!({"type": "bearer", "token": "{{token}}"});
    let cases = [
        (json!({"headers": token_header}), evil.clone()),
        (json!({"headers": token_header, "base_url": evil}), "/x".to_string()),
        (json!({"auth": bearer, "base_url": evil}), String::new()),
        // A folder variable takes the place of the environment's trusted address.
        (json!({"auth": bearer, "variables": [{"key": "base", "value": evil}]}), "{{base}}/x".to_string()),
        (json!({"auth": bearer, "base_url": "{{base}}@evil.test"}), "/x".to_string()),
    ];
    for (settings, url) in cases {
        for folder in ["shop/sub", "shop"] {
            run(&ctx, "save_folder_settings", json!({"path": folder, "settings": settings}));
            run(&ctx, "save_request", json!({"path": format!("{folder}/r"), "request": {"url": url}}));
            let error = run_error(&ctx, "send_request", json!({"path": format!("{folder}/r"), "environment": "dev"}));
            assert!(error.contains("Blocked: secret \"token\""), "{settings} {url}: {error}");
            assert!(!error.contains(TOKEN));
            run(&ctx, "save_folder_settings", json!({"path": folder, "settings": {"headers": [], "auth": {"type": "inherit"}, "base_url": "", "variables": []}}));
        }
    }
    // An inline request of the collection takes what the collection shares, under the same guard.
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"headers": token_header}}));
    let error = run_error(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": evil}}));
    assert!(error.contains("Blocked"), "{error}");
    assert!(stolen.lock().unwrap().is_empty());
}

#[test]
fn tools_reach_the_inherited_fields_only() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 1);
    f.ws.create_folder(&path("shop/users")).unwrap();
    let ctx = f.context(Caller::Mcp);
    let id = f.trusted("shop").id().to_string();
    let hosts = f.trusted("shop").allowed_hosts().to_vec();
    for bad in ["id", "default_environment", "allowed_hosts", "production", "policy"] {
        let error = run_error(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {bad: "x"}}));
        assert!(error.contains("invalid field"), "{bad}: {error}");
    }
    let error = run_error(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "k", "value": "v", "secret": true}]}}));
    assert!(error.contains("never secret"), "{error}");
    for bad in ["shop/environments", "shop/dashboards", "shop/folder.json", "shop/users/Folder.JSON", "shop/missing", "../x"] {
        run_error(&ctx, "save_folder_settings", json!({"path": bad, "settings": {}}));
    }
    for tool in ["save_request", "create_folder"] {
        run_error(&ctx, tool, json!({"path": "shop/users/folder.json", "request": {}}));
    }
    // A value pasted by the user is still shown to agents by its name.
    f.ws.write_folder_settings(&path("shop"), &FolderSettings { headers: vec![row("X-Pasted", TOKEN)], ..Default::default() }).unwrap();
    let read = run(&ctx, "read_folder_settings", json!({"path": "shop"}));
    assert_eq!(read["settings"]["headers"][0]["value"], "{{token}}");
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"auth": {"type": "bearer", "token": "{{token}}"}}}));
    let read = run(&ctx, "read_folder_settings", json!({"path": "shop/users"}));
    assert_eq!(read["inherited"]["auth"], json!({"type": "bearer", "from": "shop"}));
    assert_eq!((f.trusted("shop").id(), f.trusted("shop").allowed_hosts()), (id.as_str(), hosts.as_slice()));
    let created = run(&ctx, "save_request", json!({"path": "shop/users/new", "request": {"url": "/x"}}));
    assert_eq!(created["request"]["auth"]["type"], "inherit");
}
