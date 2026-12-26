//! What stands behind the name of a secret and is none: a type, a reference,
//! an example, or the next word of a sentence.
use super::{Known, Next, Part, names_secret};
use crate::source::credentials::value::{is_type, placeholder};

// What somebody says about a secret, and types and words of a language
const WORDS: &[&str] = &[
    "accepted",
    "any",
    "array",
    "async",
    "auth",
    "await",
    "bad",
    "basic",
    "bearer",
    "blank",
    "bool",
    "boolean",
    "buffer",
    "byte",
    "bytes",
    "changeme",
    "char",
    "correct",
    "default",
    "denied",
    "digest",
    "disabled",
    "dummy",
    "empty",
    "enabled",
    "error",
    "example",
    "expected",
    "expired",
    "failed",
    "fake",
    "false",
    "forbidden",
    "found",
    "function",
    "got",
    "hash",
    "header",
    "hidden",
    "id",
    "include",
    "incorrect",
    "inherit",
    "int",
    "integer",
    "invalid",
    "key",
    "long",
    "masked",
    "match",
    "mismatch",
    "missing",
    "mock",
    "mut",
    "name",
    "never",
    "new",
    "nil",
    "none",
    "null",
    "number",
    "object",
    "off",
    "ok",
    "omit",
    "optional",
    "passed",
    "placeholder",
    "read-only",
    "read-write",
    "received",
    "redacted",
    "rejected",
    "removed",
    "required",
    "revoked",
    "same-origin",
    "sample",
    "session",
    "set",
    "short",
    "static",
    "str",
    "string",
    "test",
    "text",
    "true",
    "typeof",
    "uint8array",
    "unauthorized",
    "undefined",
    "unique",
    "unknown",
    "unset",
    "uuid",
    "valid",
    "value",
    "varchar",
    "void",
    "weak",
    "wrong",
    "yes",
];
// They make a sentence.
const LINKS: &[&str] = &[
    "a", "after", "an", "and", "are", "as", "at", "be", "before", "but", "by", "can", "cannot",
    "could", "does", "for", "from", "has", "have", "if", "in", "is", "it", "least", "less", "max",
    "maximum", "may", "min", "minimum", "more", "must", "no", "not", "of", "on", "only", "or",
    "per", "should", "than", "that", "the", "this", "to", "too", "until", "was", "when", "while",
    "will", "with", "without", "would", "your",
];
// `config.auth` and `this.value`
const OBJECTS: &[&str] = &[
    "args", "body", "config", "context", "ctx", "data", "env", "github", "options", "opts", "os",
    "params", "process", "props", "req", "request", "res", "response", "secrets", "self",
    "settings", "state", "this", "user", "vars",
];
const UNITS: &[&str] = &[
    "b", "bit", "bits", "bytes", "chars", "d", "days", "h", "hours", "kb", "m", "mb", "min",
    "minutes", "ms", "s", "sec", "seconds",
];

/// Nobody can use this value as a secret. With `digits` a number could be one.
/// Many values can end in the same place, so whatever goes through a whole one
/// stops at the first name in it.
pub(super) fn word(value: &Part, digits: bool) -> bool {
    let word = value.word();
    // A text in another script is a label.
    word.is_empty()
        || value.has(Next::Wide)
        || refers(value)
        || number(word, digits)
        || filler(word)
}

/// The same for a text of its own
pub(in super::super) fn text(value: &str) -> bool {
    word(&Known::new(value).all(), true)
}

