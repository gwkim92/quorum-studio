//! Hides the values of secrets in a text whose rest somebody needs, like the
//! output of a failed check. Every line stays. Here the name of a secret
//! decides and not how its value looks: a word too much that is hidden does
//! less harm than a password that is shown.
use super::assigned::names_secret;
use super::value::{Form, plausible};
use super::{BLANKS, HIDDEN, QUOTES, REACH, Range, found, is_key, private_keys, reach, words};

mod harmless;
#[cfg(test)]
mod tests;

// More names of secrets, and what a name is about that ends like this.
const NAMES: &[&str] = &["accountkey", "sessid"];
const ABOUT: &[&str] = &[
    "config", "expired", "format", "hint", "invalid", "kind", "label", "manager", "message",
    "missing", "option", "options", "parser", "prefix", "provider", "required", "rule", "service",
    "settings", "size", "status", "stdin", "storage", "store", "usage",
];
// "API key" and "session ID"
const FIRST: &[&str] = &[
    "access",
    "account",
    "api",
    "connection",
    "encryption",
    "master",
    "private",
    "secret",
    "session",
    "signing",
];
// What a header says in front of its value. The last ones have a list of them.
const SCHEMES: &[&str] = &["apikey", "basic", "bearer", "dpop", "jwt", "key", "token"];
const SIGNED: &[&str] = &["aws4-hmac-sha256", "digest", "hmac"];
// Parts of a cookie that belong to nobody
const ATTRIBUTES: &[&str] = &[
    "domain", "expires", "max-age", "path", "priority", "samesite",
];
// A parser says this about its own tokens.
const PARSED: &[&str] = &[
    "bad",
    "current",
    "expected",
    "extra",
    "illegal",
    "invalid",
    "last",
    "missing",
    "next",
    "previous",
    "reserved",
    "unexpected",
    "unknown",
    "unrecognized",
];
// `max_token = 4096` is a count of them.
const COUNTED: &[&str] = &[
    "cached", "context", "input", "max", "min", "output", "prompt", "total",
];
// Names of errors, unlike `PGPASSWORD`
const ERRORS: &[&str] = &[
    "ERR",
    "ERROR",
    "EXPIRED",
    "INVALID",
    "MISSING",
    "NO",
    "UNEXPECTED",
];
// The first part of a signed token is JSON in Base64.
const SIGNED_PART: usize = 20;
// So many different values are looked for in the rest of the text.
const AGAIN: usize = 64;
// So many letters tell enough about what stands behind a name.
const NEAR: usize = 200;

pub(crate) fn hide_values(text: &str) -> String {
    let mut places: Vec<_> = passwords_in_addresses(text).collect();
    let mut done = 0;
    for word in words(text) {
        if word.start < done {
            continue;
        }
        let signed = text[word.clone()].starts_with("eyJ") && word.len() >= SIGNED_PART;
        let key = word.start..end_of_key(text, &word);
        let found = match signed || is_key(text, &word) {
            true => vec![key],
            false => values(text, &word),
        };
        done = found.last().map_or(done, |at| at.end);
        places.extend(found);
    }
    let keys = private_keys(text);
    // And what looks like a secret in any other place
    let known = joined(places.clone());
    let apart = |at: &Range<usize>| {
        let next = known.partition_point(|known| known.end <= at.start);
        known.get(next).is_none_or(|next| next.start >= at.end) && !keys.contains(at)
    };
    let others = found(text).into_iter().filter(apart);
    places.extend(others.map(|at| whole(text, at)));
    places.extend(again(text, &places));
    places.extend(keys.into_iter().map(|line| in_line(text, line)));
    let mut shown = String::with_capacity(text.len());
    let mut end = 0;
    for at in joined(places) {
        shown.push_str(&text[end..at.start]);
        shown.push_str(HIDDEN);
        end = at.end;
    }
    shown + &text[end..]
}

/// In their order, and each byte once
fn joined(mut places: Vec<Range<usize>>) -> Vec<Range<usize>> {
    places.retain(|at| !at.is_empty());
    places.sort_unstable_by_key(|at| at.start);
    let mut joined: Vec<Range<usize>> = Vec::new();
    for at in places {
        match joined.last_mut() {
            Some(last) if at.start <= last.end => last.end = last.end.max(at.end),
            _ => joined.push(at),
        }
    }
    joined
}

