//! A yes of the user covers one project and one environment: a question is made in one place and checked in
//! another, which no caller from outside of the crate can do.

use crate::agent_environment_choice::PanelEnvironment;
use crate::api_tool_environments::{replaced_secrets, with_confirmed_replacement};
use crate::api_tool_registry::ToolContext;
use crate::caller_policy::Caller;
use crate::environment_store::{EnvVar, Environment};
use crate::mcp_action_question::{ActionQuestion, CHANGED_SINCE};
use crate::request_model::RequestDoc;
use crate::variable_edit::{SET_VARIABLE, SetCall};
use crate::common::{Fixture, TOKEN, path, run, run_error};
use serde_json::{Value, json};

const BASE: &str = "https://api.shop.test";
const CALLS: [&str; 3] = ["send_request", "run_collection", "clear_cookies"];

/// `dev` and `prod` are the same but for their name.
fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev(BASE, 443);
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", BASE) }, EnvVar::new("token", TOKEN)];
    f.environments("shop").save(&Environment { name: "prod".into(), variables, ..Default::default() }).unwrap();
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    f
}

fn with_panel(f: &Fixture, environment: &str) -> ToolContext {
    let mut ctx = f.context(Caller::Mcp);
    ctx.environments.set("shop", PanelEnvironment::Chosen(environment.into()));
    ctx
}

fn args_of(tool: &str) -> Value {
    match tool {
        "send_request" => json!({"path": "shop/orders"}),
        "run_collection" => json!({"path": "shop"}),
        _ => json!({"collection": "shop"}),
    }
}

fn is_void(question: &ActionQuestion, ctx: &ToolContext, tool: &str) -> bool {
    question.ensure_unchanged(ctx, tool, &args_of(tool)).is_err_and(|error| error.to_string().contains(CHANGED_SINCE))
}

#[test]
fn a_yes_does_not_cover_another_environment() {
    let f = shop();
    for tool in CALLS {
        let question = ActionQuestion::of_call(&with_panel(&f, "dev"), tool, &args_of(tool)).unwrap();
        question.ensure_unchanged(&with_panel(&f, "dev"), tool, &args_of(tool)).unwrap();
        assert!(is_void(&question, &with_panel(&f, "prod"), tool), "{tool}");
    }
}

#[test]
fn a_yes_does_not_cover_another_project() {
    let (f, other) = (shop(), shop());
    // Nothing the user reads tells them apart but the project, and that has the same name.
    for tool in ["create_folder", "send_request", "clear_cookies"] {
        let args = if tool == "create_folder" { json!({"path": "shop/new"}) } else { args_of(tool) };
        let question = ActionQuestion::of_call(&with_panel(&f, "dev"), tool, &args).unwrap();
        question.ensure_unchanged(&with_panel(&f, "dev"), tool, &args).unwrap();
        assert!(question.ensure_unchanged(&with_panel(&other, "dev"), tool, &args).is_err(), "{tool}");
    }
}

#[test]
fn replacing_a_secret_in_dev_is_no_yes_for_production() {
    let (f, other) = (shop(), shop());
    let set = |environment: &str| json!({"collection": "shop", "environment": environment, "key": "token", "value": "rotated-value-1"});
    // Whatever is not covered by the yes is asked, and the fixture answers no.
    let ctx = f.context(Caller::Mcp);
    let confirmed = with_confirmed_replacement(&ctx, replaced_secrets(&ctx, &SetCall::of(&ctx, SET_VARIABLE, &set("dev")).unwrap()).unwrap().unwrap());
    assert!(run_error(&confirmed, "set_environment_variable", set("prod")).contains("did not confirm"));
    let elsewhere = ToolContext { workspace: other.ws.clone(), ..confirmed.clone() };
    assert!(run_error(&elsewhere, "set_environment_variable", set("dev")).contains("did not confirm"));
    assert_eq!(f.environments("shop").load("prod").unwrap().vars()["token"], TOKEN);
    run(&confirmed, "set_environment_variable", set("dev"));
    assert_eq!(f.environments("shop").load("dev").unwrap().vars()["token"], "rotated-value-1");
}

/// The name of a project may hold a secret like any other text of a question.
#[test]
fn the_project_is_masked_in_a_question() {
    let mut f = Fixture::new();
    f.ws = crate::workspace_store::Workspace::open(f.dir.join(format!("of {TOKEN}"))).unwrap().with_data_dir(&f.data_dir);
    std::fs::create_dir_all(f.ws.root().join("shop")).unwrap();
    f.shop_dev(BASE, 443);
    let project = ActionQuestion::of_call(&f.context(Caller::Mcp), "create_folder", &json!({"path": "shop/x"})).unwrap().project.unwrap();
    assert_eq!((project.name.as_str(), project.root.as_path()), ("of {{token}}", f.ws.root()));
}
