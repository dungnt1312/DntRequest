//! Reads one `Set-Cookie` header value for the Cookies tab.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetCookie {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub expires: Option<String>,
    pub max_age: Option<String>,
    pub same_site: Option<String>,
    pub secure: bool,
    pub http_only: bool,
}

/// `None` when there is no `name=value` pair at the start.
pub fn parse_set_cookie(header: &str) -> Option<SetCookie> {
    let mut parts = header.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    if name.trim().is_empty() {
        return None;
    }
    let mut cookie = SetCookie { name: name.trim().to_string(), value: value.trim().trim_matches('"').to_string(), ..Default::default() };
    for part in parts {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        let value = || Some(value.trim().to_string());
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" => cookie.domain = value(),
            "path" => cookie.path = value(),
            "expires" => cookie.expires = value(),
            "max-age" => cookie.max_age = value(),
            "samesite" => cookie.same_site = value(),
            "secure" => cookie.secure = true,
            "httponly" => cookie.http_only = true,
            _ => {}
        }
    }
    Some(cookie)
}
