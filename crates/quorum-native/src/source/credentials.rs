//! Real keys and passwords in a text. Documents, code and logs name passwords
//! and tokens all the time, so the value decides and not the word.
use std::ops::Range;
use value::{Form, placeholder, plausible};

mod assigned;
mod shown;
#[cfg(test)]
mod tests;
mod value;
pub(crate) use shown::hide_values;

/// Stands where a line was hidden.
pub(crate) const HIDDEN: &str = "[redacted]";

// How the keys of common services begin, and how long they are at least.
const KEYS: &[(&str, usize)] = &[
    ("github_pat_", 11),
    ("ghp_", 14),
    ("gho_", 14),
    ("ghu_", 14),
    ("ghs_", 14),
    ("ghr_", 14),
    ("glpat-", 20),
    ("sk-", 14),
    ("sk_live_", 20),
    ("rk_live_", 20),
    ("AKIA", 20),
    ("ASIA", 20),
    ("AIza", 35),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("xoxa-", 20),
    ("xapp-", 20),
    ("npm_", 36),
    ("hf_", 30),
];

// A login for this computer is no secret.
const LOCAL: &[&str] = &["localhost", "127.0.0.1", "[::1]"];
// So many bytes behind a name are enough to judge its value.
const REACH: usize = 1024;
const QUOTES: &[char] = &['"', '\'', '`'];
const BLANKS: &[char] = &[' ', '\t'];

pub(crate) fn contains_credential(text: &str) -> bool {
    !found(text).is_empty()
}

