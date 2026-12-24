//! What stands behind the name of a secret and is none: a type, a reference,
//! an example, or the next word of a sentence.
use super::names_secret;
use crate::source::credentials::value::{is_type, placeholder, random_path};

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
pub(in super::super) fn word(value: &str, digits: bool) -> bool {
    let word = value.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    // A text in another script is a label.
    word.is_empty() || !value.is_ascii() || refers(value) || number(word, digits) || filler(word)
}

/// `$KEY`, `${KEY}`, `%KEY%`, `<key>`, `{key}`, `[…]`, a path or an address
pub(super) fn refers(value: &str) -> bool {
    let name = |text: &str| {
        let part = |c: u8| c.is_ascii_alphanumeric() || b"_-. :".contains(&c);
        !text.is_empty() && text.bytes().all(part)
    };
    let inside = value.trim_matches(['<', '>', '{', '}', '[', ']', ' ']);
    // A password can begin with this sign as well.
    let variable = |rest: &str| {
        let lower = rest.contains(|c: char| c.is_ascii_lowercase());
        name(rest) && (!lower || names_only(rest))
    };
    let path = ["/", "./", "../", "~/"].iter();
    value.is_empty()
        || ["${", "$("].iter().any(|start| value.starts_with(start))
        || value.strip_prefix('$').is_some_and(variable)
        || value.starts_with('%')
            && (value.len() < 4 || value.ends_with('%') && name(value.trim_matches('%')))
        || value.starts_with(['<', '{', '['])
            && (inside.is_empty() || name(inside.trim_start_matches('/')) && !holds_made(inside))
        || value.contains("://")
        || path.copied().any(|start| value.starts_with(start)) && !random_path(value)
}

/// `<9f86d081884c7d65>`, but not `<api-key-v2>`
fn holds_made(inside: &str) -> bool {
    let mut parts = inside.split(|c: char| !c.is_ascii_alphanumeric());
    parts.any(made) || inside.len() > 20 && made(inside)
}

/// Counts, times and places in a file
fn number(word: &str, secret: bool) -> bool {
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    let other = |c: char| !c.is_ascii_digit() && !".,:/%-".contains(c);
    let unit = word.trim_start_matches(|c| !other(c)).to_ascii_lowercase();
    digits > 0
        && match unit.as_str() {
            "" => !secret || digits < 4,
            unit => UNITS.contains(&unit),
        }
}

/// `required`, `authToken`, `YOUR_API_KEY` or `login.password`
fn filler(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    if WORDS.contains(&lower.as_str()) {
        return true;
    }
    let name = word.rsplit('.').next().unwrap_or_default();
    let parted = name.contains(['_', '-']) || camel(name);
    let part = |c: u8| c.is_ascii_alphabetic() || b"_-.".contains(&c);
    let constant = parted && !name.contains(|c: char| c.is_ascii_lowercase());
    lower.len() > 2 && lower.bytes().all(|c| c == b'x')
        || word.bytes().all(part) && (names_only(&lower) || constant || parted && placeholder(name))
}

/// The next word of a sentence
pub(super) fn link(value: &str) -> bool {
    let word = value.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    LINKS.contains(&word.to_ascii_lowercase().as_str())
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

/// "bearer tokens" or `Bearer realm="app"`
pub(in super::super) fn behind_bearer(value: &str) -> bool {
    let next = value.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let short = next.len() <= 16 && !next.bytes().skip(1).any(|c| c.is_ascii_uppercase());
    let parameters = ["error", "realm=", "resource_metadata=", "scope="];
    word(value, true)
        || short && plain(next)
        || parameters.iter().any(|name| value.starts_with(name))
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
