//! The built-in tools against a real workspace folder and a real local HTTP server.

use req_core::agent_environment_choice::PanelEnvironment;
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::trusted_collection_store::TrustedCollection;
use req_core::item_path::ItemPath;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Held by every test: app data goes to `REQ_STUDIO_DATA_DIR`, and env vars are process-wide.
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct Fixture {
    ctx: ToolContext,
    dir: PathBuf,
    _lock: MutexGuard<'static, ()>,
}

impl Fixture {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let lock = ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("req-tools-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        // SAFETY: every test of this binary holds ENV_LOCK while it reads or writes env vars.
        unsafe { std::env::set_var("REQ_STUDIO_DATA_DIR", dir.join("data")) };
        let workspace = Workspace::open(dir.join("ws")).unwrap();
        Self { ctx: ToolContext { workspace, environments: Default::default(), confirm_delete: Arc::new(|_| true), caller: Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() }, dir, _lock: lock }
    }

    fn run(&self, name: &str, args: Value) -> Value {
        default_registry().run(&self.ctx, name, &args).unwrap_or_else(|e| panic!("{name}: {e:#}"))
    }

    fn error(&self, name: &str, args: Value) -> String {
        format!("{:#}", default_registry().run(&self.ctx, name, &args).expect_err(name))
    }

    fn exists(&self, path: &str) -> bool {
        self.ctx.workspace.exists(&ItemPath::parse(path).unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `/big` answers 30 000 chars, `/bin` non-UTF-8 bytes, anything else echoes URL, auth and body.
fn server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let response = match request.url() {
                "/big" => tiny_http::Response::from_string("\u{1ebf}".repeat(30_000)),
                "/bin" => tiny_http::Response::from_data(vec![0xff, 0xfe, 0x00]),
                _ => {
                    let mut body = String::new();
                    let _ = request.as_reader().read_to_string(&mut body);
                    let auth = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
                    let echo = json!({"url": request.url(), "auth": auth, "body": body});
                    tiny_http::Response::from_string(echo.to_string())
                }
            };
            let _ = request.respond(response);
        }
    });
    base
}

#[test]
fn tool_definitions_are_openai_shape() {
    let definitions = default_registry().definitions();
    let list = definitions.as_array().unwrap();
    let names: Vec<&str> = list.iter().map(|d| d["function"]["name"].as_str().unwrap()).collect();
    assert_eq!(names, default_registry().names());
    let mut sorted = names.clone();
    sorted.sort_unstable();
    let mut expected = [
        "list_items", "read_request", "save_request", "create_folder", "rename_item", "delete_item",
        "save_requests", "import_collection", "save_response_example", "send_request", "import_curl", "list_environments", "read_environment", "set_environment_variable", "set_variables",
        "restore_item", "move_item", "query_request_log", "request_stats",
        "list_dashboard_panels", "save_dashboard_panel", "read_panel_data",
        "list_response_examples", "read_response_example", "read_response_body",
        "order_items", "refresh_panel", "search_requests", "list_trash", "list_projects",
        "read_folder_settings", "save_folder_settings", "list_cookies", "clear_cookies",
        "run_collection", "read_run_report",
        "save_environment", "save_scheduled_check", "list_scheduled_checks", "delete_entry",
    ];
    expected.sort_unstable();
    assert_eq!(sorted, expected);
    for definition in list {
        assert_eq!(definition["type"], "function");
        assert!(!definition["function"]["description"].as_str().unwrap().is_empty());
        let parameters = &definition["function"]["parameters"];
        assert_eq!(parameters["type"], "object");
        assert!(parameters["properties"].is_object());
    }
    assert_eq!(default_registry().label("send_request", &json!({"path": "shop/users/list"})), "Send request shop/users/list");
}

#[test]
fn save_then_read_then_list() {
    let f = Fixture::new();
    let saved = f.run("save_request", json!({"path": "shop/users/list", "request": {"method": "post", "url": "{{base}}/users?page=2"}}));
    assert_eq!(saved["created"], true);
    let read = f.run("read_request", json!({"path": "shop/users/list"}));
    assert_eq!(read["request"]["method"], "POST");
    assert_eq!(read["request"]["url"], "{{base}}/users");
    assert_eq!(read["request"]["params"], json!([{"key": "page", "value": "2", "enabled": true}]));
    let listed = f.run("list_items", json!({}));
    assert_eq!(listed["items"][0]["path"], "shop");
    assert_eq!(listed["items"][0]["children"][0]["children"][0], json!({"type": "request", "path": "shop/users/list", "method": "POST"}));
    assert_eq!(f.run("list_items", json!({"path": "shop/users"}))["items"][0]["path"], "shop/users/list");

    let imported = f.run("import_curl", json!({"curl": "curl -H 'X-A: b' http://a.test/x", "path": "shop/imported"}));
    assert_eq!(imported["request"]["headers"][0]["key"], "X-A");
    assert!(f.exists("shop/imported"));
}

