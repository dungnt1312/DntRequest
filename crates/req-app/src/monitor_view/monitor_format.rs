//! How the Monitor view writes times, sizes, durations and callers, and which colour each gets.

use crate::design_tokens::tokens;
use gpui_kit::*;
use req_core::caller_policy::mcp_agent_text;
use time::{OffsetDateTime, UtcOffset};

/// Caller ids as the log stores them, in chart stacking order, with their shown names.
pub const CALLERS: [(&str, &str); 4] = [("user", "You"), ("chat", "AI chat"), ("mcp", "MCP agents"), ("schedule", "Schedule")];

pub fn caller_label(caller: &str) -> &str {
    CALLERS.iter().find(|(id, _)| *id == caller).map_or(caller, |(_, label)| label)
}

/// Who sent a logged request; `detail` is the name an MCP agent gives itself, or what else is known.
pub fn caller_text(caller: &str, detail: Option<&str>) -> String {
    match (caller, detail) {
        ("mcp", _) => mcp_agent_text(detail),
        (_, Some(detail)) => format!("{} ({detail})", caller_label(caller)),
        (_, None) => caller_label(caller).to_string(),
    }
}

/// One colour per entry of [`CALLERS`].
pub fn caller_colors(cx: &App) -> [Hsla; 4] {
    let tk = tokens(cx);
    [tk.fb_blue, tk.method_put, tk.warning, tk.text_secondary]
}

pub fn caller_color(caller: &str, cx: &App) -> Hsla {
    let index = CALLERS.iter().position(|(id, _)| *id == caller).unwrap_or(3);
    caller_colors(cx)[index]
}

pub fn method_color(method: &str, cx: &App) -> Hsla {
    let tk = tokens(cx);
    match method {
        "GET" => tk.success,
        "POST" => tk.warning,
        "PUT" | "PATCH" => tk.method_put,
        "DELETE" => tk.danger,
        _ => tk.accent_text,
    }
}

fn local(ms: u64) -> OffsetDateTime {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).unwrap_or(OffsetDateTime::UNIX_EPOCH).to_offset(offset)
}

/// "14:03"
pub fn clock(ms: u64) -> String {
    let t = local(ms);
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// "12-27"
pub fn month_day(ms: u64) -> String {
    let t = local(ms);
    format!("{:02}-{:02}", u8::from(t.month()), t.day())
}

/// "14:03:09" today, "12-27 14:03" on another day.
pub fn row_time(ms: u64, now: u64) -> String {
    if month_day(ms) == month_day(now) { format!("{}:{:02}", clock(ms), local(ms).second()) } else { format!("{} {}", month_day(ms), clock(ms)) }
}

pub fn duration(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms} ms"),
        1000..=59_999 => format!("{:.1} s", ms as f64 / 1000.),
        _ => format!("{} min {} s", ms / 60_000, ms % 60_000 / 1000),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

/// 1234567 -> "1,234,567".
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Text and colour of a row's status chip.
pub fn status_chip(status: Option<u16>, outcome: &str, cx: &App) -> (String, Hsla) {
    let tk = tokens(cx);
    match (outcome, status) {
        ("blocked", _) => ("blocked".into(), tk.warning),
        ("denied", _) => ("denied".into(), tk.danger),
        ("cancelled", _) => ("cancelled".into(), tk.text_secondary),
        (_, Some(code)) => {
            let color = match code {
                200..=299 => tk.success,
                300..=399 => tk.accent_text,
                400..=499 => tk.warning,
                _ => tk.danger,
            };
            (code.to_string(), color)
        }
        _ => ("error".into(), tk.danger),
    }
}

#[cfg(test)]
mod tests {
    use super::{count, duration, size};

    #[test]
    fn numbers_read_well() {
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(999), "999");
        assert_eq!((duration(980).as_str(), duration(1500).as_str(), duration(125_000).as_str()), ("980 ms", "1.5 s", "2 min 5 s"));
        assert_eq!((size(12).as_str(), size(2048).as_str()), ("12 B", "2.0 KB"));
    }
}