/// The other places of a value that nobody writes by chance.
fn again(text: &str, places: &[Range<usize>]) -> Vec<Range<usize>> {
    let values = places.iter().map(|at| &text[at.clone()]);
    let mut values: Vec<_> = values
        .filter(|value| plausible(value, Form::Quoted, false))
        .collect();
    values.sort_unstable();
    values.dedup();
    let values = values.into_iter().take(AGAIN);
    values
        .flat_map(|value| text.match_indices(value))
        .map(|(at, value)| at..at + value.len())
        .collect()
}

/// The part of a line that belongs to a private key
fn in_line(text: &str, line: Range<usize>) -> Range<usize> {
    let all = text[line.clone()].trim_end();
    let blank = all.len() - all.trim_start().len();
    let (begin, end) = (all.find("-----BEGIN"), all.find("-----END"));
    let first = begin.filter(|begin| end.is_none_or(|end| *begin < end));
    let (begin, end) = (all.rfind("-----BEGIN"), all.rfind("-----END"));
    let last = end.filter(|end| begin.is_none_or(|begin| begin < *end));
    let sign = "KEY-----";
    let last = last.and_then(|end| Some(end + all[end..].find(sign)? + sign.len()));
    line.start + first.unwrap_or(blank)..line.start + last.unwrap_or(all.len())
}

/// A signed token has three parts.
fn end_of_key(text: &str, word: &Range<usize>) -> usize {
    let rest = &text[word.end..];
    let part = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    match text[word.clone()].starts_with("eyJ") {
        true => word.end + rest.find(|c| !part(c)).unwrap_or(rest.len()),
        false => word.end,
    }
}

// scheme://user:password@host
fn passwords_in_addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.match_indices("://").filter_map(|(at, sign)| {
        let start = at + sign.len();
        // A page has no name, and its path can hold an `@`.
        let page = text[..at].ends_with("http") || text[..at].ends_with("https");
        let end = |c: char| page && c == '/' || c.is_whitespace() || "\"'`<>".contains(c);
        let place = reach(&text[start..]).split(end).next()?;
        let (login, _) = place.rsplit_once('@')?;
        let Some((user, password)) = login.split_once(':') else {
            let token = login.len() >= 16 && plausible(login, Form::Bare, false);
            return token.then(|| start..start + login.len());
        };
        let known = password == user || password == "pass" || harmless::word(password, true);
        (!known).then(|| start + user.len() + 1..start + login.len())
    })
}

/// A place that the other rule found, up to the end of its value
fn whole(text: &str, at: Range<usize>) -> Range<usize> {
    let mut value = At { text, at: at.start };
    let (slashes, quote) = value.quote();
    let end = value.at + value.length(quote, slashes);
    value.at..end.max(at.end)
}

/// How a name and its value stand together.
#[derive(Clone, Copy, PartialEq)]
enum Sign {
    /// `name == "value"`
    Compared,
    /// `name = value`
    Equals,
    /// `name: value`
    Colon,
    /// `'name' => 'value'`
    Arrow,
    /// `--name value`
    Option,
    /// `NAME value`
    Setting,
    /// "The name is value"
    Told,
}

/// The values that the text gives to this name.
fn values(text: &str, word: &Range<usize>) -> Vec<Range<usize>> {
    let front = &text[..word.start];
    let (name, end) = full_name(text, word);
    let token = name.eq_ignore_ascii_case("token");
    if !is_secret(&name) || token && parsed(front) {
        return Vec::new();
    }
    let mut at = At { text, at: end };
    at.skip(&['\\']);
    let quoted = at.skip(QUOTES) > 0;
    at.skip(&[']', '*', '?']);
    // `<password>x</password>`
    let tag = front.ends_with('<') && at.near().contains("</") && at.take(">");
    let Some(sign) = tag.then_some(Sign::Equals).or_else(|| at.sign(&name)) else {
        return Vec::new();
    };
    // `"$TOKEN" next`
    if front.ends_with(['$', '{']) && matches!(sign, Sign::Setting | Sign::Told) {
        return Vec::new();
    }
    at.skip(BLANKS);
    if name.to_ascii_lowercase().ends_with("cookie") && at.near().contains('=') {
        return at.cookies();
    }
    let line = start_of_line(front);
    let assigned = matches!(sign, Sign::Equals | Sign::Colon | Sign::Arrow);
    if let Some(lines) = at.block(line).filter(|_| assigned) {
        return lines;
    }
    let below = assigned && at.next_line(line);
    if sign == Sign::Colon {
        at.skip_type();
    } else if sign == Sign::Told {
        let _ = at.take("is ") || at.take("was ");
    }
    // A quote that belongs to a text around the name
    let open = |quote| !quoted && line.is_some_and(|line| is_open(line, quote));
    at.unwrap(open);
    let (slashes, quote) = at.quote();
    if slashes == 0 && quote.is_some_and(open) {
        return Vec::new();
    }
    if assigned && at.skip_scheme() {
        let list = at.at..at.at + at.line().trim_end().len();
        return vec![list];
    }
    let length = at.length(quote, slashes);
    let value = Value {
        at,
        length,
        sign,
        quoted,
        bare: quote.is_none(),
        below,
        counted: counts(&name),
    };
    let place = value.is_secret().then_some(at.at..at.at + length);
    place.into_iter().collect()
}

