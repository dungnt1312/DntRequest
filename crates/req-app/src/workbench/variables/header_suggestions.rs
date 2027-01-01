//! Common header names and values offered while typing in the Headers table.

pub(super) const HEADER_NAMES: [&str; 22] = [
    "Accept",
    "Accept-Encoding",
    "Accept-Language",
    "Authorization",
    "Cache-Control",
    "Connection",
    "Content-Disposition",
    "Content-Length",
    "Content-Type",
    "Cookie",
    "Host",
    "If-Match",
    "If-Modified-Since",
    "If-None-Match",
    "Origin",
    "Referer",
    "User-Agent",
    "X-API-Key",
    "X-Correlation-ID",
    "X-Forwarded-For",
    "X-Request-ID",
    "X-Requested-With",
];

pub(super) fn header_values(name: &str) -> &'static [&'static str] {
    match name.trim().to_ascii_lowercase().as_str() {
        "content-type" => &["application/json", "application/x-www-form-urlencoded", "multipart/form-data", "application/xml", "text/plain", "text/html", "application/octet-stream"],
        "accept" => &["application/json", "*/*", "application/xml", "text/html", "text/plain"],
        "authorization" => &["Bearer ", "Basic "],
        "cache-control" => &["no-cache", "no-store", "max-age=0"],
        "accept-encoding" => &["gzip, br", "gzip", "identity"],
        "connection" => &["keep-alive", "close"],
        "accept-language" => &["en-US", "en", "vi"],
        "x-requested-with" => &["XMLHttpRequest"],
        _ => &[],
    }
}
