//! The value that a text gives to the name of a secret: in code, JSON, YAML,
//! settings, headers, options of a command, and sentences.
use super::{BLANKS, QUOTES, Range, login, reach, value};
use value::{Form, plausible};

// Names of values that people choose. Digits alone can be one, too.
const PASSWORDS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "passcode",
    "비밀번호",
    "암호",
    "인증코드",
    "인증번호",
];

const SECRETS: &[&str] = &[
    "token",
    "secret",
    "apikey",
    "accesskey",
    "secretkey",
    "privatekey",
    "encryptionkey",
    "signingkey",
    "masterkey",
    "authorization",
    "credential",
    "credentials",
    "cookie",
    "sessionid",
    "connectionstring",
];

// At the end of such a name they make it the name of something else.
const ABOUT: &[&str] = &[
    "at", "count", "endpoint", "expires", "expiry", "field", "file", "header", "length", "limit",
    "name", "path", "policy", "ref", "ttl", "type", "uri", "url", "version",
];

// A word with a number is shorter.
const LONG: usize = 12;
// Words in front of the value of a header.
const SCHEMES: &[&str] = &["apikey", "digest", "jwt", "key", "token"];
const PARTICLES: &[char] = &['은', '는', '이', '가', '을', '를', '의', '도'];

/// Whether a word names a secret, and if it is one that people choose.
pub(super) fn names_secret(word: &str) -> Option<bool> {
    // dbPassword, DB_PASSWORD and db-password are the same name.
    let mut parted = String::new();
    for c in word.trim_end_matches(PARTICLES).chars() {
        if c.is_uppercase() && parted.ends_with(char::is_lowercase) {
            parted.push('_');
        }
        parted.push(c);
    }
    let parted = parted.to_lowercase();
    let (mut name, mut last, mut secret) = (String::new(), "", false);
    let ends = |name: &str, list: &[&str]| list.iter().any(|word| name.ends_with(word));
    for part in parted.split(['_', '-']) {
        last = part.trim_end_matches(|c: char| c.is_ascii_digit());
        name.push_str(last);
        // DB_PASS, but no bypass
        secret |= ends(&name, PASSWORDS) || ends(&name, SECRETS) || last == "pass";
    }
    (secret && !ABOUT.contains(&last)).then(|| ends(&name, PASSWORDS))
}

/// The real-looking values that the text gives to this name.
pub(super) fn values(text: &str, word: &Range<usize>) -> Vec<Range<usize>> {
    let name = &text[word.clone()];
    let Some(password) = names_secret(name).filter(|_| !login::is_user(text, word)) else {
        return Vec::new();
    };
    let mut rest = Rest(&text[word.end..]);
    rest.skip(&['\\']);
    let quoted = rest.skip(QUOTES);
    rest.skip(&[']', '*']);
    rest.skip(PARTICLES);
    let Some(mut sign) = rest.sign(name, quoted) else {
        return Vec::new();
    };
    // Test runners say `PASS: TestLogin`.
    if name == "PASS" && sign != Sign::Joined {
        return Vec::new();
    }
    rest.skip(BLANKS);
    let line = || {
        text[..word.start]
            .rsplit(['\n', '\r'])
            .next()
            .unwrap_or_default()
    };
    // `NAME=` can be an empty setting with the next one below.
    let below = rest.next_line(|| (sign == Sign::Joined).then(line));
    if matches!(sign, Sign::Listed | Sign::Told) && rest.key_of_value() {
        sign = Sign::Assigned;
    } else if sign == Sign::Told {
        let _ = rest.take("is ") || rest.take("was ");
    }
    let cookie = name.to_ascii_lowercase().ends_with("cookie");
    let places = (!cookie).then_some(rest).into_iter();
    let places = places.chain(rest.behind_equals(cookie));
    let real = |place: Rest| {
        let (value, length) = place.value(sign, password, below)?;
        let start = text.len() - value.0.len();
        Some(start..start + length)
    };
    places.filter_map(real).collect()
}

/// A line belongs to the one above if it stands further to the right, begins
/// with a quote or is nothing but a value.
pub(super) fn belongs(above: &str, front: &str, line: &str) -> bool {
    let column = |line: &str| {
        let blanks = line.chars().take_while(|c| BLANKS.contains(c));
        blanks.map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>()
    };
    column(front) > column(above) || line.starts_with(QUOTES) || only_value(line)
}

/// `9f86d081884c7d65`, but not `BUILD_ID=9f86d081884c7d65` or `version2:`
fn only_value(text: &str) -> bool {
    let line = reach(text).lines().next().unwrap_or_default().trim_end();
    let name = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
    let behind = line.trim_start_matches(name);
    let setting = behind.starts_with(':')
        || behind.starts_with('=') && !behind.trim_start_matches('=').is_empty();
    line.len() >= LONG
        && line.contains(|c: char| c.is_ascii_digit())
        && !line.contains(char::is_whitespace)
        && !setting
}

/// How a name and its value stand together.
#[derive(Clone, Copy, PartialEq)]
enum Sign {
    /// `NAME=value`
    Joined,
    /// `name: value`, `name = value`, `--name value` and `NAME value`
    Assigned,
    /// `'name' => 'value'`
    Arrow,
    /// `"name", "value"`
    Listed,
    /// "The name is value"
    Told,
}

