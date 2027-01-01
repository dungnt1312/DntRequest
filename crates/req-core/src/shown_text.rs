//! The one way text of an agent, a server or a workspace file gets into a question, a row of Approvals or the
//! activity log: one line, without anything that hides, reorders or breaks it, cut with a mark. And the name of
//! a host as the wire has it, since letters of another alphabet look the same.

/// Characters nobody sees: direction marks, joiners, blank letters, variation selectors and tags.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

fn cut(mut chars: impl Iterator<Item = char>, max_chars: usize) -> String {
    let text: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() { format!("{text}... (shortened)") } else { text }
}

/// Line breaks and invisible marks could fake a line of a question. White space becomes one space.
pub fn one_line(text: &str, max_chars: usize) -> String {
    let mut pending = false;
    let mut started = false;
    let clean = text.chars().filter(|c| !is_invisible(*c)).flat_map(|c| {
        if c.is_whitespace() || c.is_control() {
            pending = started;
            return [None, None];
        }
        started = true;
        [std::mem::take(&mut pending).then_some(' '), Some(c)]
    });
    cut(clean.flatten(), max_chars)
}

/// A line of a body or of a diff, where the spaces mean something.
pub(crate) fn spaced_line(text: &str, max_chars: usize) -> String {
    let space = |c: char| if c.is_control() || c.is_whitespace() { ' ' } else { c };
    cut(text.chars().filter(|c| !is_invisible(*c)).map(space), max_chars)
}

/// A remark behind the wire name of `written`, a host as somebody typed it; `None` when that is plain ASCII.
pub(crate) fn host_remark(written: &str) -> Option<String> {
    if written.is_ascii() {
        return None;
    }
    // Greek, Cyrillic, Armenian, Cherokee, and Latin letters in other shapes.
    let doubles = |c: char| matches!(c, '\u{370}'..='\u{58f}' | '\u{13a0}'..='\u{13ff}' | '\u{1d00}'..='\u{1dbf}' | '\u{ff00}'..='\u{ff5e}');
    let warning = if written.chars().any(doubles) { ", may be a look-alike of another name" } else { "" };
    Some(format!(" (written \"{}\"{warning})", one_line(written, 80)))
}

#[cfg(test)]
mod tests {
    use super::{host_remark, one_line, spaced_line};

    #[test]
    fn a_diff_line_keeps_its_indent_and_a_question_line_does_not() {
        assert_eq!(spaced_line("\t  \"a\u{202e}\": 1", 20), "   \"a\": 1");
        assert_eq!(one_line("\t  \"a\":\r\n 1 ", 20), "\"a\": 1");
        assert_eq!((one_line("abcd", 4), one_line("abcde", 4)), ("abcd".into(), "abcd... (shortened)".into()));
    }

    #[test]
    fn only_letters_that_have_a_double_are_a_warning() {
        assert_eq!(host_remark("api.test"), None);
        assert!(host_remark("\u{430}pi.test").unwrap().contains("look-alike"));
        assert!(!host_remark("m\u{fc}nchen.test").unwrap().contains("look-alike"));
    }
}
