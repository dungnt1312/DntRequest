//! The one question of a collection run: every request with its destination and the names of the
//! secrets it carries, asked once instead of once per send. The policy still decides about each send.

use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::agent_call_trail::{not_allowed, refusal_text};
use crate::caller_policy::{Access, Caller, CallerPolicy};
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_run_plan::PlannedRequest;
use crate::item_path::ItemPath;
use crate::project_ref::ProjectRef;
use crate::question_fingerprint::fingerprint;
use crate::request_captures::CaptureScope;
use crate::run_scope::RunScope;
use crate::send_gateway_policy::question_for;
use crate::send_gateway_types::{QuestionPurpose, RunLine, SendContext, SendQuestion};
use crate::send_question_details::SendDetails;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Result, bail};
use std::collections::BTreeSet;

/// The question about a whole run and those about its requests.
pub(crate) struct RunQuestion {
    pub question: SendQuestion,
    parts: Vec<SendQuestion>,
    replaces: BTreeSet<String>,
}

fn add_new(all: &mut Vec<String>, more: &[String]) {
    more.iter().for_each(|text| {
        if !all.contains(text) {
            all.push(text.clone());
        }
    });
}

/// Of every request: what it is about when that is known, and as it is saved.
fn fingerprint_of_run(parts: &[SendQuestion], plan: &[&PlannedRequest]) -> String {
    let mut all: Vec<String> = parts.iter().map(|part| part.fingerprint.clone()).collect();
    all.extend(plan.iter().map(|planned| format!("{} {}", planned.path, serde_json::to_string(&planned.doc).unwrap_or_default())));
    fingerprint(&all.iter().map(|text| text.as_bytes()).collect::<Vec<_>>())
}

/// Existing secrets the captures of the run would give another value.
fn replaced_secrets(ws: &Workspace, target: &ItemPath, plan: &[&PlannedRequest], environment: Option<&str>) -> Result<BTreeSet<String>> {
    let Some(environment) = environment else { return Ok(BTreeSet::new()) };
    let store = CollectionEnvironments::open(ws, target.collection())?;
    let names: BTreeSet<&str> = plan.iter().flat_map(|p| &p.doc.captures).filter(|c| c.is_active() && c.scope == CaptureScope::Environment).map(|c| c.into.trim()).collect();
    let mut found = BTreeSet::new();
    for name in names {
        // No capture is kept in one that gets its value from a command.
        if store.is_secret(environment, name)? && !store.is_from_command(environment, name)? {
            found.insert(name.to_string());
        }
    }
    Ok(found)
}

/// Asks and sends nothing. Of `ctx` the workspace counts, and the environment when it was read already.
pub(crate) fn run_question(ctx: &SendContext, target: &ItemPath, plan: &[&PlannedRequest], environment: Option<&str>, caller: Caller, iterations: u32, every_minutes: Option<u32>) -> Result<RunQuestion> {
    let (mut lines, mut parts, mut all) = (Vec::new(), Vec::new(), SendDetails::default());
    for planned in plan {
        let path = planned.path.as_str().to_string();
        match question_for(ctx, planned, environment, caller, QuestionPurpose::Send) {
            // `http://{{host}}/`: nobody can say yes to that.
            Ok(question) if question.details.destination.contains("{{") && !question.details.host_is_secret => {
                lines.push(RunLine { path, method: question.method, url: question.url, problem: Some("its address is not known yet (a variable without a value)".into()), ..Default::default() });
            }
            Ok(question) => {
                add_new(&mut all.secrets, &question.details.secrets);
                add_new(&mut all.cookies, &question.details.cookies);
                add_new(&mut all.files, &question.details.files);
                add_new(&mut all.hidden_files, &question.details.hidden_files);
                add_new(&mut all.captures, &question.details.captures);
                add_new(&mut all.hooks, &question.details.hooks);
                all.tls_unverified |= question.details.tls_unverified;
                all.body_is_estimate |= question.details.body_is_estimate;
                all.body_bytes += question.details.body_bytes;
                lines.push(RunLine { path, method: question.method.clone(), url: question.url.clone(), destination: question.details.destination.clone(), proxy: question.details.proxy.clone(), client_certificate: question.details.client_certificate.clone(), problem: None });
                parts.push(question);
            }
            // For example an address that is only captured on the way: asked about when it is known.
            Err(error) => lines.push(RunLine { path, method: planned.doc.method.clone(), problem: Some(format!("{error:#}")), ..Default::default() }),
        }
    }
    let replaces = replaced_secrets(&ctx.workspace, target, plan, environment)?;
    let question = SendQuestion {
        caller,
        client: ctx.client(caller),
        project: ProjectRef::of(&ctx.workspace),
        method: String::new(),
        url: target.as_str().to_string(),
        collection: Some(target.collection().to_string()),
        environment: environment.map(String::from),
        environment_remark: ctx.environments.remark(Some(target.collection()), environment),
        item_path: None,
        details: all,
        purpose: QuestionPurpose::Run { requests: lines, iterations, every_minutes, replaces: replaces.iter().cloned().collect() },
        fingerprint: fingerprint_of_run(&parts, plan),
    };
    Ok(RunQuestion { question, parts, replaces })
}

/// Fails when the run may not start at all.
pub(crate) fn ask_for_run(ctx: &SendContext, scope: &mut RunScope, target: &ItemPath, plan: &[&PlannedRequest], environment: Option<&str>, caller: Caller, iterations: u32) -> Result<()> {
    let (production, policy) = match environment {
        Some(name) => TrustedCollection::open(&ctx.workspace, target.collection())?.environment_policy(name),
        None => (false, CallerPolicy::default()),
    };
    let access = policy.access(caller, production);
    if access == Access::Deny || (access == Access::Ask && caller == Caller::Schedule) {
        let name = environment.map_or_else(|| "(no environment)".to_string(), |name| format!("\"{name}\""));
        bail!("Denied: the policy of environment {name} does not let {caller} send requests");
    }
    let asked = run_question(ctx, target, plan, environment, caller, iterations, None)?;
    // As for a single send (`secret_variable_store`): with "Replace a secret" on Allow nobody is asked.
    let defaults = defaults_of(&ctx.workspace, target.collection())?;
    let asks_about = |name: &String| !defaults.let_through(&ApprovalPlace::secret(environment.unwrap_or_default(), name));
    if access == Access::Ask || (caller.is_agent() && asked.replaces.iter().any(asks_about)) {
        if let Some(why) = not_allowed(|| (ctx.confirm_send)(&asked.question)) {
            bail!(refusal_text("Denied: the run was not confirmed", why, caller));
        }
        scope.approve(&asked.parts, asked.replaces);
    } else if caller == Caller::Schedule {
        // Nobody can be asked on the way, so the run stays with the addresses it started with.
        scope.approve(&asked.parts, asked.replaces);
    }
    Ok(())
}
