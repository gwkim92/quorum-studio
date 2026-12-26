//! A value in the lines below its name. It belongs there if it stands further
//! to the right, or if the line with the name ends with an opening quote, a
//! backslash or the start of a here-document. Tools put signs of their own in
//! front of every line.
use super::known::At;
use super::{BLANKS, QUOTES, REACH, Range};

// A word with a number is shorter: in a line with more, and all that is in it
pub(super) const LONG: usize = 12;
const ALONE: usize = 10;
// Behind one of these the text of a line can begin.
const SIGNS: &[char] = &[' ', '\t', '+', '-', ':', '|', '>', '#', '*', '/'];

/// The line up to here, unless that is a long way.
pub(super) fn start_of_line(front: &str) -> Option<&str> {
    let mut start = front.len().saturating_sub(REACH);
    while !front.is_char_boundary(start) {
        start += 1;
    }
    match front[start..].rfind(['\n', '\r']) {
        Some(at) => Some(&front[start + at + 1..]),
        None => (start == 0).then_some(front),
    }
}

/// Whether this quote stands open at the end of the line. An apostrophe is none.
pub(super) fn is_open(line: &str, quote: char) -> bool {
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let quotes = line.match_indices(quote).filter(|(at, sign)| {
        let inside = letter(line[..*at].chars().next_back());
        !(inside && letter(line[at + sign.len()..].chars().next()))
    });
    quotes.count() % 2 == 1
}

/// `Some(`, `&[` or `b`, which can stand in front of a quote
pub(super) fn wraps(front: &str) -> bool {
    let part = |c: u8| c.is_ascii_alphanumeric() || b"_:.!&([".contains(&c);
    front.ends_with(['(', '[', '&']) && front.bytes().all(part)
        || ["", "@", "b", "br", "f", "r", "rb", "u"].contains(&front)
}

/// Where the text of the next line begins if this one ends here or with an
/// opening bracket. That line has to belong to it if nobody is `sure`. Behind a
/// backslash it does.
pub(super) fn next_line(above: &str, from: At, sure: bool) -> Option<usize> {
    let line = from.line_above()?.trim_end();
    let rest = from.rest();
    let goes_on = line == "\\";
    // YAML and code write these in front of a text in the lines below.
    let ends = line.trim_start_matches(['|', '>', '-', '+', '(', '[']);
    let call = !ends.is_empty() && !goes_on;
    if call && !(line.ends_with(['(', '[']) && wraps(line)) {
        return None;
    }
    let next = lines(above, from).next()?;
    let quoted = || is_quoted(&rest[next.at.clone()]);
    let there = goes_on || (sure || next.belongs) && (!call || quoted());
    there.then_some(next.at.start)
}

/// Whether this line could open a text. Not each of its places has to be tried.
pub(super) fn opens(from: At) -> bool {
    let quoted = |line: &str| line.trim_end_matches('\\').ends_with(QUOTES);
    from.line_above()
        .is_some_and(|line| quoted(line.trim_end()) || line.contains("<<"))
}

/// The lines of a text that begins below this place: behind `"""`, `Some("\`
/// or `$(cat <<EOF`. An `open` quote is the end of a text around the name.
pub(super) fn opened(
    above: &str,
    from: At,
    open: impl Fn(char) -> bool,
) -> Option<Vec<Range<usize>>> {
    let end = End::of(from.line_above()?.trim_end(), open)?;
    let rest = from.rest();
    let mut found = Vec::new();
    for Line { at, .. } in lines(above, from).take_while(|line| line.at.start < REACH) {
        let text = &rest[at.clone()];
        if let Some(last) = end.find(text) {
            let last = text[..last].trim_end().len();
            found.extend((last > 0).then_some(at.start..at.start + last));
            return Some(found);
        }
        found.push(at);
    }
    // Its end is missing or far away.
    found.truncate(1);
    Some(found)
}

/// The lines below of a value that begins behind a quote in this line, up to
/// the next quote like it, and whether there is one. If it opens another text or
/// is far away, only the first of them may belong to the value.
pub(super) fn closed(above: &str, from: At, quote: char) -> (Vec<Range<usize>>, bool) {
    let rest = from.rest();
    let mut found = Vec::new();
    for Line { at, .. } in lines(above, from).take_while(|line| line.at.start < REACH) {
        let text = &rest[at.clone()];
        let mut ends = text.match_indices(quote).map(|(end, _)| end);
        // Two backslashes are one sign of the value.
        let slashes = |end: usize| end - text[..end].trim_end_matches('\\').len();
        let Some(end) = ends.find(|end| slashes(*end) % 2 == 0) else {
            found.push(at);
            continue;
        };
        if text[end + 1..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
            break;
        }
        let length = text[..end].trim_end().len();
        found.extend((length > 0).then_some(at.start..at.start + length));
        return (found, true);
    }
    found.truncate(1);
    (found, false)
}