/// `$KEY`, `${KEY}`, `%KEY%`, `<key>`, `{key}`, `[…]`, a path or an address
pub(super) fn refers(part: &Part) -> bool {
    let value = part.text();
    // A password can begin with this sign as well.
    let variable = |rest: &str| {
        let name = named(rest, &[]);
        name.is_some_and(|name| {
            !name.contains(|c: char| c.is_ascii_lowercase()) || names_only(name)
        })
    };
    let percent = || {
        let ends = value.ends_with('%');
        value.len() < 4 || ends && named(value.trim_start_matches('%'), &['%']).is_some()
    };
    let bracket = || {
        let signs = ['<', '>', '{', '}', '[', ']', ' '];
        let inside = value.trim_start_matches(signs);
        let start = inside.len() - inside.trim_start_matches('/').len();
        inside.is_empty()
            || named(&inside[start..], &signs)
                .is_some_and(|name| !holds_made(&inside[..start + name.len()]))
    };
    let path = ["/", "./", "../", "~/"].iter();
    // The rule of `random_path` for a value that can be long
    let random = || {
        let all = part.has(Next::Digit) && part.has(Next::Small) && part.has(Next::Capital);
        value.len() >= 20 && all && !part.has(Next::Dot)
    };
    value.is_empty()
        || ["${", "$("].iter().any(|start| value.starts_with(start))
        || value.strip_prefix('$').is_some_and(variable)
        || value.starts_with('%') && percent()
        || value.starts_with(['<', '{', '[']) && bracket()
        || part.has(Next::Address)
        || path.copied().any(|start| value.starts_with(start)) && !random()
}

/// The name that is all of this text but for such signs at its end
fn named<'a>(text: &'a str, signs: &[char]) -> Option<&'a str> {
    let part = |c: char| c.is_ascii_alphanumeric() || "_-. :".contains(c);
    let (name, rest) = text.split_at(text.find(|c| !part(c)).unwrap_or(text.len()));
    let name = name.trim_end_matches(signs);
    (!name.is_empty() && rest.trim_start_matches(signs).is_empty()).then_some(name)
}

/// `<9f86d081884c7d65>`, but not `<api-key-v2>`
fn holds_made(inside: &str) -> bool {
    let mut parts = inside.split(|c: char| !c.is_ascii_alphanumeric());
    parts.any(made) || inside.len() > 20 && made(inside)
}

/// Counts, times and places in a file
fn number(word: &str, secret: bool) -> bool {
    let other = |c: char| !c.is_ascii_digit() && !".,:/%-".contains(c);
    let (count, unit) = word.split_at(word.find(other).unwrap_or(word.len()));
    let digits = count.bytes().filter(u8::is_ascii_digit).count();
    digits > 0
        && match unit {
            "" => !secret || digits < 4,
            unit => is_one(unit, UNITS),
        }
}

/// `required`, `authToken`, `YOUR_API_KEY` or `login.password`
fn filler(word: &str) -> bool {
    if is_one(word, WORDS) || word.len() > 2 && word.bytes().all(|c| matches!(c, b'x' | b'X')) {
        return true;
    }
    let part = |c: u8| c.is_ascii_alphabetic() || b"_-.".contains(&c);
    word.bytes().all(part) && {
        let name = word.rsplit('.').next().unwrap_or_default();
        let parted = name.contains(['_', '-']) || camel(name);
        let constant = parted && !name.contains(|c: char| c.is_ascii_lowercase());
        names_only(&word.to_ascii_lowercase()) || constant || parted && placeholder(name)
    }
}

fn is_one(word: &str, list: &[&str]) -> bool {
    list.iter().any(|one| one.eq_ignore_ascii_case(word))
}

/// The next word of a sentence
pub(super) fn link(value: &Part) -> bool {
    is_one(value.word(), LINKS)
}

/// `password`, `user_token`, but not `mypassword`
fn names_only(lower: &str) -> bool {
    let last = lower.rsplit(['_', '-', '.']).next().unwrap_or_default();
    let exact = [
        "token",
        "secret",
        "password",
        "passwd",
        "passphrase",
        "credentials",
    ];
    exact.contains(&last) || last.len() < lower.len() && names_secret(lower).is_some()
}

/// `Enter your password`
pub(super) fn sentence(value: &str) -> bool {
    let word = |part: &str| {
        let part = part.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let part = part.to_ascii_lowercase();
        LINKS.contains(&part.as_str()) || names_only(&part)
    };
    value.contains(' ') && value.split(' ').any(word)
}

/// Whether nothing in this line looks like the rest of a value from the line
/// above. That would stand at its start.
pub(super) fn next_sentence(line: &Part) -> bool {
    let first = line.text().split(|c: char| !c.is_ascii_alphanumeric());
    !first.take(1).any(made) && (word(line, true) || sentence(line.text()))
}

