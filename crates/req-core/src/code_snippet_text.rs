//! String literals of the languages code snippets are written in: one function per language, and the
//! only place where text of a request turns into code. Whatever the text holds, the literal is one
//! literal and means exactly that text. Characters that a terminal, a parser or an eye would take for
//! something else (control characters, line separators, text direction marks) are written as escapes.

/// Not a control character for Rust, but not something to print into source code either.
fn is_unsafe(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// May stand in a literal of several lines.
fn is_plain_or_break(c: char) -> bool {
    matches!(c, '\n' | '\t') || !is_unsafe(c)
}

/// JSON's escapes are also those of JavaScript, Python and Go.
pub(crate) fn quoted(text: &str) -> String {
    let json = serde_json::Value::from(text).to_string();
    // JSON itself leaves everything above U+001F as it is.
    json.chars().map(|c| if is_unsafe(c) { format!("\\u{:04x}", c as u32) } else { c.to_string() }).collect()
}

/// The inside of a literal over several lines: `special` characters get a backslash.
fn escaped(text: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push('\n'),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if is_unsafe(c) => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => {
                if special.contains(&c) {
                    out.push('\\');
                }
                out.push(c);
            }
        }
    }
    out
}

/// A body of several lines stays readable in a template literal.
pub(crate) fn javascript(text: &str) -> String {
    if text.contains('\n') { format!("`{}`", escaped(text, &['\\', '`']).replace("${", "\\${")) } else { quoted(text) }
}

pub(crate) fn python(text: &str) -> String {
    if text.contains('\n') { format!("\"\"\"{}\"\"\"", escaped(text, &['\\', '"'])) } else { quoted(text) }
}

/// Go's raw strings have no escapes at all, and drop carriage returns.
pub(crate) fn go(text: &str) -> String {
    if text.contains('\n') && !text.contains('`') && text.chars().all(is_plain_or_break) { format!("`{text}`") } else { quoted(text) }
}

pub(crate) fn rust(text: &str) -> String {
    if !text.contains('\n') || !text.chars().all(is_plain_or_break) {
        return format!("{text:?}");
    }
    let mut hashes = "#".to_string();
    while text.contains(&format!("\"{hashes}")) {
        hashes.push('#');
    }
    format!("r{hashes}\"{text}\"{hashes}")
}

/// For bash: single quotes, or `$'...'` with everything special escaped when the text has control
/// characters, so that the command stays on one line. There a quote and `!` are written as numbers:
/// the history expansion of an interactive shell does not know that `\'` does not end the string.
pub(crate) fn bash(text: &str) -> String {
    if !text.chars().any(char::is_control) {
        return format!("'{}'", text.replace('\'', r"'\''"));
    }
    let mut out = String::from("$'");
    for c in text.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\x27"),
            '!' => out.push_str(r"\x21"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// PowerShell ends a single-quoted string at any of these.
const POWERSHELL_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];

/// White space to any .NET version. One that is none to Windows PowerShell only costs a slash.
fn may_be_quoted(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{180e}' | '\u{200b}' | '\u{feff}')
}

/// The string `text` means to PowerShell: single quotes, each quote doubled; other characters than
/// printable ones are added by number.
fn powershell_string(text: &str) -> String {
    let mut out = String::from("'");
    let mut in_parts = false;
    for c in text.chars() {
        if c != '\n' && is_unsafe(c) {
            out.push_str(&format!("' + [char]0x{:02x} + '", c as u32));
            in_parts = true;
            continue;
        }
        if POWERSHELL_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    // Without a rest there is nothing to add.
    let out = out.strip_suffix(" + ''").unwrap_or(&out);
    if in_parts { format!("({out})") } else { out.to_string() }
}

/// For PowerShell calling a program: `\"` for each quote, because PowerShell passes the text on
/// unescaped.
pub(crate) fn powershell_argument(text: &str) -> String {
    if text.is_empty() {
        // An empty argument is dropped, and the next one would take its place.
        return "'\"\"'".into();
    }
    let mut out = String::new();
    let mut slashes = 0;
    for c in text.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // Slashes before a quote count double to the program that splits the line again.
                out.push_str(&"\\".repeat(slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    if text.contains(may_be_quoted) {
        // PowerShell puts quotes around it; a slash at the end would escape the closing one.
        out.push_str(&"\\".repeat(slashes));
    }
    powershell_string(&out)
}

#[cfg(test)]
#[path = "code_snippet_text_tests.rs"]
mod tests;