/// The text without the lines that hold a real-looking key or password, and
/// how many lines that were.
pub(crate) fn hide_credentials(text: &str) -> (String, usize) {
    let mut found = found(text);
    found.sort_unstable_by_key(|at| at.start);
    // None of them goes on in the next line.
    let mut found = found.into_iter().peekable();
    let (mut hidden, mut end) = (0, 0);
    let lines = text.split_inclusive('\n').map(|line| {
        end += line.len();
        let secrets = std::iter::from_fn(|| found.next_if(|at| at.start < end));
        if secrets.count() > 0 {
            hidden += 1;
            return HIDDEN;
        }
        line.trim_end_matches(['\n', '\r'])
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    (text, hidden)
}

/// A key of a common service or a private key. Nothing else looks like one.
pub(crate) fn contains_key(text: &str) -> bool {
    text.contains("PRIVATE KEY-----") || words(text).any(|word| is_key(text, &word))
}

/// An address that hands over a secret as a parameter, whatever its value.
pub(crate) fn hands_over_secret(url: &str) -> bool {
    url.split(['?', '&', '#', ';'])
        .skip(1)
        .filter_map(|part| part.split_once('='))
        .any(|(name, _)| assigned::names_secret(name).is_some())
}

/// Where the keys and passwords stand.
fn found(text: &str) -> Vec<Range<usize>> {
    let mut found = private_keys(text);
    found.extend(addresses(text));
    found.extend(logins(text));
    for word in words(text) {
        if is_key(text, &word) {
            found.push(word);
        } else {
            found.extend(in_header(text, &word));
            found.extend(assigned::values(text, &word));
        }
    }
    found
}

/// The words of a text. Those in Latin letters end where others begin, because
/// Korean particles follow without a space.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut next = 0;
    std::iter::from_fn(move || {
        let start = next + text[next..].find(part)?;
        let rest = &text[start..];
        let ascii = rest.starts_with(|c: char| c.is_ascii());
        let end = rest.find(|c: char| !part(c) || c.is_ascii() != ascii);
        next = start + end.unwrap_or(rest.len());
        Some(start..next)
    })
}

fn is_key(text: &str, word: &Range<usize>) -> bool {
    let key = &text[word.clone()];
    // Both parts of a signed token are JSON in Base64.
    if key.starts_with("eyJ") {
        return text[word.end..].starts_with(".eyJ");
    }
    let known = |(start, length): &(&str, usize)| {
        key.starts_with(start) && key.len() >= *length && (!start.ends_with('-') || numbered(key))
    };
    let example = || key.ends_with("EXAMPLE") || key.to_ascii_lowercase().contains("xxxx");
    KEYS.iter().any(known) && !example()
}

/// Unlike `sk-fading-circle`, which is a style of a web page
fn numbered(key: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    key.split(['-', '_'])
        .any(|part| part.len() >= 8 && part.contains(digit))
}

// The first and the last line of a private key and all that belongs to it. A
// text can also just mention how such a key begins.
fn private_keys(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let (mut end, mut inside) = (0, false);
    for line in text.split_inclusive('\n') {
        let start = end;
        end += line.len();
        let border = line.contains("PRIVATE KEY-----");
        inside = match border {
            true => line.contains("-----BEGIN") && !line.contains("-----END"),
            false => inside && of_key(line),
        };
        if border || inside {
            found.push(start..end);
        }
    }
    found
}

fn of_key(line: &str) -> bool {
    let line = line
        .trim()
        .trim_matches(['"', '\'', '`', '+', ',', '\\', ' ']);
    let line = line.strip_suffix("\\n").unwrap_or(line);
    let base64 = |c: char| c.is_ascii_alphanumeric() || "+/=".contains(c);
    line.chars().all(base64) || line.starts_with("Proc-Type:") || line.starts_with("DEK-Info:")
}

// scheme://user:password@host
fn addresses(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    text.match_indices("://").filter_map(|(at, sign)| {
        let start = at + sign.len();
        let end = |c: char| c == '/' || c.is_whitespace() || "\"'`<>".contains(c);
        let place = text[start..].split(end).next()?;
        let (login, host) = place.rsplit_once('@')?;
        let real = match login.split_once(':') {
            Some((user, password)) => is_login(user, password, host),
            None => login.len() >= 16 && plausible(login, Form::Bare, false),
        };
        real.then(|| start..start + place.len())
    })
}

// Everybody knows `postgres:postgres` and `user:pass`.
fn is_login(user: &str, password: &str, host: &str) -> bool {
    let name = host.split(':').next().unwrap_or_default();
    !password.is_empty()
        && password != user
        && password != "pass"
        && !password.starts_with(['$', '{', '%'])
        && !placeholder(password)
        && !placeholder(name)
        && !LOCAL.iter().any(|local| host.starts_with(local))
}

// curl -u user:password
fn logins(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let options = ["-u ", "--user "].into_iter();
    let places = options.flat_map(|option| text.match_indices(option));
    places.filter_map(|(at, option)| {
        let line = reach(&text[at + option.len()..]).lines().next()?;
        let login = line.trim_start_matches([' ', '"', '\'']);
        let begin = at + option.len() + line.len() - login.len();
        let login = login.split([' ', '"', '\'']).next()?;
        let (_, password) = login.split_once(':')?;
        let local = LOCAL.iter().any(|name| line.contains(name));
        (!local && plausible(password, Form::Bare, false)).then(|| begin..begin + login.len())
    })
}

// Authorization: Bearer <value>
fn in_header(text: &str, scheme: &Range<usize>) -> Option<Range<usize>> {
    let name = &text[scheme.clone()];
    if !name.eq_ignore_ascii_case("bearer") && !name.eq_ignore_ascii_case("basic") {
        return None;
    }
    let rest = text[scheme.end..].trim_start_matches(BLANKS);
    let begin = text.len() - rest.len();
    let end = |c: char| c.is_whitespace() || QUOTES.contains(&c) || c == '\\';
    let value = reach(rest).split(end).next()?;
    (value.len() >= 12 && plausible(value, Form::Bare, false)).then(|| begin..begin + value.len())
}

/// The next part of the text. A single line can be a whole file with
/// thousands of names.
fn reach(text: &str) -> &str {
    let mut end = text.len().min(REACH);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
