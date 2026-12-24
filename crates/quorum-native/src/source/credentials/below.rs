//! A text can end the line behind the name of a secret and go on with the value
//! in a line below. Comments can stand in between, and a diff, a report or a
//! quotation puts signs of its own in front of every line.
use super::{BLANKS, QUOTES, REACH, reach};

// So many lines without a value can follow the one with the name.
const BETWEEN: usize = 8;
// A word with a number is shorter.
pub(super) const LONG: usize = 12;
const COMMENTS: &[&str] = &["#", "//", "/*", "--", "<!--"];
// What code puts around a text that is the value itself.
const WRAPPERS: &[&str] = &[
    "bytes",
    "from",
    "new",
    "secret",
    "secretbytes",
    "secretstr",
    "secretstring",
    "some",
    "str",
    "string",
];

/// A value that stands below its name
#[derive(Clone, Copy)]
pub(super) struct Below {
    /// Where it begins
    pub at: usize,
    /// The quote that the line with the name has opened
    pub quote: Option<char>,
    /// `value: ` stands in front of it.
    pub keyed: bool,
    /// The line with the name cannot end there.
    pub sure: bool,
}

/// Where the value of the name is that begins at `name`. The line has to end at
/// `from`, behind the sign of that name. If any line may follow it is `sure`,
/// and otherwise the line has to belong to the one with the name.
pub(super) fn find(
    text: &str,
    name: usize,
    from: usize,
    quoted: bool,
    sure: bool,
) -> Option<Below> {
    let near = reach(&text[from..]);
    let rest = &near[..near.find(['\n', '\r'])?];
    // The sign of a removed line counts as a letter of the first word.
    let signs = text[name..].bytes().take_while(|c| *c == b'-').count();
    let above = || start_of_line(&text[..name + signs]);
    let is_open = |quote| !quoted && above().is_some_and(|above| is_open(above, quote));
    let way = Way::of(rest, text[..from].ends_with(BLANKS), is_open)?;
    let above = above();
    let mut lines = lines(text, above.unwrap_or_default(), from).take(BETWEEN);
    let (line, at) = lines.find_map(|line| line.value().map(|at| (line, at)))?;
    let value = &line.text[at..];
    let begins = value.starts_with(QUOTES);
    let of_value = behind_key(value);
    if way.object && of_value.is_none() || way.call && !begins {
        return None;
    }
    let further = above.is_none() || line.deeper || line.in_item;
    let belongs = sure || way.sure || further || begins || only_value(value);
    // `${name}` in front of a text
    let behind = |value: &str| {
        let part = value.strip_prefix("${").filter(|_| way.quote == Some('`'));
        part.and_then(|part| part.find('}')).map(|end| end + 3)
    };
    let more = of_value.or_else(|| behind(value)).unwrap_or(0);
    belongs.then_some(Below {
        at: line.at + at + more,
        quote: way.quote,
        keyed: of_value.is_some(),
        sure: way.sure,
    })
}

/// How the end of a line leads to the next one.
struct Way {
    /// It cannot end there.
    sure: bool,
    /// `name: {`
    object: bool,
    /// `name = Secret(`
    call: bool,
    quote: Option<char>,
}

impl Way {
    /// None if something else than a way to the next line stands here.
    fn of(rest: &str, apart: bool, is_open: impl Fn(char) -> bool) -> Option<Self> {
        let rest = without_type(without_comment(rest, apart)).trim();
        // A shell and a program go on behind this sign.
        let broken = rest.strip_suffix(['\\', '^']);
        let rest = broken.unwrap_or(rest).trim_end();
        let mark = rest.strip_prefix(['|', '>']);
        let block = mark.is_some_and(|mark| mark.bytes().all(|c| b"+-0123456789".contains(&c)));
        let signs = ['|', '>', '-', '+', '(', '[', '{', ' ', '\t'];
        let inner = rest.trim_start_matches(signs);
        let mut way = Self {
            sure: broken.is_some() || block || rest.contains(['(', '[']),
            object: rest.ends_with('{'),
            call: false,
            quote: None,
        };
        if block || inner.is_empty() {
            return Some(way);
        }
        if let Some(name) = inner.strip_suffix(['(', '[']) {
            let name = name
                .trim_end_matches('!')
                .rsplit(['.', ':', ' ', '&'])
                .next();
            let name = name.unwrap_or_default().to_ascii_lowercase();
            way.call = true;
            return WRAPPERS.contains(&name.as_str()).then_some(way);
        }
        // `f"""`
        let letters = inner.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '$');
        let quote = letters.chars().next().filter(|c| QUOTES.contains(c))?;
        let quotes = matches!(letters.len(), 1 | 3) && letters.chars().all(|c| c == quote);
        if !quotes || inner.len() - letters.len() > 2 {
            return None;
        }
        if !is_open(quote) {
            way.quote = Some(quote);
            way.sure = true;
        }
        Some(way)
    }
}

/// A line below a name, without the signs that its tool puts in front of it
pub(super) struct Line<'a> {
    pub at: usize,
    pub text: &'a str,
    /// It stands further to the right than the one with the name.
    pub deeper: bool,
    /// Or further than the sign of a list in front of the name
    in_item: bool,
}

