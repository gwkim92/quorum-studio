//! The other places of a value that somebody found behind its name.
use super::joined;
use crate::source::credentials::REACH;
use crate::source::credentials::value::{Form, plausible};
use std::{cmp::Reverse, collections::HashSet, ops::Range};

// So many different values are looked for in the rest of the text.
const AGAIN: usize = 64;
// No word is as long as this.
const LONG: usize = 20;

/// Where these values stand again, if nobody writes them by chance
pub(super) fn places(text: &str, values: &[Range<usize>]) -> Vec<Range<usize>> {
    let long = |value: &str| {
        let gap = |c: char| c.is_whitespace() || c == '=';
        value.len() >= LONG && !value.trim_end_matches('=').contains(gap)
    };
    let mut values = values.to_vec();
    values.sort_unstable_by_key(|at| (at.start, Reverse(at.end)));
    values.dedup();
    // Each of many names in a line can have all of its rest for a value.
    let mut end = 0;
    let (inside, others): (Vec<_>, Vec<_>) = values.iter().cloned().partition(|at| {
        let inside = at.len() > REACH && at.end <= end;
        end = end.max(at.end);
        inside
    });
    let mut places = Vec::new();
    // To compare that many long ones would take too long. None of them counts
    // against the limit, and all are found.
    if inside.len() > AGAIN {
        places = copies(text, inside);
        values = others;
    }
    let mut values: Vec<_> = values.into_iter().map(|at| &text[at]).collect();
    values.retain(|value| plausible(value, Form::Quoted, false) || long(value));
    values.sort_unstable();
    values.dedup();
    for value in values.into_iter().take(AGAIN) {
        let found = text.match_indices(value);
        places.extend(found.map(|(at, value)| at..at + value.len()));
    }
    places
}

/// Every place with so many bytes of one of these values as `REACH`. All of them
/// are longer, so none is missed wherever it stands. That can hide more than the
/// values: a part of one, and by chance another text with the same number.
fn copies(text: &str, values: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let values = joined(values).into_iter();
    let known: HashSet<u64> = values.flat_map(|at| sums(&text[at])).collect();
    let mut start = 0;
    let mut places = Vec::new();
    // No value goes on in the next line.
    for line in text.split('\n') {
        let found = sums(line)
            .enumerate()
            .filter(|(_, sum)| known.contains(sum));
        places.extend(found.map(|(at, _)| start + at..start + at + REACH));
        start += line.len() + 1;
    }
    let mut places = joined(places);
    // The same bytes can begin or end within a letter. A value does not.
    for at in &mut places {
        while !text.is_char_boundary(at.start) {
            at.start += 1;
        }
        while !text.is_char_boundary(at.end) {
            at.end -= 1;
        }
    }
    places
}

/// A number for each part of `REACH` bytes, the same for the same bytes. Each
/// comes from the one before it, so nothing is read twice.
fn sums(text: &str) -> impl Iterator<Item = u64> + '_ {
    const BASE: u64 = 0x5851_f42d_4c95_7f2d;
    let first = BASE.wrapping_pow(REACH as u32);
    let bytes = text.as_bytes();
    let mut sum = 0u64;
    let all = bytes.iter().enumerate().map(move |(at, byte)| {
        sum = sum.wrapping_mul(BASE).wrapping_add(u64::from(*byte) + 1);
        if let Some(gone) = at.checked_sub(REACH) {
            let gone = first.wrapping_mul(u64::from(bytes[gone]) + 1);
            sum = sum.wrapping_sub(gone);
        }
        sum
    });
    all.skip(REACH - 1)
}
