//! What is already known about a text. A line can be a whole file with thousands
//! of names, and each of them can have the rest of that line for a value. So it
//! is kept where a value ends and where the next sign of a kind stands. The next
//! name asks for the same, and no part of the text is read for each of them.
use super::{QUOTES, REACH, Range, below, reach};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
};

// So many letters tell enough about what stands behind a name.
const NEAR: usize = 200;

/// What somebody looks for from a place on
#[derive(Clone, Copy)]
pub(super) enum Next {
    Digit,
    Small,
    Capital,
    Dot,
    /// A letter that is not in ASCII
    Wide,
    /// `://`
    Address,
    EndOfLine,
    /// The line with more than the mark of a code block, from the start of a line on
    Filled,
    /// The end of a value without quotes, for those who hide it, for those who
    /// judge it, and in a list of cookies
    EndOfHidden,
    EndOfValue,
    EndOfCookie,
}

const KINDS: usize = Next::EndOfCookie as usize + 1;

pub(super) struct Known<'a> {
    pub(super) text: &'a str,
    // From the first place to the second one there is nothing of the kind.
    next: [Cell<(usize, usize)>; KINDS],
    // The start and the end of a part, and where it ends without some signs: with
    // its last letter or digit, before closing signs, or before blanks
    letters: Cell<(usize, usize, usize)>,
    closed: Cell<(usize, usize, usize)>,
    filled: Cell<(usize, usize, usize)>,
    // Parts of lines whose cookies were judged, for each way to judge them
    judged: [Cell<(usize, usize)>; 15],
    // Where the lines with the mark of a code block begin, by their start
    marks: OnceCell<HashMap<String, Vec<usize>>>,
    /// Places in lines with nothing but harmless cookies behind them
    pub(super) harmless: RefCell<HashSet<usize>>,
}

// Nobody asks for something in front of the text.
const NEVER: usize = usize::MAX;

