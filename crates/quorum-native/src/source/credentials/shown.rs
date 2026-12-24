//! Hides the values of secrets in a text whose rest somebody needs, like the
//! output of a failed check. Every line stays. Here the name of a secret
//! decides and not how its value looks: a word too much that is hidden does
//! less harm than a password that is shown.
use super::assigned::names_secret;
use super::value::{Form, plausible};
use super::{
    BLANKS, HIDDEN, QUOTES, Range, below, login, private_key, reach, real_values, service_key,
    words,
};

pub(super) mod harmless;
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
// So many different values are looked for in the rest of the text.
const AGAIN: usize = 64;
// So many letters tell enough about what stands behind a name.
const NEAR: usize = 200;
// No word is as long as this.
const LONG: usize = 20;
// A text is refused if one of these has a value that could be real.
const KNOWN: &[&str] = &[
    "password",
    "apikey",
    "token",
    "secret",
    "authorization",
    "비밀번호",
    "인증코드",
];

pub(super) fn without_values(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut end = 0;
    for at in joined(places(text)) {
        shown.push_str(&text[end..at.start]);
        shown.push_str(HIDDEN);
        end = at.end;
    }
    shown + &text[end..]
}

/// Everything that could be a secret. An empty line in a private key has an
/// empty place.
pub(super) fn places(text: &str) -> Vec<Range<usize>> {
    let mut places: Vec<_> = login::in_addresses(text).collect();
    places.extend(login::in_options(text));
    places.extend(login::real_in_options(text));
    let mut in_lists = Vec::new();
    let mut done = 0;
    for word in words(text) {
        if word.start < done {
            continue;
        }
        if service_key::may_be_key(text, &word) {
            done = end_of_key(text, &word);
            places.push(word.start..done);
            continue;
        }
        let found = values(text, &word);
        done = found.last().map_or(done, |at| at.end);
        match is_listed(text, &word) {
            true => in_lists.extend(found),
            false => places.extend(found),
        }
    }
    // And what looks like a secret in any other place
    for word in words(text) {
        let found = real_values(text, &word).into_iter();
        places.extend(found.map(|at| whole(text, at)));
    }
    places.extend(again(text, &places));
    // Such a value can be a common word. Nobody looks for it in the rest.
    places.extend(in_lists);
    places.extend(private_key::places(text));
    places
}