/// What ends a text that begins in the next line
enum End<'a> {
    Quotes(&'a str),
    Word(&'a str),
}

impl<'a> End<'a> {
    fn of(line: &'a str, open: impl Fn(char) -> bool) -> Option<Self> {
        if let Some(word) = document(line) {
            return Some(Self::Word(word));
        }
        let line = line.strip_suffix('\\').unwrap_or(line);
        let quote = line.chars().next_back().filter(|c| QUOTES.contains(c))?;
        let (front, quotes) = line.split_at(line.trim_end_matches(quote).len());
        // Two or six of them are an empty text.
        let begins = !matches!(quotes.len(), 2 | 6) && wraps(front) && !open(quote);
        begins.then(|| Self::Quotes(&quotes[..quotes.len().min(3)]))
    }

    fn find(&self, line: &str) -> Option<usize> {
        match self {
            Self::Quotes(quotes) => {
                let mut ends = line.match_indices(quotes).map(|(at, _)| at);
                ends.find(|at| !line[..*at].ends_with('\\'))
            }
            Self::Word(word) => {
                let rest = line.strip_prefix(word)?;
                (!rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')).then_some(0)
            }
        }
    }
}

/// The word at the end of a here-document that begins in this line
fn document(line: &str) -> Option<&str> {
    let (command, word) = line.split_once("<<")?;
    let called = command.trim_start_matches('"');
    let word = match command {
        // PHP has one more of these signs.
        "" => word.trim_start_matches(['<', '-', '~']),
        _ if called.starts_with("$(") || called.starts_with('`') => {
            word.trim_start_matches(['-', '~', ' '])
        }
        _ => return None,
    };
    let word = word.trim_start_matches(['"', '\'', '\\']);
    let end = word.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let (word, rest) = word.split_at(end.unwrap_or(word.len()));
    let named = word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    // The end of the document can stand in the same line of a text in a text.
    (named && !rest.contains(word)).then_some(word)
}

/// The text of a line without what stands in front of it
struct Line {
    at: Range<usize>,
    belongs: bool,
}

/// The lines below that are not empty
fn lines<'a>(above: &'a str, from: At<'a>) -> impl Iterator<Item = Line> + 'a {
    let rest = from.rest();
    let mut end = rest.len().min(from.line().len() + 1);
    std::iter::from_fn(move || {
        loop {
            let start = end;
            let line = rest[start..].split_inclusive(['\n', '\r']).next()?;
            end += line.len();
            let front = front(above, line);
            // A changed line has a sign where the one above can have another front.
            let behind = line[front..].strip_prefix(['+', '-']);
            let behind = behind.unwrap_or(&line[front..]);
            let text = behind.trim();
            // A message has its values between two of these lines.
            if text.starts_with("```") {
                if start > REACH {
                    end = from.known.below_marks(above, from.at + end) - from.at;
                }
                continue;
            }
            let at = start + line.len() - behind.trim_start().len();
            if !text.is_empty() {
                return Some(Line {
                    at: at..at + text.len(),
                    belongs: belongs(&above[front..], behind) || in_list(above, line),
                });
            }
        }
    })
}

/// How much a tool has put in front of both lines: the sign of a diff, a number,
/// a time or a name.
pub(super) fn front(above: &str, line: &str) -> usize {
    let (mut front, mut end) = (0, 0);
    for (a, b) in above.chars().zip(line.chars()) {
        if alike(a) != alike(b) {
            break;
        }
        end += b.len_utf8();
        if SIGNS.contains(&b) {
            front = end;
        }
    }
    front
}

/// The same sign for all that can stand in one place of a front
fn alike(c: char) -> char {
    match c {
        '0'..='9' => '0',
        '+' | '-' | ':' => ' ',
        _ => c,
    }
}

/// The start of a line with the mark of a code block, up to the sign behind it.
/// Only below a line with the same one the mark is a part of the front.
pub(super) fn marked(line: &str) -> Option<String> {
    let (front, behind) = line.split_once("```")?;
    let sign = line.len() - behind.len() + behind.find(SIGNS)?;
    let blank = front.chars().all(|c| alike(c).is_whitespace());
    blank.then(|| line[..=sign].chars().map(alike).collect())
}

/// A line belongs to the one above if it stands further to the right, begins
/// with a quote or is nothing but a value.
fn belongs(above: &str, line: &str) -> bool {
    let text = line.trim();
    let value = text.len() >= ALONE
        && text.contains(|c: char| c.is_ascii_digit())
        && !text.contains(char::is_whitespace);
    column(line) > column(above) || is_quoted(text) || value && !is_setting(text)
}

fn is_quoted(text: &str) -> bool {
    let text = text.trim_start_matches(['b', 'f', 'r', 'u']);
    text.starts_with(QUOTES)
}

/// Below `- name:` the text of the list stands under the name.
fn in_list(above: &str, line: &str) -> bool {
    let item = above.trim_start().starts_with("- ");
    item && column(line) > column(above) && !is_setting(line.trim())
}

fn column(line: &str) -> usize {
    let blanks = line.chars().take_while(|c| BLANKS.contains(c));
    blanks.map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// `BUILD_ID=9f86d081884c7d65` or `version2:`, but not `9f86d081884c7d65==`
fn is_setting(text: &str) -> bool {
    let name = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    let behind = text.trim_start_matches(name);
    let assigned = behind.starts_with('=') && !behind.trim_start_matches('=').is_empty();
    assigned || behind.starts_with(':')
}
