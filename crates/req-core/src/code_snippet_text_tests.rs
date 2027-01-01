//! Round trips of hostile text through each quoting function: a small reader per language, written
//! from the language's rules and not from the code under test, takes the literal apart again. It
//! panics when the literal ends early, so "the rest" can never become code.

use super::{bash, go, javascript, powershell_argument, python, quoted, rust};
use std::iter::Peekable;
use std::str::Chars;

type Input<'a> = Peekable<Chars<'a>>;

/// Pieces that mean something to one of the languages, put together at random.
const PIECES: [&str; 48] = [
    "'", "\"", "`", "\\", "\\\\", "$(", ")", "${", "}", "$", "%", "%PATH%", "!", "^", "#", "//", "/*", "*/", "\n", "\r", "\r\n", "\t", "\u{0}", "\u{1b}", "\u{3}", "\u{7f}", "\u{85}", "\u{2018}", "\u{2019}", "\u{201a}",
    "\u{201b}", "\u{201c}", "\u{2028}", "\u{2029}", "\u{202e}", "\u{feff}", "\u{180e}", "\u{a0}", "EOF", "'@", "@\"", "\"\"\"", "\"#", "\"##", " ", "x", "1", "\u{1f600}",
];

/// xorshift: the same texts on every run.
fn texts() -> Vec<String> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let mut all: Vec<String> = PIECES.iter().map(|p| p.to_string()).collect();
    all.extend(PIECES.iter().flat_map(|a| PIECES.iter().map(move |b| format!("{a}{b}"))));
    all.extend((0..20_000).map(|_| (0..next(12) + 1).map(|_| PIECES[next(PIECES.len())]).collect::<String>()));
    all
}

fn hex(input: &mut Input, digits: usize) -> char {
    let code: String = (0..digits).map(|_| input.next().expect("escape")).collect();
    char::from_u32(u32::from_str_radix(&code, 16).expect("hex digits")).expect("a character")
}

/// The escapes JavaScript, Python and Go have in common, after the backslash.
fn escape(input: &mut Input) -> char {
    match input.next().expect("escape") {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'b' => '\u{8}',
        'f' => '\u{c}',
        'u' => hex(input, 4),
        c @ ('\\' | '"' | '`' | '$') => c,
        c => panic!("unknown escape {c}"),
    }
}

/// A `"..."` literal on one line.
fn double_quoted(literal: &str) -> String {
    let mut input = literal.chars().peekable();
    assert_eq!(input.next(), Some('"'));
    let mut out = String::new();
    loop {
        match input.next().expect("the string does not end") {
            '"' => break,
            '\\' => out.push(escape(&mut input)),
            c => {
                assert!(!c.is_control() && !"\u{2028}\u{2029}\u{202e}\u{feff}".contains(c), "{c:?} written out in {literal}");
                out.push(c);
            }
        }
    }
    assert_eq!(input.next(), None, "text after the end of {literal}");
    out
}

/// Text between `mark`s that may hold line breaks.
fn long_literal(literal: &str, mark: &str) -> String {
    let inside = literal.strip_prefix(mark).unwrap();
    let mut input = inside.chars().peekable();
    let mut out = String::new();
    loop {
        let rest: String = input.clone().take(mark.len()).collect();
        if rest == mark {
            assert_eq!(input.count(), mark.len(), "text after the end of {literal}");
            return out;
        }
        assert!(!(mark == "`" && rest == "$"  && input.clone().nth(1) == Some('{')), "an expression in {literal}");
        match input.next().expect("the string does not end") {
            '\\' => out.push(escape(&mut input)),
            c => {
                assert!(c == '\n' || !c.is_control());
                out.push(c);
            }
        }
    }
}

fn read_python(literal: &str) -> String {
    if literal.starts_with("\"\"\"") { long_literal(literal, "\"\"\"") } else { double_quoted(literal) }
}

fn read_javascript(literal: &str) -> String {
    if literal.starts_with('`') { long_literal(literal, "`") } else { double_quoted(literal) }
}

fn read_go(literal: &str) -> String {
    let Some(raw) = literal.strip_prefix('`') else { return double_quoted(literal) };
    let (inside, rest) = raw.split_once('`').expect("the string does not end");
    assert_eq!(rest, "");
    // What the compiler would drop or refuse.
    assert!(!inside.contains(['\r', '\0', '\u{feff}']), "{literal}");
    inside.to_string()
}

fn read_rust(literal: &str) -> String {
    if let Some(raw) = literal.strip_prefix('r') {
        let hashes: String = raw.chars().take_while(|c| *c == '#').collect();
        let (inside, rest) = raw[hashes.len()..].strip_prefix('"').unwrap().split_once(&format!("\"{hashes}")).expect("the string does not end");
        assert_eq!(rest, "", "text after the end of {literal}");
        assert!(!inside.contains(['\r', '\u{202e}']), "{literal}");
        return inside.to_string();
    }
    let mut input = literal.chars().peekable();
    assert_eq!(input.next(), Some('"'));
    let mut out = String::new();
    loop {
        match input.next().expect("the string does not end") {
            '"' => break,
            '\\' => out.push(match input.next().unwrap() {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '0' => '\0',
                'u' => {
                    assert_eq!(input.next(), Some('{'));
                    let code: String = input.by_ref().take_while(|c| *c != '}').collect();
                    char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap()
                }
                c @ ('\\' | '"' | '\'') => c,
                c => panic!("unknown escape {c}"),
            }),
            c => out.push(c),
        }
    }
    assert_eq!(input.next(), None, "text after the end of {literal}");
    out
}

