//! The keys of common services. They begin with signs of their own and need no
//! name in front of them.
use super::Range;

// How such a key begins, and how long it is at least.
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
// Ordinary names begin like these as well.
const NAMES: &[&str] = &["npm_", "hf_", "sk-"];
// So much of a key that was cut is still hidden.
const PART: usize = 8;
// The first part of a signed token is JSON in Base64.
const SIGNED_PART: usize = 20;

/// The key of a service. The examples of documents are none.
pub(super) fn is_key(text: &str, word: &Range<usize>) -> bool {
    let key = &text[word.clone()];
    // Both parts of a signed token are JSON.
    if key.starts_with("eyJ") {
        return text[word.end..].starts_with(".eyJ");
    }
    let known = |(start, length): &(&str, usize)| {
        let named = start.ends_with('-') || NAMES.contains(start);
        let example = named && is_name(key) || is_example(&key[start.len()..]);
        key.len() >= *length && !example
    };
    let mut kinds = KEYS.iter().filter(|(start, _)| begins(key, start));
    kinds.any(known) || key.contains("github_pat_")
}

/// What could be such a key or a part of it. No example is spared.
pub(super) fn may_be_key(text: &str, word: &Range<usize>) -> bool {
    let key = &text[word.clone()];
    let known = |(start, length): &(&str, usize)| match NAMES.contains(start) {
        true => key.len() >= *length && !is_name(key),
        false => key.len() >= start.len() + PART,
    };
    let mut kinds = KEYS.iter().filter(|(start, _)| begins(key, start));
    kinds.any(known) || key.starts_with("eyJ") && key.len() >= SIGNED_PART || is_key(text, word)
}

/// Unlike `ASIA_PACIFIC`
fn begins(key: &str, start: &str) -> bool {
    let rest = key.strip_prefix(start);
    let letters = |rest: &str| rest.bytes().take(16).all(|c| c.is_ascii_alphanumeric());
    rest.is_some_and(|rest| !start.ends_with("IA") || letters(rest))
}

/// `sk-fading-circle` is a style of a web page and `sk-ecdsa-sha2` the name of
/// a method: short words, some with a number.
fn is_name(key: &str) -> bool {
    key.split(['-', '_']).all(|part| {
        let word = part.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = part.len() - word.len();
        let short = word.len() <= 14 && digits <= if word.is_empty() { 3 } else { 5 };
        short && word.bytes().all(|c| c.is_ascii_lowercase())
    })
}

/// `xxxx-xxxx`, and the keys in the documents of Amazon
fn is_example(rest: &str) -> bool {
    let empty = |c: char| matches!(c, 'x' | 'X' | '-' | '_');
    rest.chars().all(empty) && !rest.is_empty() || rest.len() == 16 && rest.ends_with("EXAMPLE")
}
