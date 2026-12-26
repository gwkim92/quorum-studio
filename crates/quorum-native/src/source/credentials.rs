//! Real keys and passwords in a text. Documents, code and logs name passwords
//! and tokens all the time. Whoever refuses a whole text for one of them asks
//! `contains_credential`, which weighs whether the value is a real one. Whoever
//! passes a text on hides them, and then every value counts in doubt.
use known::Known;
use std::ops::Range;
use value::{Form, plausible};

mod assigned;
mod below;
mod guard;
mod known;
mod login;
mod private_key;
mod service_key;
mod shown;
#[cfg(test)]
pub(crate) mod tests;
mod value;
#[cfg(test)]
pub(crate) use guard::FAULT;
pub(crate) use guard::UNCHECKED;

/// Stands where a line or a value was hidden.
pub(crate) const HIDDEN: &str = "[redacted]";

// So many bytes behind a name are enough to judge its value.
const REACH: usize = 1024;
const QUOTES: &[char] = &['"', '\'', '`'];
const BLANKS: &[char] = &[' ', '\t'];

pub(crate) fn contains_credential(text: &str) -> bool {
    guard::checked(text, holds_credential, |_| true)
}

/// The text with a mark in the place of each value that could be a key or a
/// password. Every line stays.
pub(crate) fn hide_values(text: &str) -> String {
    guard::checked(text, shown::without_values, guard::unchecked)
}

/// The same for a text that somebody still writes: a value counts also before its
/// closing quote is there.
pub(crate) fn hide_unfinished(text: &str) -> String {
    guard::checked(text, shown::without_open_values, guard::unchecked)
}

/// The text without the lines that could hold a key or a password, and how
/// many lines that were.
pub(crate) fn hide_credentials(text: &str) -> (String, usize) {
    let all = |text: &str| (UNCHECKED.to_owned(), text.lines().count());
    guard::checked(text, without_lines, all)
}

/// A key of a common service or a private key. Nothing else looks like one.
pub(crate) fn contains_key(text: &str) -> bool {
    guard::checked(text, holds_key, |_| true)
}

/// An address that hands over a secret as a parameter, whatever its value.
pub(crate) fn hands_over_secret(url: &str) -> bool {
    guard::checked(url, has_parameter, |_| true)
}

fn holds_credential(text: &str) -> bool {
    let known = &Known::new(text);
    let real = |word: Range<usize>| {
        service_key::is_key(text, &word) || {
            let found = real_values(known, &word);
            !found.values.is_empty() || !found.beside.is_empty()
        }
    };
    private_key::is_named(text)
        || login::in_addresses(text).next().is_some()
        || login::real_in_options(text).next().is_some()
        || words(text).any(real)
        || shown::assigns(known)
}

fn without_lines(text: &str) -> (String, usize) {
    let mut places = shown::places(text);
    places.sort_unstable_by_key(|at| at.start);
    // None of them goes on in the next line.
    let mut places = places.into_iter().peekable();
    let (mut hidden, mut end) = (0, 0);
    let lines = text.split_inclusive('\n').map(|line| {
        end += line.len();
        let secrets = std::iter::from_fn(|| places.next_if(|at| at.start < end));
        if secrets.count() > 0 {
            hidden += 1;
            return HIDDEN;
        }
        line.trim_end_matches(['\n', '\r'])
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    (text, hidden)
}

fn holds_key(text: &str) -> bool {
    private_key::is_named(text) || words(text).any(|word| service_key::is_key(text, &word))
}

fn has_parameter(url: &str) -> bool {
    url.split(['?', '&', '#', ';'])
        .skip(1)
        .filter_map(|part| part.split_once('='))
        .any(|(name, _)| assigned::names_secret(name).is_some())
}

/// The real-looking values that stand behind this word, without those that were
/// found behind a word in front of it.
fn real_values<'a>(known: &'a Known<'a>, word: &Range<usize>) -> assigned::Found {
    let mut found = assigned::values(known, word);
    found.values.extend(in_header(known.text, word));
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

// Authorization: Bearer <value>
fn in_header(text: &str, scheme: &Range<usize>) -> Option<Range<usize>> {
    let name = &text[scheme.clone()];
    let bearer = name.eq_ignore_ascii_case("bearer");
    if !bearer && !name.eq_ignore_ascii_case("basic") {
        return None;
    }
    let rest = text[scheme.end..].trim_start_matches(BLANKS);
    let begin = text.len() - rest.len();
    let end = |c: char| c.is_whitespace() || QUOTES.contains(&c) || c == '\\';
    let value = reach(rest).split(end).next()?;
    // "Basic" is a word as well.
    let real = match bearer {
        true => begin > scheme.end && !shown::harmless::behind_bearer(value),
        false => value.len() >= 12 && plausible(value, Form::Bare, false),
    };
    real.then(|| begin..begin + value.len())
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
