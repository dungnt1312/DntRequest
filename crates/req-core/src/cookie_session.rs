//! The cookies of one send: what each URL of the redirect chain gets, and what the servers set on
//! the way. Values count as secrets: `mask_received` makes the new ones unreadable for agents and
//! the log.

use crate::app_paths::now_ms;
use crate::cookie_jar_rules::{StoredCookie, accept};
use crate::egress_guard::url_allowed;
use crate::secret_mask::SecretSet;
use reqwest::Url;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// `cookie:sid`, shown as `{{cookie:sid}}`.
pub(crate) fn mask_name(cookie: &str) -> String {
    format!("cookie:{cookie}")
}

/// A flag is no secret, and masking the word would mangle every JSON body.
pub(crate) fn add_cookie(mask: &mut SecretSet, name: &str, value: &str) {
    let value = value.trim_matches('"');
    if !matches!(value.to_ascii_lowercase().as_str(), "true" | "false" | "null" | "none") {
        mask.add_cookie(&mask_name(name), value);
    }
}

#[derive(Default)]
pub(crate) struct CookieSession {
    jar: Mutex<Vec<StoredCookie>>,
    received: Mutex<Vec<(Url, String)>>,
    /// Off = nothing is attached; what servers set is still collected for masking.
    attach: bool,
    /// For agents and schedules a cookie only goes back to who set it (`StoredCookie::returns_to`) or, like a secret, to
    /// these hosts, on every hop. `None` = the user's own send: back to its own domain, as in a browser.
    allowed_hosts: Option<Vec<String>>,
    /// A `Host` header of the request names another server than its URL, so nobody can tell who gets the cookie.
    other_host_named: bool,
    /// A proxy that is not trusted would read the cookies of a later hop.
    withheld: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CookieSession {
    pub fn new(jar: Vec<StoredCookie>, attach: bool, allowed_hosts: Option<Vec<String>>, other_host_named: bool) -> Self {
        Self { jar: Mutex::new(jar), received: Mutex::default(), attach, allowed_hosts, other_host_named, withheld: AtomicBool::new(false) }
    }

    /// Whether `cookie`, one of `matching`, may go to `url` only when that is an allowed host.
    pub fn needs_allowed_host(&self, cookie: &StoredCookie, url: &Url) -> bool {
        self.allowed_hosts.is_some() && (self.other_host_named || !cookie.returns_to(url))
    }

    /// Sends no cookie from here on.
    pub fn withhold(&self) {
        self.withheld.store(true, Ordering::Relaxed);
    }

    /// The jar's cookies that belong to `url`, whether or not they may go there; without those a
    /// hand-written header names.
    pub fn matching(&self, url: &Url, own: Option<&str>) -> Vec<StoredCookie> {
        if !self.attach || self.withheld.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let named = |name: &str| own.is_some_and(|own| own.split(';').any(|pair| pair.split('=').next().unwrap_or_default().trim() == name));
        let now = now_ms();
        let jar = lock(&self.jar);
        let mut found: Vec<&StoredCookie> = jar.iter().filter(|c| c.goes_to(url, now) && !named(&c.name)).collect();
        found.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        found.into_iter().cloned().collect()
    }

    /// The whole `Cookie` header for the wire; `None` when the jar adds nothing to `own`.
    pub fn header(&self, url: &Url, own: Option<&str>) -> Option<String> {
        let mut added = self.matching(url, own);
        if self.allowed_hosts.as_ref().is_some_and(|hosts| !url_allowed(url, hosts)) {
            added.retain(|cookie| !self.needs_allowed_host(cookie, url));
        }
        (!added.is_empty()).then(|| join(own, added.iter().map(|c| format!("{}={}", c.name, c.value))))
    }

    pub fn received(&self, url: &Url, headers: impl Iterator<Item = String>) {
        for header in headers {
            if self.attach && let Some(cookie) = StoredCookie::from_header(&header, url, now_ms()) {
                accept(&mut lock(&self.jar), cookie, now_ms());
            }
            lock(&self.received).push((url.clone(), header));
        }
    }

    pub fn mask_received(&self, mask: &mut SecretSet) {
        for (_, header) in lock(&self.received).iter() {
            if let Some((name, value)) = header.split(';').next().and_then(|pair| pair.split_once('=')) {
                add_cookie(mask, name.trim(), value.trim());
            }
        }
    }

    /// Name and value of every cookie the servers set, in the order they came.
    pub fn received_cookies(&self) -> Vec<(String, String)> {
        let pair = |header: &str| header.split(';').next().and_then(|pair| pair.split_once('=')).map(|(name, value)| (name.trim().to_string(), value.trim().to_string()));
        lock(&self.received).iter().filter_map(|(_, header)| pair(header)).collect()
    }

    /// What to keep, in the order it arrived.
    pub fn to_store(&self) -> Vec<(Url, String)> {
        if self.attach { lock(&self.received).clone() } else { Vec::new() }
    }
}

/// The same header with the names of `added` only; `own` is already masked.
pub(crate) fn header_with_names(own: Option<&str>, added: &[StoredCookie]) -> String {
    join(own, added.iter().map(|c| format!("{}={{{{{}}}}}", c.name, mask_name(&c.name))))
}

fn join(own: Option<&str>, added: impl Iterator<Item = String>) -> String {
    own.map(|own| own.trim().trim_end_matches(';').to_string()).filter(|own| !own.is_empty()).into_iter().chain(added).collect::<Vec<_>>().join("; ")
}
