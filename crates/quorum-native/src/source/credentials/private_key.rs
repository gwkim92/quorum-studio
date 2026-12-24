//! Private keys in a text. Every tool puts signs of its own in front of a line,
//! and a text that was cut can have lost the first or the last line of a key.
use super::{BLANKS, QUOTES, Range};

// So many letters without a gap are no word.
const LONG: usize = 24;
// A full line of a key has at least so many. All of them have one length.
const FULL: usize = 48;
// A key that has lost its last line begins right below the first one.
const NEXT: usize = 3;
// The signs around the name of a kind of key, and the length of that name
const DASHES: usize = 5;
const KIND: usize = 64;

/// The text has the first or the last line of a private key, or tells about it.
pub(super) fn is_named(text: &str) -> bool {
    const NAME: &str = "PRIVATE KEY";
    text.contains(&format!("{NAME}-----")) || text.contains(NAME) && !marks(&lines(text)).is_empty()
}

/// The parts of lines that belong to a private key. An empty line in a key has
/// an empty part.
pub(super) fn places(text: &str) -> Vec<Range<usize>> {
    let lines = lines(text);
    let marks = marks(&lines);
    let mut places = rows(&lines);
    for (at, mark) in marks.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| &marks[at]);
        if mark.begins {
            places.extend(block(&lines, mark, marks.get(at + 1)));
        } else if before.is_none_or(|before| !before.begins) {
            places.extend(end_of_block(&lines, mark, before));
        }
    }
    places
}

/// `-----BEGIN RSA PRIVATE KEY-----` or `-----END PGP PRIVATE KEY BLOCK-----`
struct Mark<'a> {
    begins: bool,
    line: usize,
    at: Range<usize>,
    /// The line up to here and from here on, or as far as the next mark
    ahead: &'a str,
    behind: &'a str,
}

fn marks<'a>(lines: &[Line<'a>]) -> Vec<Mark<'a>> {
    let mut marks: Vec<Mark> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut done = 0;
        for (at, name) in line.text.match_indices("PRIVATE KEY") {
            let Some((begins, start)) = kind(&line.text[done..at]) else {
                continue;
            };
            let start = done + start;
            let rest = &line.text[at + name.len()..];
            let rest = rest.strip_prefix(" BLOCK").unwrap_or(rest);
            let rest = rest.strip_prefix(" -").map_or(rest, |_| &rest[1..]);
            let dashes = rest.bytes().take_while(|c| *c == b'-').count().min(DASHES);
            let end = line.text.len() - rest.len() + dashes;
            if let Some(last) = marks.last_mut().filter(|last| last.line == index) {
                last.behind = &line.text[done..start];
            }
            marks.push(Mark {
                begins,
                line: index,
                at: line.start + start..line.start + end,
                ahead: &line.text[done..start],
                behind: &line.text[end..],
            });
            done = end;
        }
    }
    marks
}

/// Whether this ends with `-----BEGIN RSA `, and where that starts
fn kind(front: &str) -> Option<(bool, usize)> {
    let of_kind = |c: &u8| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b' ';
    let words = front.bytes().rev().take(KIND);
    let words = words.take_while(of_kind).count();
    let (front, words) = front.split_at(front.len() - words);
    let begins = match words.split_whitespace().next()? {
        "BEGIN" => true,
        "END" => false,
        _ => return None,
    };
    let dashes = front.bytes().rev().take_while(|c| *c == b'-');
    let dashes = dashes.take(DASHES).count();
    (dashes >= DASHES - 1).then(|| (begins, front.len() - dashes))
}

/// From the first line of a key to its last one, or as far as its lines go.
fn block(lines: &[Line], begin: &Mark, next: Option<&Mark>) -> Vec<Range<usize>> {
    let end = next.filter(|next| !next.begins);
    if let Some(end) = end.filter(|end| end.line == begin.line) {
        let key = !only_words(begin.behind);
        return key
            .then_some(begin.at.start..end.at.end)
            .into_iter()
            .collect();
    }
    let front = shape(begin.ahead);
    let from = begin.line + 1;
    let below = &lines[from..next.map_or(lines.len(), |next| next.line.max(from))];
    let filled = || below.iter().filter(|line| !line.is_empty(&front));
    let near = end.map_or(NEXT, |_| usize::MAX);
    let is_key = || {
        goes_on(begin.behind)
            || end.is_some_and(|end| end.start() < end.at.start)
            || filled()
                .next()
                .and_then(|line| line.word(&front))
                .is_some_and(encoded)
            || filled().take(near).any(|line| has_long(line.text))
    };
    // A sentence about the first line
    if begin.has_words() && !is_key() {
        return Vec::new();
    }
    let first = begin.at.start..begin.at.end + begin.behind.len();
    let mut places = vec![first];
    if let Some(end) = end {
        places.extend(below.iter().map(|line| line.behind(&front)));
        places.push(end.start()..end.at.end);
        return places;
    }
    let (mut inside, mut gap) = (false, Vec::new());
    for line in below {
        if line.is_empty(&front) {
            gap.push(line.behind(&front));
            continue;
        }
        let word = line.word(&front);
        let belongs = has_long(line.text)
            || word.is_some_and(|word| encoded(word) || gap.is_empty() || !inside)
            || !inside && line.is_header(&front);
        if !belongs {
            break;
        }
        inside |= word.is_some();
        places.append(&mut gap);
        places.push(line.behind(&front));
    }
    places
}

