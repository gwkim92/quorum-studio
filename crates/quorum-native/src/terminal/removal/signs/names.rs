//! A program whose name the shell puts together from values. Only the plain
//! ways to do so are known here: a text can always make one that nobody sees.
use super::{super::text, base, has_a_sign, is_name, sets_a_value};

/// Words in front of the name of a program.
const BEFORE: [&str; 19] = [
    "if", "elif", "while", "until", "do", "then", "else", "!", "{", "xargs", "sudo", "doas", "env",
    "exec", "command", "builtin", "time", "nohup", "nice",
];
/// Stands for a value. No text of a command has this sign.
const VALUE: char = '\0';
/// Beyond this nobody reads a command inside of a command.
const DEEPEST: usize = 8;

pub(super) fn puts_one_together(text: &str) -> bool {
    if !text.contains(['$', '`']) {
        return false;
    }
    let read = text::read(text);
    // The text itself has set these values.
    let filled_in = |command: &text::Command| {
        let words: Vec<&str> = command.words.iter().map(|w| w.text.as_str()).collect();
        has_a_sign(&words.join(" "))
    };
    !read.values.is_empty() && read.commands.iter().any(filled_in)
        || read.rest.is_some_and(|(_, rest)| makes_a_name(rest, 0))
}

/// Whether a command starts with a value beside other characters. The name of
/// the program is certain if only its folder is a value.
fn makes_a_name(text: &str, depth: usize) -> bool {
    let mut plain = Plain::default();
    plain.read(text);
    let made = |command: &str| {
        let before = |word: &&str| BEFORE.contains(word) || sets_a_value(word);
        let name = command.split_whitespace().find(|word| !before(word));
        name.is_some_and(|name| base(name).contains(VALUE) && name.chars().count() > 1)
    };
    let mut commands = plain.text.split([';', '&', '|', '(', ')', '\n', '\r']);
    commands.any(made)
        || !plain.inner.is_empty() && depth == DEEPEST
        || plain.inner.iter().any(|text| makes_a_name(text, depth + 1))
}

/// A text with one sign for each value and without what is in its quotes.
#[derive(Default)]
struct Plain<'a> {
    text: String,
    /// The commands of which a value is what they print.
    inner: Vec<&'a str>,
    /// The names that end the lines below this one, which are no commands.
    lines: Vec<&'a str>,
}

impl<'a> Plain<'a> {
    fn read(&mut self, text: &'a str) {
        let mut rest = text;
        let mut quoted = false;
        while let Some(c) = rest.chars().next() {
            let after = &rest[c.len_utf8()..];
            let starts = !quoted && self.text.chars().next_back().is_none_or(is_an_end);
            rest = match c {
                '\\' => {
                    let next = after.chars().next();
                    self.text
                        .push_str(if next == Some('\n') { "" } else { "_" });
                    &after[next.map_or(0, char::len_utf8)..]
                }
                '"' => {
                    quoted = !quoted;
                    after
                }
                '\'' if !quoted => self.skips(after, "'"),
                '`' => {
                    let (inner, after) = after.split_once('`').unwrap_or((after, ""));
                    self.inner.push(inner);
                    self.text.push(VALUE);
                    after
                }
                '$' => self.value(after),
                '#' if starts => &after[after.find('\n').unwrap_or(after.len())..],
                '(' if !quoted && after.starts_with('(') => self.skips(after, "))"),
                // The values of a list.
                '(' if !quoted && self.text.ends_with('=') => self.skips(after, ")"),
                '[' if starts && after.starts_with("[ ") => self.skips(after, "]]"),
                '<' if !quoted && after.starts_with("<<") => &after[2..],
                '<' if !quoted && after.starts_with('<') => self.waits(&after[1..]),
                '\n' if !quoted => {
                    self.text.push(c);
                    self.lines(after)
                }
                c => {
                    self.text.push(if quoted && is_an_end(c) { '_' } else { c });
                    after
                }
            };
        }
    }

    fn skips(&mut self, rest: &'a str, end: &str) -> &'a str {
        self.text.push('_');
        rest.split_once(end).map_or("", |(_, rest)| rest)
    }

    /// What stands behind `$`.
    fn value(&mut self, rest: &'a str) -> &'a str {
        let first = rest.chars().next().unwrap_or(' ');
        let (inner, after) = match first {
            '(' => between(&rest[1..], '(', ')'),
            '{' => between(&rest[1..], '{', '}'),
            '\'' => return self.skips(&rest[1..], "'"),
            _ if is_name(first) && !first.is_ascii_digit() => {
                let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
                ("", &rest[end..])
            }
            _ if first.is_ascii_digit() || "@*#?-$!".contains(first) => ("", &rest[1..]),
            _ => {
                self.text.push('_');
                return rest;
            }
        };
        // Two brackets are for a number.
        if first == '(' && !inner.starts_with('(') {
            self.inner.push(inner);
        }
        self.text.push(VALUE);
        after
    }

    /// The name behind `<<`
    fn waits(&mut self, rest: &'a str) -> &'a str {
        let rest = rest.strip_prefix('-').unwrap_or(rest);
        let rest = rest.trim_start_matches([' ', '\t', '\'', '"', '\\']);
        let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
        self.lines.push(&rest[..end]);
        rest[end..].trim_start_matches(['\'', '"'])
    }

    fn lines(&mut self, rest: &'a str) -> &'a str {
        let mut rest = rest;
        for name in std::mem::take(&mut self.lines) {
            let mut end = rest.len();
            let mut at = 0;
            for line in rest.split_inclusive('\n') {
                at += line.len();
                if line.trim() == name {
                    end = at;
                    break;
                }
            }
            rest = &rest[end..];
        }
        rest
    }
}

fn is_an_end(c: char) -> bool {
    c.is_whitespace() || ";&|()".contains(c)
}

/// The text up to the bracket that closes this one, and what is behind it.
fn between(text: &str, open: char, close: char) -> (&str, &str) {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                return (&text[..at], &text[at + 1..]);
            }
            depth -= 1;
        }
    }
    (text, "")
}
