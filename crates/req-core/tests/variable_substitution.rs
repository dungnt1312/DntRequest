//! Tests of `{{variable}}` replacement.

use req_core::environment_store::VarMap;
use req_core::variable_substitution::{substitute, unresolved};

fn vars(pairs: &[(&str, &str)]) -> VarMap {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn substitute_replaces_known_and_keeps_unknown() {
    let map = vars(&[("a", "1")]);
    assert_eq!(substitute("{{ a }}/{{b}}", &map), "1/{{b}}");
    assert_eq!(unresolved("{{ a }}/{{b}}", &map), ["b"]);
}

#[test]
fn substitute_does_not_recurse() {
    let map = vars(&[("a", "1"), ("b", "{{a}}")]);
    assert_eq!(substitute("{{b}}", &map), "{{a}}");
    assert!(unresolved("{{b}}", &map).is_empty());
}

#[test]
fn unresolved_is_unique_and_in_order() {
    let text = "{{z}} {{y}} {{ z }} {{y}}";
    assert_eq!(unresolved(text, &VarMap::new()), ["z", "y"]);
}

/// A name is printed in comments, notes and lists, so nothing else than a plain one is a variable.
#[test]
fn only_plain_names_are_variables() {
    for name in ["a\nb", "a\rb", "a b", "a;b", "a\u{2028}b", "$(x)", "`x`", "\u{e9}", "a:b", "a[0]", &"n".repeat(65)] {
        let (text, map) = (format!("{{{{{name}}}}}"), vars(&[(name, "1")]));
        assert_eq!(substitute(&text, &map), text);
        assert!(unresolved(&text, &VarMap::new()).is_empty(), "{name:?}");
    }
    for name in ["a", "A_b.c-9", "$uuid", &"n".repeat(64)] {
        assert_eq!(substitute(&format!("{{{{ {name} }}}}"), &vars(&[(name, "1")])), "1");
    }
}

#[test]
fn braces_that_are_not_variables_are_kept() {
    let map = vars(&[("v", "7")]);
    assert_eq!(substitute(r#"{"a":{"b":{{v}}}}"#, &map), r#"{"a":{"b":7}}"#);
    assert_eq!(substitute("{{{v}}}", &map), "{7}");
    assert_eq!(substitute("{{x {{v}}", &map), "{{x 7");
    for text in ["", "}} {{", "{{v", "{{}}", "{ {v} }", "\u{111}\u{1b0}\u{1edd}ng {{ d\u{1eab}n"] {
        assert_eq!(substitute(text, &map), text);
        assert!(unresolved(text, &map).is_empty(), "{text}");
    }
}
