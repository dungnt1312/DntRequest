//! HTML as plain text for the Preview tab: tags removed, scripts and styles dropped whole. Nothing
//! is loaded or executed.

const MAX_PREVIEW_BYTES: usize = 200 * 1024;
const HIDDEN: [&str; 5] = ["script", "style", "noscript", "template", "svg"];
const BLOCKS: [&str; 18] = ["p", "div", "br", "li", "ul", "ol", "tr", "table", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "header", "title"];

pub fn html_to_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = 0;
    while at < html.len() && out.len() < MAX_PREVIEW_BYTES {
        let rest = &html[at..];
        if rest.starts_with("<!--") {
            at += rest.find("-->").map_or(rest.len(), |end| end + 3);
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            let Some(end) = rest.find('>') else { break };
            let tag = &lower[at + 1..at + end];
            let closing = tag.starts_with('/');
            let name = tag.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
            at += end + 1;
            if !closing && HIDDEN.contains(&name) && !tag.ends_with('/') {
                let close = format!("</{name}");
                at = lower[at..].find(&close).map_or(html.len(), |found| at + found);
            } else if BLOCKS.contains(&name) {
                out.push('\n');
            } else if name == "td" || name == "th" {
                out.push(' ');
            }
        } else {
            // The first character is text even when it is a `<`; it may be several bytes long.
            let first = rest.chars().next().map_or(rest.len(), char::len_utf8);
            let next = rest[first..].find('<').map_or(rest.len(), |found| first + found);
            // Source line breaks are only spaces in HTML.
            out.extend(rest[..next].chars().map(|c| if c.is_whitespace() { ' ' } else { c }));
            at += next;
        }
    }
    tidy(&decode_entities(&out))
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest.find(';').filter(|end| *end <= 10).map(|end| (&rest[1..end], end + 1));
        let decoded = entity.and_then(|(name, used)| {
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, used))
        });
        let (c, used) = decoded.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[used..];
    }
    out.push_str(rest);
    out
}

/// One space between words, at most one empty line between blocks.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank = !out.is_empty();
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}