/// One word of bash made of `'...'`, `$'...'` and backslashed characters.
fn read_bash(word: &str) -> String {
    let mut input = word.chars().peekable();
    let mut out = String::new();
    while let Some(c) = input.next() {
        match c {
            '\'' => loop {
                match input.next().expect("the string does not end") {
                    '\'' => break,
                    c => out.push(c),
                }
            },
            '\\' => out.push(input.next().unwrap()),
            '$' => {
                assert_eq!(input.next(), Some('\''), "an expansion in {word}");
                loop {
                    match input.next().expect("the string does not end") {
                        '\'' => break,
                        '\\' => out.push(match input.next().unwrap() {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            '\\' => '\\',
                            'x' => hex(&mut input, 2),
                            'u' => hex(&mut input, 4),
                            c => panic!("unknown escape {c}"),
                        }),
                        // History expansion of an interactive shell loses count of quotes here.
                        c => {
                            assert!(!c.is_control() && c != '!', "{word}");
                            out.push(c);
                        }
                    }
                }
            }
            c => panic!("{c:?} outside of quotes in {word}"),
        }
    }
    out
}

fn powershell_quote(c: char) -> bool {
    matches!(c, '\'' | '\u{2018}'..='\u{201b}')
}

/// `'...'`, or `('...' + [char]0x1b + ...)`.
fn read_powershell(literal: &str) -> String {
    let inside = literal.strip_prefix('(').map_or(literal, |rest| rest.strip_suffix(')').expect("no closing bracket"));
    let mut input = inside.chars().peekable();
    let mut out = String::new();
    loop {
        match input.next().expect("an operand is missing") {
            c if powershell_quote(c) => loop {
                let c = input.next().expect("the string does not end");
                if powershell_quote(c) && input.next_if(|c| powershell_quote(*c)).is_none() {
                    break;
                }
                assert!(c == '\n' || !c.is_control(), "{c:?} written out in {literal}");
                out.push(c);
            },
            '[' => {
                let number: String = std::iter::from_fn(|| input.next_if(|c| *c != ' ')).collect();
                let number = number.strip_prefix("char]0x").expect("a character");
                out.push(char::from_u32(u32::from_str_radix(number, 16).unwrap()).unwrap());
            }
            c => panic!("{c:?} outside of quotes in {literal}"),
        }
        if input.peek().is_none() {
            return out;
        }
        assert!(literal.starts_with('(') && input.by_ref().take(3).collect::<String>() == " + ", "text after the end of {literal}");
    }
}

/// What a program gets: PowerShell puts quotes around an argument with white space in it
/// (`also_white` for versions that count more characters), the C runtime takes the line apart.
fn as_program_argument(argument: &str, also_white: &[char]) -> String {
    let quote = argument.contains(|c: char| c.is_whitespace() || also_white.contains(&c));
    let line = if quote { format!("\"{argument}\" next") } else { format!("{argument} next") };
    let (mut out, mut in_quotes, mut slashes) = (String::new(), false, 0);
    let mut rest = line.chars();
    for c in rest.by_ref() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes / 2));
                if slashes % 2 == 1 { out.push('"') } else { in_quotes = !in_quotes }
                slashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
                if matches!(c, ' ' | '\t') && !in_quotes {
                    break;
                }
                out.push(c);
            }
        }
    }
    assert_eq!(rest.as_str(), "next", "the argument runs into the next one: {line}");
    out
}

#[test]
fn every_literal_means_exactly_the_text() {
    for text in texts() {
        assert_eq!(double_quoted(&quoted(&text)), text);
        assert_eq!(read_javascript(&javascript(&text)), text, "JavaScript");
        assert_eq!(read_python(&python(&text)), text, "Python");
        assert_eq!(read_go(&go(&text)), text, "Go");
        assert_eq!(read_rust(&rust(&text)), text, "Rust");
        assert_eq!(read_bash(&bash(&text)), text, "bash");
    }
}

#[test]
fn a_powershell_argument_reaches_the_program_unchanged() {
    assert_eq!(as_program_argument(&read_powershell(&powershell_argument("")), &[]), "");
    for text in texts() {
        let argument = read_powershell(&powershell_argument(&text));
        // Whether U+180E is white space depends on the .NET version. Where it is not, a slash too many
        // may arrive at the end, which changes the text but ends no argument.
        assert_eq!(as_program_argument(&argument, &['\u{180e}']).trim_end_matches('\\'), text.trim_end_matches('\\'), "{argument}");
        if !text.contains(['\u{180e}', '\u{feff}']) {
            assert_eq!(as_program_argument(&argument, &[]), text, "{argument}");
        }
    }
}

/// The same texts as Windows PowerShell itself reads them. Only prints; starts no program.
#[cfg(windows)]
#[test]
fn windows_powershell_reads_the_same_strings() {
    let texts: Vec<String> = texts().into_iter().step_by(9).filter(|t| !t.contains('\r') || !t.contains('\n')).collect();
    let file = std::env::temp_dir().join(format!("req-quoting-{}.ps1", std::process::id()));
    let mut script = String::from("\u{feff}[Console]::OutputEncoding = [Text.Encoding]::ASCII\n");
    for text in &texts {
        script.push_str(&format!("[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes({}))\n", powershell_argument(text)));
    }
    std::fs::write(&file, script).unwrap();
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&file).output().unwrap();
    let _ = std::fs::remove_file(&file);
    let lines: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
    assert_eq!(lines.len(), texts.len(), "{}", String::from_utf8_lossy(&out.stderr));
    for (line, text) in lines.iter().zip(&texts) {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(line).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), read_powershell(&powershell_argument(text)), "{text:?}");
    }
}