/// "bearer tokens" or `Bearer realm="app"`
pub(in super::super) fn behind_bearer(value: &str) -> bool {
    let next = value.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let short = next.len() <= 16 && !next.bytes().skip(1).any(|c| c.is_ascii_uppercase());
    let parameters = ["error", "realm=", "resource_metadata=", "scope="];
    text(value) || short && plain(next) || parameters.iter().any(|name| value.starts_with(name))
}

pub(super) fn plain(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word
            .bytes()
            .all(|c| c.is_ascii_alphabetic() || b"-'".contains(&c))
}

/// The first word of a sentence, or a number that it counts with
pub(super) fn told(value: &str, next: &str) -> bool {
    let next = next.strip_prefix(' ').unwrap_or_default();
    let next = next.split(' ').next().unwrap_or_default();
    let next = next.trim_end_matches([',', '.', ';', '!', '?', ')']);
    let small = next.starts_with(|c: char| c.is_ascii_lowercase());
    small && plain(next) && (plain(value) || value.bytes().all(|c| c.is_ascii_digit()))
}

/// Whether the signs behind this text are the end of it: `Zm9vYmFyMTIzNA==`
pub(super) fn filled_up(front: &str, behind: &str) -> bool {
    let signs = !front.is_empty() && !behind.is_empty() && behind.bytes().all(|c| c == b'=');
    signs || behind.is_empty() && front.len() >= 16 && made(front)
}

/// A digit or a sign, unlike the names of most things
pub(super) fn marked(value: &str) -> bool {
    let sign = |c: char| c.is_ascii_graphic() && !c.is_ascii_alphabetic();
    value.contains(|c| sign(c) && !"-_.".contains(c))
}

/// The same as `made` for a value that can be long
pub(super) fn has_made(value: &Part) -> bool {
    match value.at.len() {
        ..11 => made(value.text()),
        _ => value.has(Next::Digit) && (value.has(Next::Small) || value.has(Next::Capital)),
    }
}

/// Letters and digits in one word, unlike `sha256sum`
pub(super) fn made(value: &str) -> bool {
    let has = |part: fn(&u8) -> bool| value.bytes().any(|c| part(&c));
    let methods = [
        "sha", "md5", "argon", "utf", "base", "bcrypt", "oauth", "rs", "hs", "es",
    ];
    let lower = value.to_ascii_lowercase();
    let method = value.len() < 11 && methods.iter().any(|start| lower.starts_with(start));
    value.len() >= 6 && has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic) && !method
}

/// `config.token`, `keys[0]`, `read(x)`, `HeaderValue`, `Option<String>`,
/// `libc::u32`, or the name of the next entry
pub(super) fn code(line: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || "_.$".contains(c);
    let (name, rest) = line.split_at(line.find(|c| !part(c)).unwrap_or(line.len()));
    let closed = |open: &str, close: char| {
        let end = rest.starts_with(open).then(|| rest.find(close)).flatten();
        let next = end.and_then(|end| rest[end + close.len_utf8()..].chars().next());
        end.is_some() && !next.is_some_and(char::is_alphanumeric)
    };
    let next = rest.strip_prefix(':');
    let key = next.is_some_and(|next| next.is_empty() || next.starts_with(' '));
    let mut path = name.split('.');
    let first = path.next().unwrap_or_default();
    let last = path.next_back().unwrap_or_default();
    let object = OBJECTS.contains(&first) || names_only(&last.to_ascii_lowercase());
    // A value can have signs behind its first letters.
    let whole =
        !rest.starts_with(|c: char| c.is_ascii_graphic() && !"()<>[]{},;:?|'\"`".contains(c));
    let kind = whole && camel(name) && is_type(name);
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && (closed("(", ')')
            || closed("!(", ')')
            || closed("[", ']')
            || closed("<", '>') && !rest.starts_with("</")
            || rest.starts_with("::")
            || key
            || kind
            || !last.is_empty() && (object || names_secret(last).is_some()))
}

/// `authToken`
fn camel(name: &str) -> bool {
    let next = |pair: &[u8]| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase();
    name.as_bytes().windows(2).any(next)
}
