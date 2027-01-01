//! What the AI chat stores after something was typed in Settings, and which key goes to which server.

use req_core::llm_provider_settings::LlmSettings;

/// The key that was cleared, and the server it is for. It comes back with that server while Settings is open.
pub(super) struct ClearedKey {
    pub server: String,
    pub key: String,
}

/// Typed since the last save.
#[derive(Default)]
pub(super) struct Typed {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub key: Option<String>,
}

impl Typed {
    /// While the base URL in its field is not stored, nobody can tell which server a typed key is for: it waits.
    /// `true` = there is one that waits.
    pub fn hold_key(&mut self, base_url_refused: bool) -> bool {
        base_url_refused && self.key.take().is_some()
    }
}

pub(super) fn check_base_url(text: &str) -> Result<String, String> {
    let named = LlmSettings { base_url: text.into(), model: "any".into(), ..Default::default() };
    if text.is_empty() || named.is_configured() { Ok(text.into()) } else { Err("Not saved. Enter an address that starts with http:// or https://, such as https://api.openai.com/v1.".into()) }
}

/// Whether a key stored with `old` is for somebody else than `new`. A key typed before there was an address is for the
/// first one that comes.
fn is_another_server(old: &LlmSettings, new: &LlmSettings) -> bool {
    !old.base_url.is_empty() && old.base_url != new.base_url && (new.base_url.is_empty() || old.endpoint_origin() != new.endpoint_origin())
}

/// What to store after `typed`, and the key that has to go for it.
pub(super) fn next_provider(stored: &LlmSettings, typed: Typed, cleared: Option<&ClearedKey>) -> (LlmSettings, Option<ClearedKey>) {
    let mut next = stored.clone();
    if let Some(base_url) = typed.base_url {
        next.base_url = base_url;
    }
    if let Some(model) = typed.model {
        next.model = model;
    }
    let mut taken = None;
    if is_another_server(stored, &next) {
        taken = (!stored.api_key.is_empty()).then(|| ClearedKey { server: stored.endpoint_origin(), key: stored.api_key.clone() });
        next.api_key = cleared.filter(|old| !next.base_url.is_empty() && old.server == next.endpoint_origin()).map(|old| old.key.clone()).unwrap_or_default();
    }
    if let Some(key) = typed.key {
        next.api_key = key;
    }
    (next, taken)
}

#[cfg(test)]
mod tests {
    use super::{ClearedKey, Typed, check_base_url, next_provider};
    use req_core::llm_provider_settings::LlmSettings;

    fn stored(base_url: &str, api_key: &str) -> LlmSettings {
        LlmSettings { base_url: base_url.into(), model: "m".into(), api_key: api_key.into() }
    }

    fn url(text: &str) -> Typed {
        Typed { base_url: Some(text.into()), ..Default::default() }
    }

    #[test]
    fn a_key_never_goes_to_another_server() {
        let old = stored("https://api.a.test/v1", "key-a");
        // Another host, port or scheme, and no address at all.
        for other in ["https://api.b.test/v1", "https://api.a.test:8443/v1", "http://api.a.test/v1", "https://api.a.test.evil.test/v1", ""] {
            let (next, taken) = next_provider(&old, url(other), None);
            assert_eq!((next.base_url.as_str(), next.api_key.as_str()), (other, ""), "{other}");
            assert!(taken.is_some_and(|taken| taken.key == "key-a" && taken.server == "https://api.a.test"), "{other}");
        }
        // An address an older version stored unchecked is a server too.
        assert_eq!(next_provider(&stored("api.a.test/v1", "key-a"), url("https://api.b.test/v1"), None).0.api_key, "");
        assert_eq!(next_provider(&stored("api.a.test/v1", "key-a"), url(""), None).0.api_key, "");
    }

    #[test]
    fn the_same_server_keeps_its_key() {
        let old = stored("https://api.a.test/v1", "key-a");
        for same in ["https://api.a.test/v2", "https://API.a.test:443/v1", "https://api.a.test/v1/"] {
            let (next, taken) = next_provider(&old, url(same), None);
            assert!(next.api_key == "key-a" && taken.is_none(), "{same}");
        }
        // Another model, and a key typed before the address.
        assert_eq!(next_provider(&old, Typed { model: Some("n".into()), ..Default::default() }, None).0.api_key, "key-a");
        assert_eq!(next_provider(&stored("", "key-a"), url("https://api.a.test/v1"), None).0.api_key, "key-a");
    }

    #[test]
    fn a_cleared_key_comes_back_only_with_its_server() {
        let gone = ClearedKey { server: "https://api.a.test".into(), key: "key-a".into() };
        let now = stored("https://api.typo.test/v1", "");
        assert_eq!(next_provider(&now, url("https://api.a.test/v1"), Some(&gone)).0.api_key, "key-a");
        assert_eq!(next_provider(&now, url("https://api.c.test/v1"), Some(&gone)).0.api_key, "");
        assert_eq!(next_provider(&now, url(""), Some(&gone)).0.api_key, "");
    }

    #[test]
    fn a_key_typed_with_the_address_is_for_it() {
        let typed = Typed { key: Some("key-b".into()), ..url("https://api.b.test/v1") };
        assert_eq!(next_provider(&stored("https://api.a.test/v1", "key-a"), typed, None).0.api_key, "key-b");
    }

    #[test]
    fn a_key_waits_for_the_address_it_was_typed_with() {
        let old = stored("https://api.a.test/v1", "key-a");
        // The address was refused; the model is stored, the key is not.
        let mut typed = Typed { key: Some("key-b".into()), model: Some("n".into()), ..Default::default() };
        assert!(typed.hold_key(true));
        let (next, taken) = next_provider(&old, typed, None);
        assert_eq!((next.base_url.as_str(), next.model.as_str(), next.api_key.as_str()), ("https://api.a.test/v1", "n", "key-a"));
        assert!(taken.is_none());
        // Then it is corrected: both are stored, and what is remembered for the old server is its own key.
        let mut typed = Typed { key: Some("key-b".into()), ..url("https://api.b.test/v1") };
        assert!(!typed.hold_key(false));
        let (next, taken) = next_provider(&next, typed, None);
        assert_eq!((next.base_url.as_str(), next.api_key.as_str()), ("https://api.b.test/v1", "key-b"));
        assert!(taken.is_some_and(|taken| taken.key == "key-a" && taken.server == "https://api.a.test"));
        assert!(!Typed::default().hold_key(true));
    }

    #[test]
    fn only_a_web_address_or_none_is_a_base_url() {
        for good in ["", "https://api.openai.com/v1", "http://localhost:11434/v1"] {
            assert_eq!(check_base_url(good), Ok(good.to_string()));
        }
        for bad in ["api.openai.com/v1", "ftp://a.test", "https://"] {
            assert!(check_base_url(bad).is_err(), "{bad}");
        }
    }
}
