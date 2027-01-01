//! A request rebuilt from a log entry, for the History list and "Send again". The log holds
//! masked values, so secrets come back as `{{names}}` and are filled from the environment again.

use crate::request_log_query::LogDetail;
use crate::request_model::{KeyValue, RequestBody, RequestDoc};
use crate::url_query_codec::split_url_query;

/// Headers the sender adds by itself.
const COMPUTED: [&str; 3] = ["content-length", "host", "content-type"];

pub fn doc_from_log(detail: &LogDetail) -> RequestDoc {
    let (url, params) = split_url_query(&detail.row.url);
    let headers = &detail.request_headers;
    let content_type = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone());
    let kept = |name: &str| !COMPUTED.iter().any(|c| name.eq_ignore_ascii_case(c));
    let body = match &detail.request_body {
        Some(text) if !text.is_empty() => RequestBody::Raw { content_type: content_type.unwrap_or_default(), text: text.clone() },
        _ => RequestBody::None,
    };
    RequestDoc {
        method: detail.row.method.clone(),
        url,
        params,
        headers: headers.iter().filter(|(k, _)| kept(k)).map(|(k, v)| KeyValue::new(k.clone(), v.clone())).collect(),
        body,
        ..RequestDoc::default()
    }
}

/// Why the logged request can't be sent as it was; `None` when it can.
pub fn resend_problem(detail: &LogDetail) -> Option<&'static str> {
    let has_body = detail.request_body.as_ref().is_some_and(|b| !b.is_empty());
    if detail.row.hook_count > 0 {
        Some("a hook changed it before it was sent")
    } else if detail.row.body_truncated && detail.row.request_bytes > crate::request_log_record::LOG_BODY_LIMIT as u64 {
        Some("its body was too large to be stored whole")
    } else if !has_body && detail.row.request_bytes > 0 {
        Some("its body was not captured")
    } else {
        None
    }
}
