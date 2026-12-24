//! Real keys and passwords in the text of a command, which would stay in its
//! record.
use crate::source::{HIDDEN, contains_credential};

// A test value is not longer, nor is a word in it.
const VALUE: usize = 24;
const WORD: usize = 12;
// A pattern has short parts like `z0` in `[A-Za-z0-9]{16}`, and not many.
const PART: usize = 3;
const PARTS: usize = 8;
// What people write into a test, with a few digits behind it
const EXAMPLES: &[&str] = &[
    "abc", "admin", "changeme", "demo", "example", "foo", "pass", "password", "secret", "test",
    "testpass", "token", "user",
];
const DIGITS: usize = 4;
// A value as only a key has it
const KEY: &str = "q7Rt2vXk9mZp4LwB8nHc";
// These stand between the name of a secret and its value.
const SCHEMES: &[&str] = &[
    "apikey", "basic", "bearer", "digest", "dpop", "hmac", "jwt", "key", "token",
];

/// Whoever shares a text counts every value behind the name of a secret. In a
/// command `JWT_SECRET=dev` is a setting for a test and `token=\w+` a search.
pub(super) fn holds_secret(text: &str) -> bool {
    contains_credential(text) && contains_credential(&without_test_values(&without_sets(text)))
}

/// Whether a variable with this name holds a key or a password.
pub(super) fn names_login(name: &str) -> bool {
    !name.is_empty() && contains_credential(&format!("{name}={KEY}"))
}

/// The text without the sets of a pattern, such as `[A-Za-z0-9]{16}` and
/// `['"]?`. A key is no range and no single sign.
fn without_sets(text: &str) -> String {
    let mut shown = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('[') {
        shown.push_str(before);
        rest = match after.split_once(']').filter(|(set, _)| is_set(set)) {
            Some((_, next)) => without_count(next),
            None => {
                shown.push('[');
                after
            }
        };
    }
    shown + rest
}

/// `^A-Za-z0-9_-` and `'"`, but not `abc`
fn is_set(text: &str) -> bool {
    let mut left = text.to_owned();
    for range in [
        "a-z", "A-Z", "a-f", "A-F", "0-9", "\\w", "\\d", "\\s", "\\S",
    ] {
        left = left.replace(range, "");
    }
    !text.is_empty() && !left.contains(char::is_alphanumeric)
}

/// The pattern behind `{16,}`, `+`, `*` or `?`.
fn without_count(text: &str) -> &str {
    let count = text.strip_prefix('{').and_then(|rest| rest.split_once('}'));
    let is_number = |count: &str| count.chars().all(|c| c.is_ascii_digit() || c == ',');
    match count.filter(|(count, _)| is_number(count)) {
        Some((_, rest)) => rest,
        None => text.strip_prefix(['+', '*', '?']).unwrap_or(text),
    }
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

/// `password123`
fn is_example(part: &str) -> bool {
    let word = part.trim_end_matches(|c: char| c.is_ascii_digit());
    part.len() - word.len() <= DIGITS && EXAMPLES.contains(&word)
}

/// `accessToken`, but not the mixed letters of a key.
fn is_name_in_code(part: &str) -> bool {
    let mut words = vec![0];
    for sign in part.chars() {
        match sign {
            'A'..='Z' => words.push(1),
            'a'..='z' => *words.last_mut().expect("never empty") += 1,
            _ => return false,
        }
    }
    words.iter().all(|length| (3..=WORD).contains(length))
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
        let large = part.bytes().all(|c| c.is_ascii_uppercase());
        part.len() <= WORD && (small || large) || is_name_in_code(part) || is_example(part)
    };
    let parts = value.split(|c: char| !c.is_alphanumeric());
    let others: Vec<_> = parts.filter(|part| !is_word(part)).map(str::len).collect();
    others.iter().all(|length| *length <= PART) && others.iter().sum::<usize>() <= PARTS
}
