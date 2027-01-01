//! Nothing a hook says leaves `HookOutcome::report` with a secret in it, in any spelling the API can make.

use crate::hook_engine_types::*;
use crate::hook_test_host::*;
use crate::secret_mask::SecretSet;
use std::time::{Duration, Instant};

const SECRET: &str = "s3cr\"et/key+of-shop";

fn known() -> SecretSet {
    let mut set = SecretSet::default();
    set.add("signing_key", SECRET);
    set
}

fn host() -> TestHost {
    TestHost::with(&[("signing_key", SECRET)])
}

#[test]
fn everything_a_hook_says_is_masked() {
    let printed = |expression: &str| {
        let outcome = run(before(&format!("const key = vars.get('signing_key'); console.log({expression})")), &mut host());
        assert_eq!(error_text(&outcome), "", "{expression}");
        (outcome.console.join("\n"), outcome.report(&known()).console)
    };
    for expression in ["key", "'a ' + key + ' b'", "{ key }", "[JSON.stringify({ key })]", "new Error(key)", "encoding.base64Encode(key)", "encoding.base64Encode('me:' + key)", "encoding.urlEncode(key)", "encodeURI(key)", "btoa(key)",
        "encoding.hexEncode(key)", "encoding.hexEncode('me:' + key)", "encoding.hexEncode(key).toUpperCase()"] {
        let (raw, shown) = printed(expression);
        assert!(shown.contains("{{signing_key}}") && !shown.contains("et/key") && !shown.contains(&hex("et/key")) && !shown.contains(&hex("et/key").to_uppercase()), "{expression}: {raw} -> {shown}");
    }
    for expression in ["crypto.hmacSha256(key, 'x')", "crypto.hmacSha1(key, 'x', { encoding: 'base64' })", "crypto.sha256(key)", "crypto.md5(key).toUpperCase()", "'sig=' + crypto.sha256(key, { encoding: 'base64' }).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')",
        "encoding.urlEncode(crypto.sha256(key, { encoding: 'base64' }))", "atob(crypto.sha256(key, { encoding: 'base64' })).length && crypto.sha256(key)"] {
        let (raw, shown) = printed(expression);
        assert!(["{{made by a hook}}", "sig={{made by a hook}}", "{{made by a hook}}=", "{{made by a hook}}%3D"].contains(&shown.as_str()), "{expression}: {raw} -> {shown}");
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn errors_and_names_are_masked() {
    let shown = |input: HookInput| run(input, &mut host()).report(&known()).error.unwrap();
    assert_eq!(shown(before("throw new Error('no ' + vars.get('signing_key'))")), "Line 1: no {{signing_key}}");
    assert_eq!(shown(before("throw { key: vars.get('signing_key') }")), r#"{"key":"{{signing_key}}"}"#);
    assert_eq!(shown(before("throw crypto.sha256(vars.get('signing_key'))")), "{{made by a hook}}");
    assert_eq!(shown(before("request.headers.set(vars.get('signing_key') + ' ', 'x')")), "Line 1: \"{{signing_key}} \" is not a header name");
    assert_eq!(shown(before("undefined[vars.get('signing_key')]")), "Line 1: TypeError: cannot read property '{{signing_key}}' of undefined");
    // A key pasted into the script itself, in a place where it is no JavaScript.
    assert!(!shown(before(&format!("let a = {SECRET}"))).contains("et/key"));
    let outcome = run(before("const key = vars.get('signing_key'); vars.set(key, 'x'); await send(key)"), &mut host());
    assert_eq!(outcome.sent, [SECRET]);
    let report = outcome.report(&known());
    assert_eq!((report.set, report.sent), (vec!["{{signing_key}}".to_string()], vec!["{{signing_key}}".to_string()]));
}

/// Cut texts must not end in half a secret.
#[test]
fn a_long_error_is_cut_after_masking() {
    let outcome = run(before("throw 'x'.repeat(2040) + vars.get('signing_key') + 'y'.repeat(1e6)"), &mut host());
    let error = outcome.report(&known()).error.unwrap();
    assert!(error.len() <= 2048 && !error.contains("s3c"), "{}", &error[2000..]);
}

/// A secret printed line by line, or by several calls, is one text in the report.
#[test]
fn a_secret_of_several_lines_is_masked() {
    let mut set = SecretSet::default();
    set.add("pem", "first-line\nsecond-line");
    let outcome = run(before("for (const line of vars.get('pem').split('\\n')) console.log(line)"), &mut TestHost::with(&[("pem", "first-line\nsecond-line")]));
    assert_eq!(outcome.report(&set).console, "{{pem}}");
}

/// The gateway masks the request, its log row and its answer with the same set.
#[test]
fn the_mask_of_the_run_knows_the_signature() {
    let outcome = run(before("request.headers.set('X-Signature', crypto.hmacSha256(vars.get('signing_key'), 'x'))"), &mut host());
    let signature = &outcome.request.headers.last().unwrap().1;
    assert_eq!(known().mask(signature), *signature);
    assert_eq!(outcome.secrets_of_run(&known()).mask(&format!("got {signature}")), "got {{made by a hook}}");
}

#[test]
fn the_largest_output_is_masked_in_reasonable_time() {
    let outcome = run(before("for (let i = 0; i < 100; i++) crypto.sha256(String(i)); while (true) console.log(Math.random().toString(36))"), &mut host());
    assert_eq!(error_text(&outcome), "The hook printed more than 256 KB");
    let began = Instant::now();
    let report = outcome.report(&known());
    println!("masking {} bytes with {} derived values took {:?}", report.console.len(), outcome.derived.len(), began.elapsed());
    assert!(report.console_cut && began.elapsed() < Duration::from_secs(10));
}
