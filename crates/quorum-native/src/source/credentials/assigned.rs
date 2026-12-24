//! The value that a text gives to the name of a secret: in code, JSON, YAML,
//! settings, headers, options of a command, and sentences.
use super::known::{Known, Next};
use super::{BLANKS, QUOTES, Range, below, login, reach, value};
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

/// The real-looking values that a text gives to a name
#[derive(Default)]
pub(super) struct Found {
    pub(super) values: Vec<Range<usize>>,
    /// Those in the line of the name if a text seems to begin at its end. The
    /// quote behind `'Zm9vYmFyMTIzNA='` looks like that.
    pub(super) beside: Vec<Range<usize>>,
}

/// The real-looking values that the text gives to this name. Those of a cookie
/// that this found for a name in front of it are left out.
pub(super) fn values<'a>(known: &'a Known<'a>, word: &Range<usize>) -> Found {
    let text = known.text;
    let name = &text[word.clone()];
    let Some(password) = names_secret(name).filter(|_| !login::is_user(text, word)) else {
        return Found::default();
    };
    let mut rest = Rest(&text[word.end..]);
    rest.skip(&['\\']);
    let quoted = rest.skip(QUOTES);
    rest.skip(&[']', '*']);
    rest.skip(PARTICLES);
    let Some(mut sign) = rest.sign(name, quoted) else {
        return Found::default();
    };
    // Test runners say `PASS: TestLogin`.
    if name == "PASS" && sign != Sign::Joined {
        return Found::default();
    }
    rest.skip(BLANKS);
    let above = below::start_of_line(&text[..word.start]).unwrap_or_default();
    // `NAME=` can be an empty setting with the next one below.
    let below = below::next_line(above, known.at(rest.0), sign != Sign::Joined);
    rest.0 = &rest.0[below.unwrap_or_default()..];
    if matches!(sign, Sign::Listed | Sign::Told) && rest.key_of_value() {
        sign = Sign::Assigned;
    } else if sign == Sign::Told {
        let _ = rest.take("is ") || rest.take("was ");
    }
    let cookie = name.to_ascii_lowercase().ends_with("cookie");
    if sign == Sign::Listed {
        rest.unwrap();
        // Each value of a cookie has a name of its own.
        sign = if cookie { Sign::Assigned } else { sign };
    }
    let start = known.at(rest.0).at;
    let line = start..start + rest.line().len();
    let places = |line| match cookie {
        true => Rest::behind_equals(text, line),
        false => [Some(rest), rest.behind_type()]
            .into_iter()
            .flatten()
            .collect(),
    };
    let real = |place: Rest| {
        let (value, length) = place.value(known, sign, password, below.is_some())?;
        let start = text.len() - value.0.len();
        Some(start..start + length)
    };
    // A quote can belong to a text around the name, and `"""` in the next line
    // begins the description of a class.
    let open = |quote| !quoted && below::is_open(above, quote);
    let opens = below.is_none() && below::opens(known.at(rest.0));
    let starts = match opens {
        true => places(line.clone()),
        false => Vec::new(),
    };
    let lines = starts.into_iter().find_map(|place| {
        let start = text.len() - place.0.len();
        let lines = below::opened(above, known.at(place.0), open)?.into_iter();
        Some(lines.map(move |at| start + at.start..start + at.end))
    });
    let how = match (&below, &lines) {
        (None, None) => 0,
        (Some(_), _) => 1,
        (None, Some(_)) => 2,
    };
    let new = match cookie {
        true => known.to_judge(sign as usize * 3 + how, line),
        false => line,
    };
    let here = places(new).into_iter().filter_map(real).collect();
    let Some(lines) = lines else {
        return Found {
            values: here,
            ..Found::default()
        };
    };
    let form = sign.form(true);
    let real = |at: &Range<usize>| plausible(&text[at.clone()], form, password);
    Found {
        values: lines.filter(real).collect(),
        beside: here,
    }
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

impl Sign {
    fn form(self, quoted: bool) -> Form {
        match self {
            Self::Told | Self::Listed => Form::Told,
            _ if quoted => Form::Quoted,
            Self::Joined => Form::Joined,
            _ => Form::Bare,
        }
    }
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

    /// Goes to the quote in `Some("x")` or `b'x'`.
    fn unwrap(&mut self) {
        let end = reach(self.0).find(QUOTES).unwrap_or_default();
        let front = self.0[..end].trim_end_matches('\\');
        if below::wraps(front) {
            self.0 = &self.0[front.len()..];
        }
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

    /// The next part of this line
    fn line(self) -> &'a str {
        let near = reach(self.0);
        &near[..near.find('\n').unwrap_or(near.len())]
    }

    /// The places behind each `=` of this part: a cookie has several values.
    fn behind_equals(text: &'a str, part: Range<usize>) -> Vec<Self> {
        let equals = text[part.clone()].match_indices('=');
        equals
            .map(|(at, _)| Self(text[part.start + at + 1..].trim_start_matches(BLANKS)))
            .collect()
    }

    /// The place behind a type, which can stand between a name and its value
    fn behind_type(self) -> Option<Self> {
        let of_type = |c: char| c.is_ascii_alphanumeric() || " _<>&'?[]".contains(c);
        let line = self.line();
        let rest = &self.0[line.find(|c| !of_type(c))?..];
        let value = rest.strip_prefix('=')?;
        Some(Self(value.trim_start_matches(BLANKS)))
    }

    /// The place of the real-looking value here and how long it is. In the line
    /// below its name it has to stand alone, or be too long for a word.
    fn value(
        mut self,
        known: &Known,
        sign: Sign,
        password: bool,
        below: bool,
    ) -> Option<(Self, usize)> {
        let escaped = self.skip(&['\\']);
        let quote = self.0.chars().next().filter(|c| QUOTES.contains(c));
        self.0 = &self.0[quote.map_or(0, char::len_utf8)..];
        self.skip_scheme();
        if quote.is_none() && matches!(sign, Sign::Arrow | Sign::Listed) {
            return None;
        }
        let near = reach(self.0);
        let start = known.text.len() - self.0.len();
        let end = match quote {
            Some(quote) => near.find(|c| c == quote || c == '\n' || escaped && c == '\\'),
            None => Some(known.next(Next::EndOfValue, start) - start),
        };
        let value = &near[..end.unwrap_or(near.len()).min(near.len())];
        let rest = Self(&self.0[value.len()..]);
        let alone = !below || value.len() >= below::LONG || rest.ends_line();
        let real = alone && plausible(value, sign.form(quote.is_some()), password);
        real.then_some((self, value.len()))
    }

    /// `Token` in front of the value of a header
    fn skip_scheme(&mut self) {
        let behind = |scheme: &&str| {
            let (start, rest) = self.0.split_at_checked(scheme.len())?;
            let there = start.eq_ignore_ascii_case(scheme) && rest.starts_with(' ');
            there.then_some(rest.trim_start_matches(BLANKS))
        };
        self.0 = SCHEMES.iter().find_map(behind).unwrap_or(self.0);
    }

    /// Nothing but closing signs or a comment follows in this line.
    fn ends_line(mut self) -> bool {
        self.skip(&['"', '\'', '`', '\\', ',', ';', ')', ']', '}', ' ', '\t']);
        self.0.is_empty() || self.0.starts_with(['\n', '\r', '#']) || self.0.starts_with("//")
    }
}