/// The text gives a value to one of the best known names, and nothing says that
/// it is harmless.
pub(super) fn assigns(text: &str) -> bool {
    words(text).any(|word| {
        let (name, end) = full_name(text, &word);
        let name = name.to_lowercase().replace(['_', '-'], "");
        text[end..].trim_start().starts_with(['=', ':'])
            && KNOWN.iter().any(|known| name.ends_with(known))
            && !values(text, &word).is_empty()
    })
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
    let long = |value: &str| {
        let gap = |c: char| c.is_whitespace() || c == '=';
        value.len() >= LONG && !value.trim_end_matches('=').contains(gap)
    };
    let mut values: Vec<_> = values
        .filter(|value| plausible(value, Form::Quoted, false) || long(value))
        .collect();
    values.sort_unstable();
    values.dedup();
    let values = values.into_iter().take(AGAIN);
    values
        .flat_map(|value| text.match_indices(value))
        .map(|(at, value)| at..at + value.len())
        .collect()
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

/// A place that the other rule found, up to the end of its value
fn whole(text: &str, at: Range<usize>) -> Range<usize> {
    let end = at.start + length(&text[at.start..]);
    at.start..end.max(at.end)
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
    /// `["name", "value"]`
    Listed,
    /// "The name is value"
    Told,
}

/// The values that the text gives to this name.
fn values(text: &str, word: &Range<usize>) -> Vec<Range<usize>> {
    let front = &text[..word.start];
    let (name, end) = full_name(text, word);
    let token = name.eq_ignore_ascii_case("token");
    if !is_secret(&name) || token && parsed(front) || login::is_user(text, word) {
        return Vec::new();
    }
    let mut at = At { text, at: end };
    at.skip(&['\\']);
    let quoted = at.skip(QUOTES) > 0;
    let line = below::start_of_line(front);
    let listed = is_listed(text, word);
    at.skip(&[']', '*', '?']);
    // `<password>x</password>`
    let tag = front.ends_with('<') && at.near().contains("</") && at.take(">");
    let sign = match () {
        _ if tag => Some(Sign::Equals),
        _ if listed => at.take(",").then_some(Sign::Listed),
        _ => at.sign(&name),
    };
    let Some(sign) = sign else {
        return Vec::new();
    };
    // `"$TOKEN" next`
    if front.ends_with(['$', '{']) && matches!(sign, Sign::Setting | Sign::Told) {
        return Vec::new();
    }
    at.skip(BLANKS);
    let cookie = name.to_ascii_lowercase().ends_with("cookie");
    if cookie && !listed && at.near().contains('=') {
        return at.cookies(at.line());
    }
    let assigned = listed || matches!(sign, Sign::Equals | Sign::Colon | Sign::Arrow);
    if let Some(lines) = at.block(line).filter(|_| assigned) {
        return lines;
    }
    if sign == Sign::Colon {
        at.skip_type();
    } else if sign == Sign::Told {
        let _ = at.take("is ") || at.take("was ");
    }
    let below = (assigned || at.near().starts_with('\\')) && at.next_line(line);
    if below && sign == Sign::Colon {
        at.skip_type();
    }
    // A quote that belongs to a text around the name
    let open = |quote| !quoted && line.is_some_and(|line| below::is_open(line, quote));
    let value = Value {
        at,
        length: 0,
        sign,
        quoted,
        bare: false,
        below,
        counted: counts(&name),
    };
    // `"""` in the next line begins the description of a class.
    let lines = (!below).then(|| at.opened(line, open)).flatten();
    if let Some(lines) = lines {
        let part = |(at, length)| Value {
            at,
            length,
            ..value
        };
        return lines
            .into_iter()
            .map(part)
            .filter_map(Value::place)
            .collect();
    }
    at.unwrap(open);
    let (slashes, quote) = at.quote();
    if slashes == 0 && quote.is_some_and(open) {
        return Vec::new();
    }
    let inside = &at.rest()[..at.length(quote, slashes)];
    // `Zm9vYmFyMTIzNA==` has no name.
    let named = inside.trim_end_matches('=').contains('=');
    if cookie && listed && quote.is_some() && named {
        return at.cookies(inside);
    }
    let start = at;
    if assigned && at.skip_scheme() {
        let list = at.line().trim_end();
        let hidden = harmless::word(list, true);
        return (!hidden)
            .then_some(at.at..at.at + list.len())
            .into_iter()
            .collect();
    }
    // The scheme can be all that stands in this line.
    let below = below || at.at > start.at && at.next_line(line);
    if at.near().is_empty() {
        at = start;
    }
    let schemed = listed && at.at > start.at;
    let value = Value {
        at,
        length: at.length(quote, slashes),
        sign: if schemed { Sign::Equals } else { sign },
        bare: quote.is_none(),
        below,
        ..value
    };
    value.place().into_iter().collect()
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
    fn place(self) -> Option<Range<usize>> {
        let start = self.at.at;
        self.is_secret().then_some(start..start + self.length)
    }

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
                        || self.below && !ends(next) && !harmless::made(value)
                }
                false => harmless::sentence(value),
            };
        !harmless
            && match self.sign {
                Sign::Equals | Sign::Colon | Sign::Setting => true,
                Sign::Compared => !self.bare,
                Sign::Arrow => self.quoted || !self.bare,
                Sign::Option => !value.starts_with('-'),
                // It can be a list of names as well.
                Sign::Listed => !self.bare && harmless::marked(value),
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

/// Whether this word is the end of a name in quotes with a comma behind it.
fn is_listed(text: &str, word: &Range<usize>) -> bool {
    let rest = text[word.end..].trim_start_matches('\\');
    let next = rest.trim_start_matches(QUOTES);
    next.len() < rest.len() && next.starts_with(',') && {
        let line = below::start_of_line(&text[..word.start]).unwrap_or_default();
        let quote = line.rfind(QUOTES);
        quote.is_some_and(|at| !line[at..].contains(char::is_whitespace))
    }
}

/// Nothing but closing signs or a comment follows in this line.
fn ends(line: &str) -> bool {
    let signs = |c: char| c.is_whitespace() || "\"'`,;)]}".contains(c);
    let rest = line.trim_start_matches(signs);
    rest.is_empty() || rest.starts_with(['#', '/'])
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

    /// `name=value; name=value` in this text, which begins here
    fn cookies(self, line: &str) -> Vec<Range<usize>> {
        let part = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
        let end = |c: char| c.is_whitespace() || c == ';' || c == ',' || QUOTES.contains(&c);
        let (mut places, mut next) = (Vec::new(), 0);
        while let Some(sign) = line[next..].find('=') {
            let front = &line[next..next + sign];
            let name = front.rsplit(|c| !part(c)).next();
            let name = name.unwrap_or_default().to_ascii_lowercase();
            let sign = next + sign;
            let start = sign + 1 + usize::from(line[sign + 1..].starts_with(QUOTES));
            next = start + line[start..].find(end).unwrap_or(line.len() - start);
            let value = &line[start..next];
            let whole = front.rsplit(end).next().unwrap_or_default();
            if harmless::filled_up(whole, value) {
                places.push(self.at + sign - whole.len()..self.at + next);
            } else if !ATTRIBUTES.contains(&name.as_str()) && !harmless::refers(value) {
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
        let mut end = self.at;
        let mut places = Vec::new();
        for line in self.rest().split_inclusive('\n') {
            let start = end;
            end += line.len();
            let same = below::front(front, line);
            let text = line[same..].trim();
            // The first one is the rest of the line with the name.
            if start == self.at || text.is_empty() {
                continue;
            }
            let right = line.len() - line[same..].trim_start().len();
            let name = front[same..].find(|c| c != ' ' && c != '-');
            if right <= name.map_or(front.len(), |at| same + at) {
                break;
            }
            if !harmless::word(text, true) {
                places.push(start + right..start + line.trim_end().len());
            }
        }
        Some(places)
    }

    /// Goes on in the next line if this one ends here and that one belongs to it.
    fn next_line(&mut self, front: Option<&str>) -> bool {
        let next = below::next_line(front.unwrap_or_default(), self.rest(), front.is_none());
        self.at += next.unwrap_or_default();
        next.is_some()
    }

    /// The lines of a text that begins below this place, and their lengths
    fn opened(
        self,
        front: Option<&str>,
        open: impl Fn(char) -> bool,
    ) -> Option<Vec<(Self, usize)>> {
        let lines = below::opened(front.unwrap_or_default(), self.rest(), open)?;
        let part = |line: Range<usize>| {
            let (mut at, end) = (self, self.at + line.end);
            at.at += line.start;
            at.skip_scheme();
            // Behind a scheme that stands alone it left out the blanks as well.
            at.at = at.at.min(end);
            (at, end - at.at)
        };
        Some(lines.into_iter().map(part).collect())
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
        let call = front.ends_with(['(', '[', '&']);
        if below::wraps(front) && (call || !line[end..].starts_with(open)) {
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
        let line = self.near().trim_end();
        let scheme = line.split(' ').next().unwrap_or_default();
        let name = scheme.to_ascii_lowercase();
        let list = SIGNED.contains(&name.as_str()) && scheme.len() < line.len();
        if list || SCHEMES.contains(&name.as_str()) {
            self.at += scheme.len();
            self.skip(BLANKS);
        }
        list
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
            || *c == '<' && next == Some('/') && *at > 0
            || ";&,".contains(*c) && name(*c, reach(after))
            || *c == ',' && after.starts_with(QUOTES)
            || ")]}".contains(*c) && next.is_some_and(|next| ")]},;.:".contains(next))
    };
    let end = rest.char_indices().find(ends).map_or(rest.len(), |at| at.0);
    let closing = [',', ';', ')', ']', '}', '>', '.', ':'];
    rest[..end].trim_end_matches(closing).len()
}
