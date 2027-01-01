//! What each further spelling of a secret costs. The numbers are printed (`--nocapture`); the limits are wide.

use crate::environment_store::Environment;
use crate::literal_request_secrets::{Supplied, guessed_secret};
use crate::request_model::{RequestBody, RequestDoc};
use crate::secret_mask::SecretSet;
use std::time::{Duration, Instant};

#[test]
fn a_large_answer_is_masked_in_reasonable_time() {
    let values: Vec<String> = (0..60).map(|i| format!("secret-value-{i:03}-{}", "x9Zq".repeat(4 + i % 5))).collect();
    let words = ["{\"id\":\"9f8e7d6c5b4a39281706f5e4d3c2b1a0\",", "\"name\":\"Lorem ipsum dolor sit amet\",", "\"at\":\"2026-01-01T00:00:00Z\"},\n"];
    let body: String = words.iter().cycle().take(6000).copied().collect();
    let began = Instant::now();
    let mut mask = SecretSet::default();
    mask.add_all(values.iter().map(|value| ("token", value.as_str())));
    let made = began.elapsed();
    let began = Instant::now();
    assert_eq!(mask.mask(&body), body);
    let masked = began.elapsed();
    println!("60 secrets: made in {made:?}, {} KB masked in {masked:?}", body.len() >> 10);
    assert!(made < Duration::from_secs(5) && masked < Duration::from_secs(20));
}
/// What an agent sends is looked through before each send, however long it is.
#[test]
fn a_large_request_is_checked_in_reasonable_time() {
    const SIZE: usize = 1 << 20;
    let values: Vec<(String, String)> = (0..100).map(|i| (format!("s{i}"), format!("pw-{i:03}-{}", "x9Zq+ /".repeat(1 + i % 4)))).collect();
    let mut known = SecretSet::default();
    known.add_all(values.iter().map(|(name, value)| (name.as_str(), value.as_str())));
    let fill = |piece: &str| piece.repeat(SIZE / piece.len());
    let bodies = [
        ("plain", fill("{\"id\":\"9f8e7d6c5b4a\",\"name\":\"Lorem ipsum dolor sit amet\"},\n")),
        ("percent", fill("%41%62%7a")),
        ("percent, three times", fill("%252541%25257a")),
        ("all kinds", fill("%2541\\u0025&amp;#x41;+\\\\n\u{e9}")),
    ];
    for (kind, text) in bodies {
        for named in [false, true] {
            let mut scope = Environment::default();
            scope.variables.push(crate::environment_store::EnvVar::new("s1", values[1].1.clone()));
            let text = if named { format!("{{{{s1}}}}{text}") } else { text.clone() };
            let doc = RequestDoc { body: RequestBody::Raw { content_type: String::new(), text }, ..Default::default() };
            let began = Instant::now();
            assert_eq!(guessed_secret(&doc, &scope, &known, Supplied { inline: Some(&doc), base_url: "" }), None);
            let took = began.elapsed();
            println!("1 MB, 100 secrets, {kind}, a secret by name: {named}: {took:?}");
            assert!(took < Duration::from_secs(20), "{kind}");
        }
    }
}