#[test]
fn save_request_patches_only_given_fields() {
    let f = Fixture::new();
    let original = json!({"method": "PUT", "url": "http://a.test", "headers": [{"key": "A", "value": "1"}],
        "auth": {"type": "bearer", "token": "t"}, "description": "d"});
    f.run("save_request", json!({"path": "c/r", "request": original}));
    let patched = f.run("save_request", json!({"path": "c/r", "request": {"body": {"type": "raw", "content_type": "text/plain", "text": "x"}}}));
    assert_eq!(patched["created"], false);
    let doc = f.run("read_request", json!({"path": "c/r"}))["request"].clone();
    assert_eq!(doc["method"], "PUT");
    assert_eq!(doc["url"], "http://a.test");
    assert_eq!(doc["headers"][0]["value"], "1");
    assert_eq!(doc["auth"]["token"], "t");
    // The old field name is still accepted.
    assert_eq!(doc["docs"], "d");
    assert_eq!(doc["body"]["text"], "x");
    assert!(f.error("save_request", json!({"path": "c/r", "request": {"headrs": []}})).contains("headrs"));
    assert!(f.error("save_request", json!({"path": "c/r", "request": {"body": {"type": "json"}}})).contains("request"));
    // A file that cannot be read is not silently replaced.
    let file = f.dir.join("ws").join("c").join("broken.req.json");
    std::fs::write(&file, "{ not json").unwrap();
    f.error("save_request", json!({"path": "c/broken", "request": {"url": "u"}}));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "{ not json");
}

#[test]
fn rename_and_create_folder() {
    let f = Fixture::new();
    f.run("create_folder", json!({"path": "col/sub"}));
    assert!(f.exists("col/sub"));
    f.run("save_request", json!({"path": "col/sub/a", "request": {}}));
    f.run("rename_item", json!({"from": "col/sub/a", "to": "col/b"}));
    assert!(f.exists("col/b") && !f.exists("col/sub/a"));
    f.run("save_request", json!({"path": "col/c", "request": {}}));
    f.error("rename_item", json!({"from": "col/c", "to": "col/b"}));
}

#[test]
fn delete_asks_confirm_and_respects_no() {
    let mut f = Fixture::new();
    f.run("save_request", json!({"path": "col/a", "request": {}}));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    f.ctx.confirm_delete = Arc::new(move |question| {
        log.lock().unwrap().push(question.action.clone());
        false
    });
    let result = f.run("delete_item", json!({"path": "col/a"}));
    assert_eq!(result["deleted"], false);
    assert_eq!(result["reason"], "refused by the user, do not retry");
    assert!(f.exists("col/a"));
    assert_eq!(*asked.lock().unwrap(), ["Delete col/a"]);
    f.ctx.confirm_delete = Arc::new(|_| true);
    assert_eq!(f.run("delete_item", json!({"path": "col/a"}))["deleted"], true);
    assert!(!f.exists("col/a"));
    f.error("delete_item", json!({"path": "col/a"}));
}

#[test]
fn tool_with_escaping_path_is_error() {
    let f = Fixture::new();
    for (tool, args) in [
        ("read_request", json!({"path": "../x"})),
        ("save_request", json!({"path": "C:/x", "request": {}})),
        ("create_folder", json!({"path": "a/../../b"})),
        ("delete_item", json!({"path": "/abs"})),
        ("send_request", json!({"path": "..\\x"})),
        ("import_curl", json!({"curl": "curl http://a.test", "path": "../x"})),
        ("set_environment_variable", json!({"collection": "../x", "environment": "dev", "key": "a", "value": "b"})),
        ("set_environment_variable", json!({"collection": "c", "environment": "../x", "key": "a", "value": "b"})),
    ] {
        f.error(tool, args);
    }
    assert!(f.error("nope", json!({})).contains("nope"));
}