/// What stands behind the name of a secret
struct Value<'a> {
    at: At<'a>,
    length: usize,
    sign: Sign,
    /// The name has quotes.
    quoted: bool,
    /// The value has none.
    bare: bool,
    /// It stands in the line below its name.
    below: bool,
    /// The name is one of a number.
    counted: bool,
}

impl Value<'_> {
    fn is_secret(&self) -> bool {
        let value = &self.at.rest()[..self.length];
        let near = self.at.near();
        let next = near.get(self.length..).unwrap_or_default();
        let told = matches!(self.sign, Sign::Colon | Sign::Setting);
        let harmless = harmless::word(value, !self.bare || !self.counted)
            || match self.bare {
                true => {
                    harmless::link(value)
                        || harmless::code(near)
                        || told && harmless::told(value, next)
                        || self.below && !ends(next)
                }
                false => harmless::sentence(value),
            };
        !harmless
            && match self.sign {
                Sign::Equals | Sign::Colon | Sign::Setting => true,
                Sign::Compared => !self.bare,
                Sign::Arrow => self.quoted || !self.bare,
                Sign::Option => !value.starts_with('-'),
                Sign::Told => harmless::made(value),
            }
    }
}

/// The name that begins with this word, and its end. It can have two words.
fn full_name(text: &str, word: &Range<usize>) -> (String, usize) {
    let first = &text[word.clone()];
    let next = text[word.end..].strip_prefix(' ').unwrap_or_default();
    let next = next.split(|c: char| !c.is_ascii_alphabetic()).next();
    let next = next.unwrap_or_default();
    let pair = ["id", "key", "string"]
        .iter()
        .any(|end| next.eq_ignore_ascii_case(end))
        && FIRST.iter().any(|start| first.eq_ignore_ascii_case(start));
    match pair {
        true => (format!("{first}{next}"), word.end + 1 + next.len()),
        false => (first.to_owned(), word.end),
    }
}

fn is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let ends = |list: &[&str]| list.iter().any(|end| lower.ends_with(end));
    // Test runners say `PASS`.
    let mut passwords = ["password", "passwd", "passphrase", "passcode"].iter();
    let passed = lower.starts_with("pass") && !passwords.any(|start| lower.starts_with(start));
    !passed && !ends(ABOUT) && (ends(NAMES) || names_secret(name).is_some())
}

/// `max_token` and `outputToken` have a number.
fn counts(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let parts = || name.split(['_', '-']);
    let counted = |part: &str| COUNTED.iter().any(|start| part.starts_with(start));
    name.ends_with("token") && parts().any(counted)
}

/// "Unexpected token"
fn parsed(front: &str) -> bool {
    let front = front.trim_end_matches([' ', '"', '\'', '`']);
    let word = front.rsplit(|c: char| !c.is_ascii_alphabetic()).next();
    word.is_some_and(|word| PARSED.contains(&word.to_ascii_lowercase().as_str()))
}

/// The line up to here, unless that is a long way.
fn start_of_line(front: &str) -> Option<&str> {
    let mut start = front.len().saturating_sub(REACH);
    while !front.is_char_boundary(start) {
        start += 1;
    }
    match front[start..].rfind('\n') {
        Some(at) => Some(&front[start + at + 1..]),
        None => (start == 0).then_some(front),
    }
}

