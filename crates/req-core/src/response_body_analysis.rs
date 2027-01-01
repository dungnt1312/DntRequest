//! What kind of body came back, and the texts the response views show. Reads and parses the whole
//! body, so call it off the UI thread.

use crate::http_response_data::{ResponseData, indent_json};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyShape {
    Empty,
    Json,
    Html,
    Svg,
    Image(ImageKind),
    Text,
    Binary,
}

#[derive(Clone)]
pub struct AnalyzedBody {
    pub shape: BodyShape,
    /// The body as sent, when it is text.
    pub raw: Arc<str>,
    /// Indented JSON; the same as `raw` for other text.
    pub pretty: Arc<str>,
    pub json: Option<Arc<Value>>,
    /// The declared charset the text was decoded from; `None` for UTF-8.
    pub charset: Option<String>,
}

/// An image by its first bytes (servers mislabel them often enough).
pub fn image_kind(body: &[u8]) -> Option<ImageKind> {
    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageKind::Png)
    } else if body.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(ImageKind::Jpeg)
    } else if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") {
        Some(ImageKind::Gif)
    } else if body.len() > 12 && body.starts_with(b"RIFF") && &body[8..12] == b"WEBP" {
        Some(ImageKind::Webp)
    } else {
        None
    }
}

pub fn analyze_body(response: &ResponseData) -> std::io::Result<AnalyzedBody> {
    let empty: Arc<str> = Arc::from("");
    let plain = |shape| AnalyzedBody { shape, raw: empty.clone(), pretty: empty.clone(), json: None, charset: None };
    if response.body_len() == 0 {
        return Ok(plain(BodyShape::Empty));
    }
    if let Some(kind) = image_kind(&response.body) {
        return Ok(plain(BodyShape::Image(kind)));
    }
    let bytes = response.full_body()?;
    let Some(body) = response.text_of(&bytes, true) else { return Ok(plain(BodyShape::Binary)) };
    let text = body.text.as_ref();
    // A zero byte is valid UTF-8 but no text viewer can show it.
    if text.contains('\0') {
        return Ok(plain(BodyShape::Binary));
    }
    let raw: Arc<str> = Arc::from(text);
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    let json = serde_json::from_str::<Value>(trimmed).ok().map(Arc::new);
    let content_type = response.content_type().unwrap_or_default();
    let shape = if json.is_some() {
        BodyShape::Json
    } else if content_type.contains("svg") {
        BodyShape::Svg
    } else if content_type.contains("html") {
        BodyShape::Html
    } else {
        BodyShape::Text
    };
    // Re-indented from the text, so key order and long numbers stay as sent.
    let pretty = if json.is_some() { Arc::from(indent_json(trimmed)) } else { raw.clone() };
    Ok(AnalyzedBody { shape, raw, pretty, json, charset: body.charset })
}