#[test]
fn send_request_tool_by_path_and_inline() {
    let mut f = Fixture::new();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    f.ctx.log = Some(log.clone());
    let base = server();
    f.run("create_folder", json!({"path": "c"}));
    let variable = |key: &str, value: &str, secret: bool| json!({"collection": "c", "environment": "dev", "key": key, "value": value, "secret": secret});
    f.run("set_environment_variable", variable("base", &base, false));
    f.run("set_environment_variable", variable("token", "s3cret-value", true));
    f.ctx.environments.set("c", PanelEnvironment::Chosen("dev".into()));
    let port = base.rsplit(':').next().unwrap();
    TrustedCollection::open(&f.ctx.workspace, "c").unwrap().set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();

    f.run("save_request", json!({"path": "c/r", "request": {"url": "{{base}}/echo", "auth": {"type": "bearer", "token": "{{token}}"}}}));
    let by_path = f.run("send_request", json!({"path": "c/r"}));
    assert_eq!(by_path["status"], 200);
    assert_eq!(by_path["truncated"], false);
    assert_eq!(by_path["environment"], "dev");
    let body = by_path["body"].as_str().unwrap();
    assert!(body.contains("Bearer {{token}}") && !body.contains("s3cret"), "{body}");

    let inline = f.run("send_request", json!({"collection": "c", "request": {"method": "POST", "url": "{{base}}/x?q={{missing}}",
        "body": {"type": "raw", "content_type": "text/plain", "text": "hi"}}}));
    assert!(inline["body"].as_str().unwrap().contains("hi"));
    assert_eq!(inline["unresolved_variables"], json!(["missing"]));
    // Without a collection there are no variables at all.
    f.error("send_request", json!({"request": {"url": "{{base}}/x"}}));

    let big = f.run("send_request", json!({"collection": "c", "request": {"url": "{{base}}/big"}}));
    assert_eq!(big["truncated"], true);
    assert_eq!(big["size_bytes"], 90_000);
    assert_eq!(big["body"].as_str().unwrap().chars().count(), 20_000);

    let binary = f.run("send_request", json!({"collection": "c", "request": {"url": "{{base}}/bin"}}));
    assert_eq!(binary["body"], Value::Null);
    assert_eq!(binary["binary"], true);
    assert_eq!(binary["size_bytes"], 3);

    let error = f.error("send_request", json!({"collection": "c", "request": {"url": "ftp://{{token}}"}}));
    assert!(!error.contains("s3cret"), "{error}");
    f.error("send_request", json!({}));
    f.error("send_request", json!({"path": "c/r", "request": {}}));
    f.error("send_request", json!({"path": "c/r", "collection": "other"}));
    f.error("send_request", json!({"path": "c/r", "environment": "nope"}));
    f.error("send_request", json!({"environment": "dev", "request": {"url": "http://a.test"}}));

    log.flush();
    let mut rows = log.query(&LogFilter::default(), 100, 0).unwrap();
    rows.reverse();
    assert!(rows.iter().all(|r| !format!("{r:?}").contains("s3cret")));
    assert_eq!((rows[0].item_path.as_deref(), rows[0].status), (Some("c/r"), Some(200)));
}

#[test]
fn read_environment_hides_secrets() {
    let mut f = Fixture::new();
    f.run("create_folder", json!({"path": "c"}));
    let set = |key: &str, value: &str, secret: Value| json!({"collection": "c", "environment": "dev", "key": key, "value": value, "secret": secret});
    f.run("set_environment_variable", set("user", "an", json!(false)));
    let done = f.run("set_environment_variable", set("pass", "hunter22", Value::Null));
    assert!(!done.to_string().contains("hunter22"));
    f.ctx.environments.set("c", PanelEnvironment::Chosen("dev".into()));
    let read = f.run("read_environment", json!({"collection": "c"}));
    assert_eq!(read["production"], false);
    assert_eq!(read["variables"][0], json!({"key": "user", "value": "an", "secret": false, "enabled": true}));
    assert_eq!(read["variables"][1], json!({"key": "pass", "secret": true, "enabled": true}));
    assert!(!read.to_string().contains("hunter22"));
    assert_eq!(
        f.run("list_environments", json!({"collection": "c"})),
        json!({"collection": "c", "environments": ["dev"], "default": "dev", "active": "dev", "may_send": {"dev": "allow"}, "allowed_hosts": []})
    );
    f.ctx.confirm_send = Arc::new(|_| true);
    assert!(f.error("set_environment_variable", set("pass", "x1234", json!(false))).contains("secret"));
    assert!(f.error("set_environment_variable", set("pass", "{{pass}}", Value::Null)).contains("shown"));
    f.run("set_environment_variable", set("pass", "other-value", Value::Null));
    let env = CollectionEnvironments::open(&f.ctx.workspace, "c").unwrap().load("dev").unwrap();
    assert!(env.variables[1].secret);
    assert_eq!(env.variables[1].value, "other-value");
}

#[test]
fn set_environment_variable_creates_environment() {
    let f = Fixture::new();
    f.run("create_folder", json!({"path": "c"}));
    let set = |environment: &str, key: &str| json!({"collection": "c", "environment": environment, "key": key, "value": "1234"});
    assert_eq!(f.run("set_environment_variable", set("Staging", "a"))["created_environment"], true);
    // Another letter case is the same file on Windows: update it, never start over.
    assert_eq!(f.run("set_environment_variable", set("staging", "b"))["created_environment"], false);
    let store = CollectionEnvironments::open(&f.ctx.workspace, "c").unwrap();
    assert_eq!(store.list().unwrap(), ["Staging"]);
    assert_eq!(store.load("Staging").unwrap().variables.len(), 2);
    f.error("set_environment_variable", json!({"collection": "ghost", "environment": "d", "key": "a", "value": "1"}));
}