/// The lines below the one that begins with `above` and goes on at `from`.
pub(super) fn lines<'a>(
    text: &'a str,
    above: &'a str,
    from: usize,
) -> impl Iterator<Item = Line<'a>> {
    let mut next = from;
    std::iter::from_fn(move || {
        let start = next + text[next..].find(['\n', '\r'])? + 1;
        next = start;
        let line = text[start..].split(['\n', '\r']).next()?.trim_end();
        let (ahead, own, list) = signs(above, line);
        let bare = &line[own..];
        let inner = bare.trim_start_matches(BLANKS);
        Some(Line {
            at: start + line.len() - inner.len(),
            text: inner,
            deeper: column(bare) > column(&above[ahead..]),
            in_item: list && column(line) > column(above),
        })
    })
}

impl Line<'_> {
    /// Where the value of the line begins. An empty line and a comment have
    /// none.
    fn value(&self) -> Option<usize> {
        let mut rest = self.text;
        let item = ["- ", "* "].iter().find_map(|sign| rest.strip_prefix(sign));
        rest = item.unwrap_or(rest).trim_start_matches(BLANKS);
        if COMMENTS.iter().any(|sign| rest.starts_with(sign)) {
            rest = rest.trim_start_matches(|c: char| "#/*-<! \t".contains(c));
            rest = Some(rest).filter(|rest| only_value(rest))?;
        }
        (!rest.is_empty()).then_some(self.text.len() - rest.len())
    }
}

/// How long the same signs of a tool are in front of both lines, and whether
/// the first one can also be an item of a list. Numbers and times change from
/// line to line.
fn signs(above: &str, line: &str) -> (usize, usize, bool) {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    // Numbers stand at the right of their column.
    let gap = |text: &str| {
        let rest = text.trim_start_matches(' ');
        (digits(rest) > 0).then_some(text.len() - rest.len())
    };
    let (mut ahead, mut own, mut both) = (0, 0, (0, 0));
    loop {
        let (a, b) = (&above[ahead..], &line[own..]);
        if let (Some(first), Some(second)) = (gap(a), gap(b)) {
            ahead += first + digits(&a[first..]);
            own += second + digits(&b[second..]);
            continue;
        }
        let next = a.chars().next().filter(|c| b.starts_with(*c));
        let Some(c) = next.filter(|c| !QUOTES.contains(c) && !"({".contains(*c)) else {
            break;
        };
        ahead += c.len_utf8();
        own += c.len_utf8();
        if !c.is_alphanumeric() {
            both = (ahead, own);
        }
    }
    // Nothing but these signs
    if own == line.len() {
        return (ahead, own, false);
    }
    // Only one of both lines is new in a diff.
    let (a, b) = (&above[both.0..], &line[both.1..]);
    let of_diff = |line: &str| line.starts_with(['+', '-', ' ']);
    if !of_diff(a) || !of_diff(b) {
        return (both.0, both.1, false);
    }
    (both.0 + 1, both.1 + 1, a[1..].starts_with(BLANKS))
}

fn column(line: &str) -> usize {
    let blanks = line.chars().take_while(|c| BLANKS.contains(c));
    blanks.map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// `"value": …` below `"password": {`, and how long that is
fn behind_key(line: &str) -> Option<usize> {
    let rest = line.trim_start_matches(QUOTES).strip_prefix("value")?;
    let rest = rest.trim_start_matches(QUOTES).trim_start_matches(BLANKS);
    let rest = rest.strip_prefix([':', '='])?.trim_start_matches(BLANKS);
    Some(line.len() - rest.len())
}

/// `9f86d081884c7d65`, but not `BUILD_ID=9f86d081884c7d65` or `version2:`
fn only_value(line: &str) -> bool {
    let line = line.trim_end();
    let name = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    let behind = line.trim_start_matches(name);
    let setting = behind.starts_with(':')
        || behind.starts_with('=') && !behind.trim_start_matches('=').is_empty();
    line.len() >= LONG
        && line.contains(|c: char| c.is_ascii_digit())
        && !line.contains(char::is_whitespace)
        && !setting
}

fn without_comment(line: &str, apart: bool) -> &str {
    let signs = COMMENTS.iter().flat_map(|sign| line.match_indices(sign));
    let begins = |at: &usize| match line[..*at].chars().next_back() {
        Some(before) => before.is_whitespace(),
        None => apart,
    };
    let comment = signs.map(|(at, _)| at).filter(begins).min();
    &line[..comment.unwrap_or(line.len())]
}

/// `Type = value` behind `name: `
fn without_type(line: &str) -> &str {
    let part = |c: char| c.is_ascii_alphanumeric() || " _<>&'?[],|.".contains(c);
    let parts = line.split_once('=');
    let parts = parts.filter(|(kind, _)| kind.ends_with(' ') && kind.chars().all(part));
    parts.map_or(line, |(_, value)| value)
}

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

/// Whether the line up to here ends in a text in quotes. A quote behind a
/// backslash belongs to that text. In a text in a text the last quote tells
/// more than their number.
pub(super) fn is_quoted(front: &str) -> bool {
    let line = start_of_line(front).map(|line| line.replace("\\\"", "").replace("\\'", ""));
    let Some(line) = line else {
        return false;
    };
    let begins = |at: usize| {
        let before = line[..at].chars().next_back();
        let behind = line[at + 1..].chars().next();
        before.is_none_or(|c| c.is_whitespace() || "=:,([{".contains(c))
            && !behind.is_some_and(char::is_whitespace)
    };
    QUOTES.iter().any(|quote| is_open(&line, *quote)) || line.rfind(QUOTES).is_some_and(begins)
}