/// What is left of the text.
#[derive(Clone, Copy)]
struct Rest<'a>(&'a str);

impl<'a> Rest<'a> {
    /// Leaves out these signs and tells whether there were any.
    fn skip(&mut self, signs: &[char]) -> bool {
        let rest = self.0.trim_start_matches(signs);
        let any = rest.len() < self.0.len();
        self.0 = rest;
        any
    }

    fn take(&mut self, start: &str) -> bool {
        let rest = self.0.strip_prefix(start);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    fn sign(&mut self, name: &str, quoted: bool) -> Option<Sign> {
        let apart = self.skip(BLANKS);
        // Comparisons and paths of modules assign nothing.
        let other = ["==", "=~", "::"];
        if other.iter().any(|sign| self.0.starts_with(sign)) {
            return None;
        }
        if self.take("=>") {
            return Some(Sign::Arrow);
        }
        if self.take("=") {
            let joined = !apart && !self.0.starts_with(BLANKS);
            return Some(if joined { Sign::Joined } else { Sign::Assigned });
        }
        if self.take(":=") || self.take(":") {
            return Some(Sign::Assigned);
        }
        if quoted && self.take(",") {
            return Some(Sign::Listed);
        }
        if self.0.starts_with(['\n', '\r']) {
            return Some(Sign::Told);
        }
        let setting = name.is_ascii() && !name.contains(|c: char| c.is_ascii_lowercase());
        let given = setting || name.starts_with("--");
        apart.then_some(if given { Sign::Assigned } else { Sign::Told })
    }

    /// Goes on in the next line if this one ends here. If there is a line to
    /// `compare` with, the next one has to belong to it.
    fn next_line<'b>(&mut self, compare: impl Fn() -> Option<&'b str>) -> bool {
        // YAML and code write these in front of a text in the lines below.
        let rest = self.0.trim_start_matches(['|', '>', '-', '+', '(', '[']);
        let next = rest.trim_start();
        let gap = &rest[..rest.len() - next.len()];
        let Some((_, front)) = gap.rsplit_once(['\n', '\r']) else {
            return false;
        };
        let belongs = compare().is_none_or(|line| belongs(line, front, next));
        if belongs {
            self.0 = next;
        }
        belongs
    }

    /// `"value": …` behind `"name": "TOKEN"`
    fn key_of_value(&mut self) -> bool {
        let mut rest = *self;
        rest.skip(QUOTES);
        let named = rest.take("value");
        rest.skip(QUOTES);
        rest.skip(BLANKS);
        let key = named && (rest.take(":") || rest.take("="));
        if key {
            rest.skip(BLANKS);
            *self = rest;
        }
        key
    }

    /// The places behind each `=` of this line: a type can stand between a
    /// name and its value, and a cookie has several values.
    fn behind_equals(self, cookie: bool) -> impl Iterator<Item = Self> {
        let of_type = |c: char| c.is_ascii_alphanumeric() || " _<>&'?[]".contains(c);
        let mut open = true;
        let line = reach(self.0).char_indices().take_while(move |(_, c)| {
            let part = open && *c != '\n';
            open = cookie || of_type(*c);
            part
        });
        line.filter(|(_, c)| *c == '=')
            .map(move |(at, _)| Self(self.0[at + 1..].trim_start_matches(BLANKS)))
    }

    /// The place of the real-looking value here and how long it is. In the line
    /// below its name it has to stand alone, or be too long for a word.
    fn value(mut self, sign: Sign, password: bool, below: bool) -> Option<(Self, usize)> {
        let escaped = self.skip(&['\\']);
        let quote = self.0.chars().next().filter(|c| QUOTES.contains(c));
        self.0 = &self.0[quote.map_or(0, char::len_utf8)..];
        self.skip_scheme();
        let end = |c: char| match quote {
            Some(quote) => c == quote || c == '\n' || escaped && c == '\\',
            None => c.is_whitespace() || ",;)}\"'`\\".contains(c),
        };
        let value = reach(self.0).split(end).next()?;
        let form = match (sign, quote) {
            (Sign::Arrow | Sign::Listed, None) => return None,
            (Sign::Told | Sign::Listed, _) => Form::Told,
            (_, Some(_)) => Form::Quoted,
            (Sign::Joined, _) => Form::Joined,
            _ => Form::Bare,
        };
        let rest = Self(&self.0[value.len()..]);
        let alone = !below || value.len() >= LONG || rest.ends_line();
        let real = alone && plausible(value, form, password);
        real.then_some((self, value.len()))
    }

    /// `Token` in front of the value of a header
    fn skip_scheme(&mut self) {
        let scheme = reach(self.0).split(' ').next().unwrap_or_default();
        let rest = &self.0[scheme.len()..];
        if rest.starts_with(' ') && SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
            self.0 = rest.trim_start_matches(BLANKS);
        }
    }

    fn ends_line(mut self) -> bool {
        self.skip(&['"', '\'', '`', '\\', ',', ';', ')', ']', '}', ' ', '\t']);
        self.0.is_empty() || self.0.starts_with(['\n', '\r'])
    }
}
