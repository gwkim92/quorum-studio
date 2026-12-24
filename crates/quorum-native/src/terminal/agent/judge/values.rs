//! Real keys and passwords in the text of a command, which would stay in its
//! record.
use crate::source::{HIDDEN, contains_credential};

// A test value is not longer, nor is a word in it.
const VALUE: usize = 24;
const WORD: usize = 12;
// A pattern has short parts like `z0` in `[A-Za-z0-9]{16}`, and not many.
const PART: usize = 3;
const PARTS: usize = 8;
// These stand between the name of a secret and its value.
const SCHEMES: &[&str] = &[
    "apikey", "basic", "bearer", "digest", "dpop", "hmac", "jwt", "key", "token",
];

/// Whoever shares a text counts every value behind the name of a secret. In a
/// command `JWT_SECRET=dev` is a setting for a test and `token=\w+` a search.
pub(super) fn holds_secret(text: &str) -> bool {
    contains_credential(text) && contains_credential(&without_test_values(text))
}

fn without_test_values(text: &str) -> String {
    let mut shown = String::new();
    let mut rest = text;
    while let Some(sign) = rest.find(['=', ':']) {
        let colon = rest[sign..].starts_with(':');
        let behind = rest[sign + 1..].trim_start_matches([' ', '"', '\'']);
        let (front, behind) = rest.split_at(rest.len() - behind.len());
        shown.push_str(front);
        let end = |c: char| c.is_whitespace() || "\"'`&;,|".contains(c);
        let (value, next) = behind.split_at(behind.find(end).unwrap_or(behind.len()));
        // `password: str = "…"`, `token=("…")` and a block of lines
        let goes_on = colon && next.trim_start().starts_with('=')
            || value.ends_with(['(', '[', '{'])
            || next.starts_with('\n') && !value.contains(char::is_alphanumeric);
        rest = behind;
        if !goes_on && is_test_value(value) {
            // The blank ends the value for every other rule.
            shown.push_str(HIDDEN);
            shown.push(' ');
            rest = next;
        }
    }
    shown + rest
}

/// Short words in one kind of letters and the signs of a pattern. A key does not
/// look like that, and a password with a number is not taken for one.
fn is_test_value(value: &str) -> bool {
    let scheme = SCHEMES.iter().any(|name| value.eq_ignore_ascii_case(name));
    if value.is_empty() || value.len() > VALUE || value.contains('@') || scheme {
        return false;
    }
    let is_word = |part: &str| {
        let small = part.bytes().all(|c| c.is_ascii_lowercase());
        part.len() <= WORD && (small || part.bytes().all(|c| c.is_ascii_uppercase()))
    };
    let parts = value.split(|c: char| !c.is_alphanumeric());
    let others: Vec<_> = parts.filter(|part| !is_word(part)).map(str::len).collect();
    others.iter().all(|length| *length <= PART) && others.iter().sum::<usize>() <= PARTS
}