/// The last lines of a key whose first one is missing
fn end_of_block(lines: &[Line], end: &Mark, before: Option<&Mark>) -> Vec<Range<usize>> {
    let front = shape(end.ahead);
    let start = before.map_or(0, |before| before.line + 1);
    let above = lines.iter().enumerate().take(end.line).skip(start).rev();
    let (mut places, mut gap, mut length) = (Vec::new(), Vec::new(), None);
    for (index, line) in above {
        if line.is_empty(&front) {
            gap.push(line.behind(&front));
            continue;
        }
        let Some(word) = line.word(&front).filter(|word| encoded(word)) else {
            break;
        };
        // The last one is shorter, and the first can have lost its start.
        if length.is_some_and(|length| length != word.len() && index > 0) {
            break;
        }
        if !places.is_empty() {
            length = Some(word.len());
        }
        places.append(&mut gap);
        places.push(line.behind(&front));
    }
    // A sentence about the last line
    if places.is_empty() && end.start() == end.at.start && end.has_words() {
        return places;
    }
    places.push(end.start()..end.at.end);
    places
}

impl Mark<'_> {
    /// More than the `E` of a test runner stands in the same line.
    fn has_words(&self) -> bool {
        let letters = self.ahead.chars().chain(self.behind.chars());
        letters.filter(|c| c.is_alphabetic()).nth(1).is_some()
    }

    /// Where the letters of a key begin that stand right in front of its last
    /// line
    fn start(&self) -> usize {
        let (mut start, mut next) = (self.ahead.len(), self.ahead.len());
        for word in self.ahead.rsplit(BLANKS) {
            next -= word.len();
            if has_long(word) || ends_encoded(word) {
                start = next;
            } else if !word.is_empty() {
                break;
            }
            next = next.saturating_sub(1);
        }
        self.at.start - self.ahead.len() + start
    }
}

/// Several full lines of a key that has lost both its ends
fn rows(lines: &[Line]) -> Vec<Range<usize>> {
    let filled: Vec<_> = lines.iter().filter(|line| !line.is_empty("")).collect();
    let mut places = Vec::new();
    let mut at = 0;
    while at + 1 < filled.len() {
        let full = filled[at].full();
        if full.is_none() || full != filled[at + 1].full() {
            at += 1;
            continue;
        }
        let (front, length) = full.unwrap_or_default();
        let part = |line: &Line| {
            let word = line.word(&front).filter(|word| encoded(word));
            word.map_or(0, str::len)
        };
        // The first line of the text can have lost its start, and the last ones
        // of a key are shorter.
        let above = filled[..at].iter().enumerate().rev();
        let above = above.take_while(|(at, line)| match part(line) {
            0 => false,
            part => part == length || *at == 0 && part < length,
        });
        let start = at - above.count();
        let below = filled[at..].iter();
        let below = below.take_while(|line| (1..=length).contains(&part(line)));
        at += below.count().max(1);
        places.extend(filled[start..at].iter().map(|line| line.behind(&front)));
    }
    places
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let mut end = 0;
    let lines = text.split('\n').map(|text| {
        let start = end;
        end += text.len() + 1;
        Line {
            start,
            text: text.trim_end(),
        }
    });
    lines.collect()
}

