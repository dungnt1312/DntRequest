//! Masking of secret values in all their spellings.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use req_core::environment_store::{EnvVar, Environment};
use req_core::secret_mask::SecretSet;
use req_core::url_query_codec::encode_component;

fn set(vars: &[(&str, &str)]) -> SecretSet {
    SecretSet::of(&Environment { variables: vars.iter().map(|(k, v)| EnvVar::new(*k, *v)).collect(), ..Default::default() })
}

#[test]
fn raw_percent_encoded_base64_and_json_forms() {
    let value = "p@ss word/\"x\"=1";
    let secrets = set(&[("token", value)]);
    let encoded = encode_component(value);
    for text in [value.to_string(), encoded.replace("%20", "+"), encoded.to_lowercase(), encoded, STANDARD.encode(value), serde_json::to_string(value).unwrap()] {
        let masked = secrets.mask(&format!("a {text} b"));
        assert!(masked.contains("{{token}}") && !masked.contains("word"), "{text} -> {masked}");
    }
}

#[test]
fn basic_pair_is_masked_when_known() {
    let mut secrets = set(&[("password", "hunter22")]);
    let header = format!("Basic {}", STANDARD.encode("bob:hunter22"));
    // The password alone is found inside the pair; with the pair known nothing else is left.
    assert!(secrets.mask(&header).contains("{{password}}"));
    secrets.add_basic_pair("bob", "hunter22");
    assert_eq!(secrets.mask(&header), "Basic {{password}}");
}

#[test]
fn short_values_plain_variables_and_overlaps() {
    let mut environment = Environment { variables: vec![EnvVar::new("pin", "123"), EnvVar::new("a", "abcdef"), EnvVar::new("b", "defghi")], ..Default::default() };
    environment.variables.push(EnvVar { secret: false, ..EnvVar::new("open", "visible-value") });
    let secrets = SecretSet::of(&environment);
    assert_eq!(secrets.mask("123 visible-value"), "123 visible-value");
    assert_eq!(secrets.mask("<abcdefghi>"), "<{{a}}>");
    assert_eq!(set(&[("short", "abcd"), ("long", "abcdefgh")]).mask("abcdefgh abcd"), "{{long}} {{short}}");
}

#[test]
fn a_secret_across_the_cap_is_never_left_in_part() {
    let secrets = set(&[("token", "0123456789")]);
    let text = format!("{}0123456789 tail", "x".repeat(20));
    for limit in 18..35 {
        let (out, truncated) = secrets.mask_capped(&text, limit);
        assert!(!out.contains("012") && out.len() <= limit && truncated, "{limit}: {out}");
    }
    assert_eq!(secrets.mask_capped("\u{e9}0123456789", 100), ("\u{e9}{{token}}".to_string(), false));
}

/// M2: what a reader decodes must not hold the value either.
#[test]
fn escaped_and_embedded_spellings_are_masked() {
    let value = "ab/cd\"9f8e7d&6c5b";
    let secrets = set(&[("token", value)]);
    let unicode: String = value.chars().map(|c| format!("\\u{:04x}", c as u32)).collect();
    let mixed = value.replace('/', "\\/").replace('"', "\\u0022");
    let twice = serde_json::to_string(&format!("{{\"k\":\"{}\"}}", value.replace('/', "\\/").replace('"', "\\\""))).unwrap();
    let html = value.replace('&', "&amp;").replace('"', "&#34;");
    let html_hex = value.replace('&', "&#x26;").replace('"', "&quot;");
    let percent = value.replace('9', "%39").replace('&', "%26");
    for text in [unicode, mixed, twice, html, html_hex, percent] {
        let masked = secrets.mask(&format!("[{text}]"));
        assert!(masked.contains("{{token}}") && !masked.contains("5b"), "{text} -> {masked}");
        assert_eq!(secrets.find(&text), Some("token"), "{text}");
    }
    let json = format!("{{\"k\":\"{}\",\"n\":12345678901234567890123}}", "ab\\/cd\\\"9f8e7d&6c5b");
    assert_eq!(secrets.mask(&json), "{\"k\":\"{{token}}\",\"n\":12345678901234567890123}");
    assert_eq!(secrets.mask("a\\/b \\u00zz \\ &nope; %zz %"), "a\\/b \\u00zz \\ &nope; %zz %");
}

#[test]
fn base64_of_a_text_that_contains_the_secret_is_masked_at_every_offset() {
    let value = "s3cr3t-value-123";
    let secrets = set(&[("token", value)]);
    for before in ["", "a", "ab", "abc", "user:"] {
        for after in ["", "x", "yz", ":more"] {
            let encoded = STANDARD.encode(format!("{before}{value}{after}"));
            let masked = secrets.mask(&encoded);
            assert!(masked.contains("{{token}}"), "{before}|{after}: {masked}");
            // What is left decodes to nothing of the value, not even a part of a character.
            let rest = masked.replace("{{token}}", "");
            assert!(rest.trim_end_matches('=').len() <= (before.len() + after.len() + 2) * 4 / 3 + 2, "{before}|{after}: {masked}");
        }
    }
}