/// Whether this quote stands open at the end of the line. An apostrophe is none.
fn is_open(line: &str, quote: char) -> bool {
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let quotes = line.match_indices(quote).filter(|(at, sign)| {
        let inside = letter(line[..*at].chars().next_back());
        !(inside && letter(line[at + sign.len()..].chars().next()))
    });
    quotes.count() % 2 == 1
}

/// Nothing but closing signs follows in this line.
fn ends(line: &str) -> bool {
    let signs = |c: char| c.is_whitespace() || "\"'`,;)]}".contains(c);
    line.trim_start_matches(signs).is_empty()
}

/// A place in the text
#[derive(Clone, Copy)]
struct At<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> At<'a> {
    fn rest(self) -> &'a str {
        &self.text[self.at..]
    }

    fn line(self) -> &'a str {
        let rest = self.rest();
        &rest[..rest.find(['\n', '\r']).unwrap_or(rest.len())]
    }

    /// The next part of this line. That is enough to judge what stands here.
    fn near(self) -> &'a str {
        let rest = self.rest();
        let mut signs = rest.char_indices().enumerate();
        let end = signs.find(|(count, (_, c))| *count == NEAR || matches!(c, '\n' | '\r'));
        &rest[..end.map_or(rest.len(), |(_, (at, _))| at)]
    }

    /// Leaves out these signs and tells how many there were.
    fn skip(&mut self, signs: &[char]) -> usize {
        let rest = self.rest();
        let count = rest.len() - rest.trim_start_matches(signs).len();
        self.at += count;
        count
    }

    fn take(&mut self, start: &str) -> bool {
        let there = self.rest().starts_with(start);
        self.at += if there { start.len() } else { 0 };
        there
    }

    fn sign(&mut self, name: &str) -> Option<Sign> {
        let apart = self.skip(BLANKS) > 0;
        if ["===", "!==", "==", "!="]
            .iter()
            .any(|sign| self.take(sign))
        {
            return Some(Sign::Compared);
        }
        // Paths of modules assign nothing.
        if ["=~", "::", "://"].iter().any(|sign| self.take(sign)) {
            return None;
        }
        if self.take("=>") {
            return Some(Sign::Arrow);
        }
        if self.take("=") || self.take(":=") {
            return Some(Sign::Equals);
        }
        if self.take(":") {
            return Some(Sign::Colon);
        }
        let error = || name.split(['_', '-']).any(|part| ERRORS.contains(&part));
        let setting = name.is_ascii() && !name.contains(|c: char| c.is_ascii_lowercase());
        let sign = match () {
            _ if name.starts_with('-') => Sign::Option,
            _ if setting && !error() => Sign::Setting,
            _ => Sign::Told,
        };
        (apart && !self.near().is_empty()).then_some(sign)
    }

    /// `name=value; name=value`
    fn cookies(self) -> Vec<Range<usize>> {
        let line = self.line();
        let part = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
        let end = |c: char| c.is_whitespace() || c == ';' || c == ',' || QUOTES.contains(&c);
        let (mut places, mut next) = (Vec::new(), 0);
        while let Some(sign) = line[next..].find('=') {
            let name = line[next..next + sign].rsplit(|c| !part(c)).next();
            let name = name.unwrap_or_default().to_ascii_lowercase();
            let start = next + sign + 1;
            let start = start + usize::from(line[start..].starts_with(QUOTES));
            next = start + line[start..].find(end).unwrap_or(line.len() - start);
            let value = &line[start..next];
            if !ATTRIBUTES.contains(&name.as_str()) && !harmless::refers(value) {
                places.push(self.at + start..self.at + next);
            }
        }
        places
    }

    /// The lines of a YAML text. They stand further to the right than its name.
    fn block(self, front: Option<&str>) -> Option<Vec<Range<usize>>> {
        let mark = self.near().trim_end().strip_prefix(['|', '>'])?;
        if !mark.bytes().all(|c| b"+-0123456789".contains(&c)) {
            return None;
        }
        let front = front.unwrap_or_default();
        let column = front.find(|c| c != ' ' && c != '-').unwrap_or(front.len());
        let mut end = self.at;
        let mut places = Vec::new();
        for line in self.rest().split_inclusive('\n') {
            let start = end;
            end += line.len();
            let right = line.len() - line.trim_start().len();
            // The first one is the rest of the line with the name.
            if start == self.at || line.trim().is_empty() {
                continue;
            }
            if right <= column {
                break;
            }
            places.push(start + right..start + line.trim_end().len());
        }
        Some(places)
    }

    /// Goes on in the next line if this one ends here and that one belongs to it.
    fn next_line(&mut self, front: Option<&str>) -> bool {
        let line = self.near();
        let mut next = Self {
            at: self.at + line.len(),
            ..*self
        };
        let ends = matches!(line.trim_end(), "" | "[" | "(") && {
            next.take("\r");
            next.take("\n")
        };
        let column = |front: &str| front.len() - front.trim_start_matches(BLANKS).len();
        let right = next.skip(BLANKS);
        let deeper = front.is_none_or(|front| right > column(front));
        let below = ends && (deeper || next.rest().starts_with(QUOTES));
        if below {
            *self = next;
        }
        below
    }

    /// `name: Type = value`
    fn skip_type(&mut self) {
        let line = self.near();
        let part = |c: char| c.is_ascii_alphanumeric() || " _<>&'?[],|".contains(c);
        let (kind, rest) = line.split_at(line.find(|c| !part(c)).unwrap_or(line.len()));
        let assigns = rest.starts_with('=') && !rest[1..].starts_with(['=', '>']);
        if kind.ends_with(' ') && assigns {
            self.at += kind.len() + 1;
            self.skip(BLANKS);
        }
    }

    /// Goes to the quote in `Some("x")`, `["x"` or, if none is `open`, `b'x'`.
    fn unwrap(&mut self, open: impl Fn(char) -> bool) {
        let line = self.near();
        let Some(end) = line.find(QUOTES) else {
            return;
        };
        let front = line[..end].trim_end_matches('\\');
        let part = |c: u8| c.is_ascii_alphanumeric() || b"_:.!&([".contains(&c);
        let call = front.ends_with(['(', '[', '&']) && front.bytes().all(part);
        let prefix = ["b", "br", "f", "r", "rb", "u"].contains(&front);
        if call || prefix && !line[end..].starts_with(open) {
            self.at += front.len();
        }
    }

    /// Goes behind the quote here and its backslashes. A text can begin with
    /// three quotes.
    fn quote(&mut self) -> (usize, Option<char>) {
        let mut next = *self;
        let slashes = next.skip(&['\\']);
        let Some(quote) = next.rest().chars().next().filter(|c| QUOTES.contains(c)) else {
            return (0, None);
        };
        let same = next.rest().len() - next.rest().trim_start_matches(quote).len();
        next.at += if same < 3 { 1 } else { same };
        *self = next;
        (slashes, Some(quote))
    }

    /// Goes to the value behind its scheme. Some have a list of values up to
    /// the end of the line.
    fn skip_scheme(&mut self) -> bool {
        let scheme = self.near().split(' ').next().unwrap_or_default();
        let name = scheme.to_ascii_lowercase();
        let list = SIGNED.contains(&name.as_str());
        let there = scheme.len() < self.near().trim_end().len();
        if there && (list || SCHEMES.contains(&name.as_str())) {
            self.at += scheme.len();
            self.skip(BLANKS);
        }
        there && list
    }

    /// How long the value here is.
    fn length(self, quote: Option<char>, slashes: usize) -> usize {
        let Some(quote) = quote else {
            return length(self.rest());
        };
        // The end has as many backslashes as the start.
        let mut found = 0;
        for (at, c) in self.rest().char_indices() {
            let ends = match slashes {
                0 => found % 2 == 0,
                _ => found <= slashes,
            };
            if c == quote && ends {
                return at - if slashes > 0 { found } else { 0 };
            }
            if matches!(c, '\n' | '\r') {
                return self.rest()[..at].trim_end().len();
            }
            found = if c == '\\' { found + 1 } else { 0 };
        }
        self.rest().trim_end().len()
    }
}

/// How long a value without quotes is.
fn length(rest: &str) -> usize {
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
    let end = rest.char_indices().find(ends).map_or(rest.len(), |at| at.0);
    let closing = [',', ';', ')', ']', '}', '>', '.', ':'];
    rest[..end].trim_end_matches(closing).len()
}