#[derive(Clone, Copy)]
struct Line<'a> {
    start: usize,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn end(self) -> usize {
        self.start + self.text.len()
    }

    /// Nothing but what a tool puts in front of a line
    fn is_empty(self, front: &str) -> bool {
        let end = self.text.len();
        signs(self.text) == end || starts(self.text, front).contains(&end)
    }

    /// The line without what its tool puts in front of it. If that is not
    /// known, everything counts.
    fn behind(self, front: &str) -> Range<usize> {
        let blank = self.text.len() - self.text.trim_start().len();
        let start = self.start_of_word(front);
        let start = start.or_else(|| starts(self.text, front).pop());
        self.start + start.unwrap_or(blank)..self.end()
    }

    /// Where the only word of the line begins, if a key can have it
    fn start_of_word(self, front: &str) -> Option<usize> {
        let mut starts = starts(self.text, front);
        starts.push(signs(self.text));
        starts.into_iter().find(|at| is_word(&self.text[*at..]))
    }

    fn word(self, front: &str) -> Option<&'a str> {
        let start = self.start_of_word(front)?;
        Some(bare(&self.text[start..]))
    }

    /// `Version: 1` and `Proc-Type: 4,ENCRYPTED`
    fn is_header(self, front: &str) -> bool {
        let text = &self.text[self.behind(front).start - self.start..];
        let name = text.split_once(": ").map(|(name, _)| name);
        name.is_some_and(|name| {
            name.starts_with(|c: char| c.is_ascii_uppercase())
                && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    }

    /// What stands in front of a full line of a key, and how long that is. The
    /// hashes of files end with `=`.
    fn full(self) -> Option<(String, usize)> {
        let text = bare(self.text);
        let line = &text[text.trim_end_matches(is_base64).len()..];
        let full = line.len() >= FULL && !line.ends_with('=') && has_long(line);
        let front = full.then(|| &self.text[..self.text.rfind(line).unwrap_or(0)])?;
        Some((shape(front), line.len()))
    }
}

/// What a tool puts in front of a line. Its numbers and times change.
fn shape(front: &str) -> String {
    let mut shape = String::new();
    front.chars().for_each(|c| add(&mut shape, c));
    shape.trim_end().to_owned()
}

fn add(shape: &mut String, c: char) {
    let kind = match c {
        _ if c.is_ascii_digit() => '0',
        _ if c.is_whitespace() => ' ',
        _ if c.is_alphabetic() => c,
        _ => '.',
    };
    let first = shape.is_empty() && kind == ' ';
    if !first && (c.is_alphabetic() || !shape.ends_with(kind)) {
        shape.push(kind);
    }
}

/// Where a line can go on behind a front like this one. A sign or a number at
/// its end can also belong to the key.
fn starts(line: &str, front: &str) -> Vec<usize> {
    let mut starts: Vec<usize> = Vec::new();
    // Behind each blank of many the line goes on in the same place.
    let add_start = |starts: &mut Vec<usize>, at: usize| {
        if starts.last().is_none_or(|last| *last < at) {
            starts.push(line.len() - line[at..].trim_start().len());
        }
    };
    if front.is_empty() {
        add_start(&mut starts, 0);
    }
    let mut shape = String::new();
    for (at, c) in line.char_indices() {
        add(&mut shape, c);
        if shape == front {
            add_start(&mut starts, at + c.len_utf8());
        } else if !starts.is_empty() || shape.len() > front.len() {
            break;
        }
    }
    starts
}

/// Behind the signs of a diff, a quote or a comment
fn signs(line: &str) -> usize {
    let rest = line
        .trim_start()
        .trim_start_matches(['+', '-', '<', '>', '|', '#', '*']);
    line.len() - rest.trim_start().len()
}

fn is_base64(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+/=".contains(c)
}

/// A line of a key without the signs that code puts around it
fn bare(line: &str) -> &str {
    let around = |c: char| QUOTES.contains(&c) || " \t,;\\)]}".contains(c);
    let mut line = line.trim_start_matches(around);
    loop {
        let rest = line.trim_end_matches(around);
        let rest = rest.strip_suffix(" +").unwrap_or(rest);
        let rest = ["\\n", "\\r", "\u{1b}[0m", "\u{1b}[m"]
            .iter()
            .find_map(|end| rest.strip_suffix(end))
            .unwrap_or(rest);
        if rest.len() == line.len() {
            return line;
        }
        line = rest;
    }
}

fn is_word(line: &str) -> bool {
    let line = bare(line);
    !line.is_empty() && line.chars().all(is_base64)
}

/// Letters of Base64 that make no word of a language
fn encoded(word: &str) -> bool {
    let word = bare(word);
    let odd = word.bytes().skip(1).any(|c| c.is_ascii_uppercase())
        && word.bytes().any(|c| c.is_ascii_lowercase());
    let signs = word.contains(|c: char| c.is_ascii_digit() || c == '+' || c == '=');
    word.len() >= 4 && word.chars().all(is_base64) && (odd || signs)
}

/// `MIIE\n`, which stands right in front of the last line
fn ends_encoded(word: &str) -> bool {
    let word = bare(word);
    encoded(&word[word.trim_end_matches(is_base64).len()..])
}

/// A long part in capital and small letters with a number
fn has_long(text: &str) -> bool {
    let mut parts = text.split(|c| !is_base64(c));
    parts.any(|part| {
        let has = |kind: fn(&u8) -> bool| part.bytes().any(|c| kind(&c));
        part.len() >= LONG
            && has(u8::is_ascii_digit)
            && has(u8::is_ascii_uppercase)
            && has(u8::is_ascii_lowercase)
    })
}

/// The key stands in the same line: `\nMIIE` or `MIIE`.
fn goes_on(behind: &str) -> bool {
    let rest = behind.trim_start_matches('\\');
    let breaks = rest.len() < behind.len();
    let rest = rest.trim_start_matches(['\\', 'n', 'r']);
    let next = rest.split(|c| !is_base64(c)).next().unwrap_or_default();
    !next.is_empty() && (breaks || encoded(next)) || has_long(behind)
}

fn only_words(text: &str) -> bool {
    text.split_whitespace().all(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let small = word.chars().skip(1).all(|c| !c.is_ascii_uppercase());
        word.chars().all(char::is_alphabetic) && word.chars().count() <= 16 && small
    })
}