impl<'a> Known<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            next: [const { Cell::new((NEVER, 0)) }; KINDS],
            letters: Cell::new((NEVER, 0, 0)),
            closed: Cell::new((NEVER, 0, 0)),
            filled: Cell::new((NEVER, 0, 0)),
            judged: [const { Cell::new((NEVER, 0)) }; 15],
            marks: OnceCell::new(),
            harmless: RefCell::default(),
        }
    }

    pub(super) fn all(&'a self) -> Part<'a> {
        self.part(0..self.text.len())
    }

    pub(super) fn part(&'a self, at: Range<usize>) -> Part<'a> {
        Part { known: self, at }
    }

    /// The place where this last part of the text begins
    pub(super) fn at(&'a self, rest: &str) -> At<'a> {
        let at = self.text.len() - rest.len();
        At { known: self, at }
    }

    /// Where the next one stands from here on, or the end of the text.
    pub(super) fn next(&self, what: Next, from: usize) -> usize {
        let known = &self.next[what as usize];
        let (start, at) = known.get();
        if start <= from && from <= at {
            return at;
        }
        let rest = &self.text[from..];
        let byte = |kind: fn(&u8) -> bool| rest.bytes().position(|c| kind(&c));
        let found = match what {
            Next::Digit => byte(u8::is_ascii_digit),
            Next::Small => byte(u8::is_ascii_lowercase),
            Next::Capital => byte(u8::is_ascii_uppercase),
            Next::Dot => rest.find('.'),
            Next::Wide => byte(|c| !c.is_ascii()),
            Next::Address => rest.find("://"),
            Next::EndOfLine => byte(|c| matches!(c, b'\n' | b'\r')),
            Next::Filled => {
                let mut end = 0;
                let mut lines = rest.split_inclusive(['\n', '\r']).map(|line| {
                    end += line.len();
                    (end - line.len(), line.trim())
                });
                let found = lines.find(|(_, line)| !line.is_empty() && !line.starts_with("```"));
                found.map(|(at, _)| at)
            }
            Next::EndOfHidden => end_of_hidden(rest),
            Next::EndOfValue => rest.find(|c: char| c.is_whitespace() || ",;)}\"'`\\".contains(c)),
            Next::EndOfCookie => {
                rest.find(|c: char| c.is_whitespace() || ";,".contains(c) || QUOTES.contains(&c))
            }
        };
        let at = from + found.unwrap_or(rest.len());
        known.set((from, at));
        at
    }

    /// The next line from the start of this one on that is more than the mark of
    /// a code block to somebody with this text `above`
    pub(super) fn below_marks(&self, above: &str, from: usize) -> usize {
        let filled = self.next(Next::Filled, from);
        let Some(start) = below::marked(above) else {
            return filled;
        };
        let marks = self.marks.get_or_init(|| {
            let mut marks: HashMap<_, Vec<_>> = HashMap::new();
            let mut end = 0;
            for line in self.text.split_inclusive(['\n', '\r']) {
                if let Some(start) = below::marked(line) {
                    marks.entry(start).or_default().push(end);
                }
                end += line.len();
            }
            marks
        });
        let same = marks.get(&start).map_or(&[][..], Vec::as_slice);
        let next = same.get(same.partition_point(|at| *at < from));
        next.map_or(filled, |at| filled.min(*at))
    }

    /// A value without quotes that begins here, up to its end
    pub(super) fn hidden(&'a self, start: usize) -> Part<'a> {
        // `</` ends a value, but no value begins with its end.
        let tag = self.text[start..].starts_with("</");
        let end = self.next(Next::EndOfHidden, start + usize::from(tag));
        let closing = |text: &str| {
            let signs = [',', ';', ')', ']', '}', '>', '.', ':'];
            text.trim_end_matches(signs).len()
        };
        self.part(start..last(&self.closed, self.text, start..end, closing))
    }

    /// The rest of the line from here on without the blanks at its end
    pub(super) fn whole_line(&'a self, start: usize) -> Part<'a> {
        let end = self.next(Next::EndOfLine, start);
        let filled = |text: &str| text.trim_end().len();
        self.part(start..last(&self.filled, self.text, start..end, filled))
    }

    /// The part of this one that nobody has judged like this before
    pub(super) fn to_judge(&self, how: usize, part: Range<usize>) -> Range<usize> {
        let judged = &self.judged[how];
        let (start, end) = judged.get();
        if start <= part.start && part.start <= end {
            judged.set((start, end.max(part.end)));
            return end.min(part.end)..part.end;
        }
        judged.set((part.start, part.end));
        part
    }
}

/// Where this part ends without some signs. Many parts have the same end.
fn last(
    known: &Cell<(usize, usize, usize)>,
    text: &str,
    part: Range<usize>,
    without: impl Fn(&str) -> usize,
) -> usize {
    let (start, end, at) = known.get();
    if start <= part.start && end == part.end {
        return at.max(part.start);
    }
    let at = part.start + without(&text[part.clone()]);
    known.set((part.start, part.end, at));
    at
}

fn end_of_hidden(rest: &str) -> Option<usize> {
    // The names in a connection can have several words.
    let name = |sign: char, rest: &str| {
        let part =
            |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c) || sign == ';' && c == ' ';
        let next = rest.find(|c| !part(c)).unwrap_or(rest.len());
        next > 0 && rest[next..].starts_with(['=', ':'])
    };
    let ends = |(at, c): &(usize, char)| {
        let after = &rest[at + c.len_utf8()..];
        let next = after.chars().next();
        c.is_whitespace()
            || !c.is_ascii()
            || QUOTES.contains(c) && !next.is_some_and(char::is_alphanumeric)
            || *c == '\\' && next.is_some_and(|next| "nrt\"'`".contains(next))
            || *c == '<' && next == Some('/')
            || ";&,".contains(*c) && name(*c, reach(after))
            || *c == ',' && after.starts_with(QUOTES)
            || ")]}".contains(*c) && next.is_some_and(|next| ")]},;.:".contains(next))
    };
    rest.char_indices().find(ends).map(|(at, _)| at)
}

/// A part of the text, and what it has
#[derive(Clone)]
pub(super) struct Part<'a> {
    known: &'a Known<'a>,
    pub(super) at: Range<usize>,
}

impl<'a> Part<'a> {
    pub(super) fn text(&self) -> &'a str {
        &self.known.text[self.at.clone()]
    }

    pub(super) fn has(&self, what: Next) -> bool {
        let length = if matches!(what, Next::Address) { 3 } else { 1 };
        self.known.next(what, self.at.start) + length <= self.at.end
    }

    /// Without the signs around it
    pub(super) fn word(&self) -> &'a str {
        let sign = |c: char| !c.is_ascii_alphanumeric();
        let end = last(
            &self.known.letters,
            self.known.text,
            self.at.clone(),
            |text| text.trim_end_matches(sign).len(),
        );
        self.known.text[self.at.start..end].trim_start_matches(sign)
    }
}

/// A place in the text
#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    pub(super) known: &'a Known<'a>,
    pub(super) at: usize,
}

impl<'a> At<'a> {
    pub(super) fn rest(self) -> &'a str {
        &self.known.text[self.at..]
    }

    pub(super) fn line(self) -> &'a str {
        &self.known.text[self.at..self.known.next(Next::EndOfLine, self.at)]
    }

    /// The next part of this line. That is enough to judge what stands here.
    pub(super) fn near(self) -> &'a str {
        let line = self.line();
        match line.as_bytes().get(..NEAR) {
            None => line,
            Some(near) if near.is_ascii() => &line[..NEAR],
            Some(_) => {
                let end = line.char_indices().nth(NEAR);
                &line[..end.map_or(line.len(), |(at, _)| at)]
            }
        }
    }

    /// The rest of this line if there is one below and its end is not far
    pub(super) fn line_above(self) -> Option<&'a str> {
        let line = self.line();
        let below = self.at + line.len() < self.known.text.len();
        (below && line.len() < REACH).then_some(line)
    }
}
