//! The code of a small program in words and signs.
use super::super::roles::Language;
use super::parts::{Parts, Text};

#[derive(Clone, Copy)]
pub(super) enum Token<'a> {
    Word(&'a str),
    Text(&'a Text),
    Number,
    Sign(char),
    /// The end of a line that can end a statement
    Line,
}

/// Signs beside the end of a line with which JavaScript goes on.
const GOES_ON: &str = "+*/%?:|&,=.([";

pub(super) struct Tokens<'a> {
    all: Vec<Token<'a>>,
    /// The other one of each pair of brackets
    partners: Vec<usize>,
    /// The bracket around each token
    outer: Vec<Option<usize>>,
}

impl<'a> Tokens<'a> {
    pub(super) fn of(parts: &'a Parts, language: Language) -> Self {
        let mut all = Vec::new();
        let mut texts = parts.texts.iter();
        let mut open = Vec::new();
        let mut rest = parts.code.as_str();
        while let Some(sign) = rest.chars().next() {
            let starts = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
            let mut length = sign.len_utf8();
            let token = match sign {
                '"' => texts.next().map(Token::Text),
                '\n' if !matches!(open.last(), Some('(' | '[')) => Some(Token::Line),
                '\\' if rest[1..].starts_with('\n') => {
                    length = 2;
                    None
                }
                // `@names` in Perl and Ruby
                _ if starts(sign) || sign == '@' && language == Language::General => {
                    let number = sign.is_ascii_digit();
                    let inside = |c: char| starts(c) || c == if number { '.' } else { '@' };
                    let end = rest[length..].find(|c| !inside(c));
                    length = end.map_or(rest.len(), |end| end + length);
                    Some(match number {
                        true => Token::Number,
                        false => Token::Word(&rest[..length]),
                    })
                }
                _ if sign.is_whitespace() => None,
                _ => Some(Token::Sign(sign)),
            };
            match sign {
                '(' | '[' | '{' => open.push(sign),
                ')' | ']' | '}' => drop(open.pop()),
                _ => {}
            }
            all.extend(token);
            rest = &rest[length..];
        }
        if language == Language::Script {
            all = join_lines(&all);
        }
        let (partners, outer) = brackets(&all);
        Self {
            all,
            partners,
            outer,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.all.len()
    }

    pub(super) fn get(&self, at: usize) -> Option<Token<'a>> {
        self.all.get(at).copied()
    }

    pub(super) fn word(&self, at: usize) -> Option<&'a str> {
        match self.get(at)? {
            Token::Word(word) => Some(word),
            _ => None,
        }
    }

    pub(super) fn text(&self, at: usize) -> Option<&'a Text> {
        match self.get(at)? {
            Token::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(super) fn is(&self, at: usize, sign: char) -> bool {
        matches!(self.get(at), Some(Token::Sign(other)) if other == sign)
    }

    /// Whether these signs stand here one after another.
    pub(super) fn are(&self, at: usize, signs: &str) -> bool {
        signs.chars().zip(at..).all(|(sign, at)| self.is(at, sign))
    }

    /// `=`, but neither `==` nor `=>` nor the `=~` of Perl
    pub(super) fn gives(&self, at: usize) -> bool {
        self.is(at, '=') && !["=", ">", "~"].iter().any(|sign| self.are(at + 1, sign))
    }

    /// The other bracket of the pair at this place.
    pub(super) fn partner(&self, at: usize) -> usize {
        self.partners.get(at).copied().unwrap_or(self.len())
    }

    /// The bracket in which this token stands.
    pub(super) fn outer(&self, at: usize) -> Option<usize> {
        self.outer.get(at).copied().flatten()
    }

    /// Where the expression begins that ends in front of this place, as
    /// `a.b(c)` does in front of its last dot.
    pub(super) fn start_of(&self, end: usize) -> usize {
        let mut at = end;
        while let Some(last) = at.checked_sub(1) {
            let bracket = self.is(last, ')') || self.is(last, ']');
            at = match self.get(last) {
                Some(Token::Word(_) | Token::Text(_) | Token::Number) => last,
                _ if bracket => self.partner(last).min(last),
                _ => return at,
            };
            // `f(x)` and `a[0]` go on with what stands in front of the bracket.
            let before = |at: usize| at.checked_sub(1).and_then(|at| self.get(at));
            let called = matches!(before(at), Some(Token::Word(_) | Token::Sign(')' | ']')));
            if bracket && called {
                continue;
            }
            if !matches!(before(at), Some(Token::Sign('.'))) {
                return at;
            }
            at -= 1;
            if matches!(before(at), Some(Token::Sign('?'))) {
                at -= 1;
            }
        }
        at
    }

    /// The parts between a bracket and its partner, as the commas divide them.
    pub(super) fn between(&self, open: usize) -> Vec<(usize, usize)> {
        self.divided(open + 1, self.partner(open), ',')
    }

    pub(super) fn divided(&self, from: usize, end: usize, sign: char) -> Vec<(usize, usize)> {
        let mut all = Vec::new();
        let (mut start, mut at) = (from, from);
        while at < end {
            if self.is(at, sign) {
                all.push(self.trimmed(start, at));
                start = at + 1;
            }
            at = self.behind(at);
        }
        all.push(self.trimmed(start, end));
        // A comma can stand behind the last part, too.
        if all.last().is_some_and(|(start, end)| start >= end) {
            all.pop();
        }
        all
    }

    /// The place behind this token, or behind the partner of a bracket.
    pub(super) fn behind(&self, at: usize) -> usize {
        self.partner(at).max(at) + 1
    }

    fn trimmed(&self, mut start: usize, mut end: usize) -> (usize, usize) {
        while start < end && matches!(self.all[start], Token::Line) {
            start += 1;
        }
        while start < end && matches!(self.all[end - 1], Token::Line) {
            end -= 1;
        }
        (start, end)
    }
}

/// JavaScript goes on in the next line beside many signs.
fn join_lines<'a>(all: &[Token<'a>]) -> Vec<Token<'a>> {
    let goes_on =
        |token: Option<&Token>| matches!(token, Some(Token::Sign(sign)) if GOES_ON.contains(*sign));
    let mut joined: Vec<Token> = Vec::with_capacity(all.len());
    for (at, token) in all.iter().enumerate() {
        let line = matches!(token, Token::Line);
        if !(line && (goes_on(joined.last()) || goes_on(all.get(at + 1)))) {
            joined.push(*token);
        }
    }
    joined
}

/// The partner of each bracket, and the bracket around each token
fn brackets(all: &[Token]) -> (Vec<usize>, Vec<Option<usize>>) {
    let mut partners: Vec<usize> = (0..all.len()).collect();
    let mut outer = Vec::with_capacity(all.len());
    let mut open = Vec::new();
    for (at, token) in all.iter().enumerate() {
        if let Token::Sign(')' | ']' | '}') = token {
            if let Some(start) = open.pop() {
                partners[start] = at;
                partners[at] = start;
            }
        }
        outer.push(open.last().copied());
        if let Token::Sign('(' | '[' | '{') = token {
            // Without a partner it reaches to the end.
            partners[at] = all.len();
            open.push(at);
        }
    }
    (partners, outer)
}
