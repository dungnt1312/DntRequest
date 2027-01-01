//! R4-1: whatever the chat sends is masked with the secrets of every project it may come from, also when it was
//! typed while another one had the focus.

mod common;

use common::Fixture;
use req_core::chat_composer_projects::{ComposerProjects, projects_to_hide, secrets_of_projects};
use req_core::chat_outbound_redaction::redact_messages;
use req_core::environment_store::{EnvVar, Environment};
use req_core::workspace_store::Workspace;
use serde_json::json;

const BILLING: &str = "billing-9f8e7d6c5b4a-long";
const SHOP: &str = "shop-0a1b2c3d4e5f-long";

fn project(name: &str, value: &str) -> Fixture {
    let f = Fixture::new();
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new(name, value)], ..Default::default() }).unwrap();
    f
}

fn masked(text: &str, own: &Workspace, open: &[Workspace], typed_in: &ComposerProjects) -> String {
    secrets_of_projects(&projects_to_hide(Some(own), open, typed_in)).unwrap().mask(text)
}

#[test]
fn text_typed_in_one_project_and_sent_in_another_shows_no_secret_of_either() {
    let (billing, shop) = (project("billing_key", BILLING), project("shop_key", SHOP));
    let open = [billing.ws.clone(), shop.ws.clone()];
    let text = format!("why are {BILLING} and {SHOP} refused?");
    assert_eq!(masked(&text, &shop.ws, &open, &Default::default()), "why are {{billing_key}} and {{shop_key}} refused?");
}

#[test]
fn a_project_closed_before_the_send_is_masked_until_the_text_is_gone() {
    let (billing, shop) = (project("billing_key", BILLING), project("shop_key", SHOP));
    let mut typed_in = ComposerProjects::default();
    typed_in.note(&[billing.ws.clone(), shop.ws.clone()]);
    typed_in.note(std::slice::from_ref(&shop.ws));
    let open = [shop.ws.clone()];
    assert_eq!(masked(BILLING, &shop.ws, &open, &typed_in), "{{billing_key}}");
    typed_in.forget();
    assert_eq!(masked(BILLING, &shop.ws, &open, &typed_in), BILLING);
}

/// Attachments, mentions, tool results and the system prompt all pass this gate as message texts.
#[test]
fn every_part_of_a_message_is_masked_with_the_secrets_of_every_open_project() {
    let (billing, shop) = (project("billing_key", BILLING), project("shop_key", SHOP));
    let projects = projects_to_hide(Some(&shop.ws), &[billing.ws.clone(), shop.ws.clone()], &Default::default());
    let mut body = json!({"messages": [
        {"role": "system", "content": format!("Its variables: {BILLING}")},
        {"role": "user", "content": [{"type": "text", "text": format!("<attached name=\"last response\">{BILLING}</attached>")}]},
        {"role": "assistant", "content": BILLING},
        {"role": "tool", "tool_call_id": "1", "content": format!("{BILLING} {SHOP}")},
    ]});
    redact_messages(&mut body, &secrets_of_projects(&projects).unwrap());
    let sent = body.to_string();
    assert!(!sent.contains(BILLING) && !sent.contains(SHOP), "{sent}");
    assert_eq!(sent.matches("{{billing_key}}").count(), 4, "{sent}");
}

/// Masked one after the other, the second set would find its value inside the mark of the first.
#[test]
fn a_mark_is_not_masked_again() {
    let (billing, shop) = (project("billing_key", BILLING), project("other", "billing_key"));
    assert_eq!(masked(BILLING, &shop.ws, &[billing.ws.clone(), shop.ws.clone()], &Default::default()), "{{billing_key}}");
}

#[test]
fn each_project_counts_once_and_the_own_one_comes_first() {
    let (billing, shop) = (project("billing_key", BILLING), project("shop_key", SHOP));
    let mut typed_in = ComposerProjects::default();
    typed_in.note(&[billing.ws.clone()]);
    typed_in.note(&[billing.ws.clone(), shop.ws.clone()]);
    let roots: Vec<_> = projects_to_hide(Some(&shop.ws), &[billing.ws.clone(), shop.ws.clone()], &typed_in).iter().map(|ws| ws.root().to_path_buf()).collect();
    assert_eq!(roots, [shop.ws.root(), billing.ws.root()]);
}

#[test]
fn without_an_open_project_the_one_it_was_typed_in_still_counts() {
    assert!(projects_to_hide(None, &[], &Default::default()).is_empty());
    assert_eq!(secrets_of_projects(&[]).unwrap().mask("a"), "a");
    let billing = project("billing_key", BILLING);
    let mut typed_in = ComposerProjects::default();
    typed_in.note(std::slice::from_ref(&billing.ws));
    assert_eq!(secrets_of_projects(&projects_to_hide(None, &[], &typed_in)).unwrap().mask(BILLING), "{{billing_key}}");
}

#[test]
fn nothing_is_sent_when_the_secrets_of_one_project_cannot_be_read() {
    let (gone, shop) = (project("billing_key", BILLING), project("shop_key", SHOP));
    std::fs::remove_dir_all(gone.ws.root()).unwrap();
    let error = format!("{:#}", secrets_of_projects(&[shop.ws.clone(), gone.ws.clone()]).err().unwrap());
    assert!(error.contains("workspace") && error.contains("nothing was sent"), "{error}");
}