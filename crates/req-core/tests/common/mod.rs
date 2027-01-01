//! Shared by the collection vault tests: a temp folder holding a workspace and an app data dir.

#![allow(dead_code)]

pub mod fake_llm_stream;

use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, save_agent_approvals};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::JobId;
use req_core::trusted_collection_store::TrustedCollection;
use req_core::workspace_store::Workspace;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct Fixture {
    pub dir: PathBuf,
    pub data_dir: PathBuf,
    pub ws: Workspace,
}

impl Fixture {
    /// A workspace with one empty collection, `shop`.
    pub fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("req-vault-{}-{n}-{}", std::process::id(), env!("CARGO_CRATE_NAME")));
        let _ = std::fs::remove_dir_all(&dir);
        let data_dir = dir.join("data");
        let ws = Workspace::open(dir.join("workspace")).unwrap().with_data_dir(&data_dir);
        std::fs::create_dir_all(ws.root().join("shop")).unwrap();
        let f = Self { dir, data_dir, ws };
        f.set_approvals(AgentApprovals::STRICT);
        f
    }

    /// As the user does it in Settings. Tests start with "Strict", so that everything waits.
    pub fn set_approvals(&self, approvals: AgentApprovals) {
        save_agent_approvals(&self.data_dir, approvals, &ApprovalKind::ALL).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub const TOKEN: &str = "tok-9f8e7d6c5b4a";

pub type Seen = Arc<Mutex<Vec<String>>>;

pub fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

/// Echoes URL, headers and body; `/missing` answers 404.
pub fn echo_server() -> (String, u16, Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let headers: String = request.headers().iter().map(|h| format!("{}: {}\n", h.field, h.value)).collect();
            let echo = format!("{}\n{headers}{body}", request.url());
            log.lock().unwrap().push(echo.clone());
            let status = if request.url().starts_with("/missing") { 404 } else { 200 };
            let _ = request.respond(tiny_http::Response::from_string(echo).with_status_code(status));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

impl Fixture {
    pub fn context(&self, caller: Caller) -> ToolContext {
        ToolContext {
            workspace: self.ws.clone(),
            environments: Default::default(),
            confirm_delete: Arc::new(|_| true),
            caller,
            confirm_send: Arc::new(|_| false),
            log: None,
            cancel: None,
            agent: Default::default(),
        }
    }

    pub fn environments(&self, collection: &str) -> CollectionEnvironments {
        CollectionEnvironments::open(&self.ws, collection).unwrap()
    }

    pub fn trusted(&self, collection: &str) -> TrustedCollection {
        TrustedCollection::open(&self.ws, collection).unwrap()
    }

    /// Environment `dev` of `shop`: visible `base`, secret `token`; the host of `port` is trusted.
    pub fn shop_dev(&self, base: &str, port: u16) {
        let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", base) }, EnvVar::new("token", TOKEN)];
        self.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
        self.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    }

    /// MCP agents ask before each send with `dev` of `shop`; without this they may send.
    pub fn mcp_asks(&self) {
        let policy = CallerPolicy { mcp: Some(Access::Ask), ..Default::default() };
        self.trusted("shop").set_environment_policy("dev", false, policy).unwrap();
    }

    /// Another port of this computer is a trusted server of `shop` as well.
    pub fn also_allow(&self, port: u16) {
        let mut trusted = self.trusted("shop");
        let hosts = [trusted.allowed_hosts(), &[format!("127.0.0.1:{port}")]].concat();
        trusted.set_allowed_hosts(hosts).unwrap();
    }

    /// The user presses "Approve for command line" and says yes.
    pub fn approve_command_line(&self, folder: &str, environment: Option<&str>) {
        let job = JobId::CommandLine { path: folder.into(), environment: environment.map(String::from) };
        prepare_approval(&self.ws, &job).unwrap().commit(&self.ws).unwrap();
    }

    pub fn file(&self, relative: &str) -> String {
        std::fs::read_to_string(self.ws.root().join(relative)).unwrap()
    }
}

pub fn run(ctx: &ToolContext, name: &str, args: Value) -> Value {
    default_registry().run(ctx, name, &args).unwrap_or_else(|e| panic!("{name}: {e:#}"))
}

pub fn run_error(ctx: &ToolContext, name: &str, args: Value) -> String {
    format!("{:#}", default_registry().run(ctx, name, &args).expect_err(name))
}

pub fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle.as_bytes())
}
