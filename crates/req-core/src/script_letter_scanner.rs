//! Tells the code of a script from the texts and comments in it, for `script_review_text`: a letter that is not ASCII is
//! ordinary in a comment and odd in a name. A script can fool it, so nothing that must always be seen depends on it.

#[derive(Clone, Copy, PartialEq)]
enum Inside {
    Code,
    Quote(char),
    LineComment,
    Comment,
}

pub(crate) struct Scanner {
    /// `None` = the text is no script.
    inside: Option<Inside>,
    /// After a `\` in a quoted text.
    escaped: bool,
    before: char,
}

impl Scanner {
    pub fn of_script() -> Self {
        Self { inside: Some(Inside::Code), escaped: false, before: '\n' }
    }

    pub fn of_text() -> Self {
        Self { inside: None, ..Self::of_script() }
    }

    /// Goes over `c`; whether it is code.
    pub fn step(&mut self, c: char) -> bool {
        let Some(inside) = self.inside else { return false };
        let pair = (std::mem::replace(&mut self.before, c), c);
        let next = match inside {
            Inside::Code => match pair {
                ('/', '/') => Inside::LineComment,
                ('/', '*') => Inside::Comment,
                (_, '"' | '\'' | '`') => Inside::Quote(c),
                _ => Inside::Code,
            },
            Inside::Quote(_) if std::mem::take(&mut self.escaped) => inside,
            Inside::Quote(_) if c == '\\' => {
                self.escaped = true;
                inside
            }
            Inside::Quote(quote) if c == quote || (c == '\n' && quote != '`') => Inside::Code,
            Inside::LineComment if c == '\n' => Inside::Code,
            Inside::Comment if pair == ('*', '/') => Inside::Code,
            other => other,
        };
        // `/*/` does not end the comment it begins, nor does `*/` begin another with what follows.
        if next != inside && c != '\n' {
            self.before = ' ';
        }
        self.inside = Some(next);
        inside == Inside::Code
    }
}

#[cfg(test)]
mod tests {
    use super::Scanner;

    /// `c` where code is, `.` where a text or comment is.
    fn scanned(text: &str) -> String {
        let mut scanner = Scanner::of_script();
        text.chars().map(|c| if scanner.step(c) { 'c' } else { '.' }).collect()
    }

    #[test]
    fn texts_and_comments_are_told_from_code() {
        assert_eq!(scanned("a//b\nc"), "ccc..c");
        assert_eq!(scanned("/*/a*/b"), "cc....c");
        assert_eq!(scanned("'a\\'b'c"), "c.....c");
        assert_eq!(scanned("\"a\nb`\nc`d"), "c..cc...c", "only a template goes on after a line");
    }
}
