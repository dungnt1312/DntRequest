//! How long an agent may let a request run: at most 300 seconds, and it is told when it asked for more.

mod common;

use common::{Fixture, echo_server, run, run_error};
use req_core::caller_policy::Caller;
use serde_json::json;

#[test]
fn a_longer_timeout_is_capped_and_the_answer_says_so() {
    let f = Fixture::new();
    let (base, _, _) = echo_server();
    let ctx = f.context(Caller::Mcp);
    let send = |seconds: f64| run(&ctx, "send_request", json!({"request": {"url": format!("{base}/x")}, "timeout_seconds": seconds}));
    assert_eq!(send(301.0)["timeout_note"], "timeout_seconds was capped at 300, the most that is possible");
    for seconds in [0.5, 120.0, 121.0, 300.0] {
        assert!(send(seconds).get("timeout_note").is_none(), "{seconds}");
    }
    // Nobody listens there: a failure says it as well.
    let failed = run_error(&ctx, "send_request", json!({"request": {"url": "http://127.0.0.1:1/"}, "timeout_seconds": 900}));
    assert!(failed.ends_with("(timeout_seconds was capped at 300, the most that is possible)"), "{failed}");
}
