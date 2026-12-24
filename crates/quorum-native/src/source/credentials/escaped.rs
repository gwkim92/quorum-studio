//! A text that a program has written into a JSON string or a literal of code.
//! Its line breaks and quotes stand there as `\n` and `\"`.
use super::Range;

// A text in a text in a text
const DEPTH: usize = 3;

/// The text without one more layer of such signs
pub(super) struct Layer {
    pub text: String,
    /// Where each of its bytes, and its end, stand in the first text
    from: Vec<usize>,
}

impl Layer {
    pub fn place(&self, at: &Range<usize>) -> Range<usize> {
        self.from[at.start]..self.from[at.end]
    }
}

/// The text with one layer less each time, as long as one of them has a sign
/// that says something about a line or an address
pub(super) fn layers(text: &str) -> impl Iterator<Item = Layer> {
    let first = without(text, |at| at);
    let next = |last: &Layer| without(&last.text, |at| last.from[at]);
    std::iter::successors(first, next).take(DEPTH)
}

fn without(text: &str, from: impl Fn(usize) -> usize) -> Option<Layer> {
    let signs = ["\\n", "\\r", "\\u00", ":\\/\\/"];
    if !signs.iter().any(|sign| text.contains(sign)) {
        return None;
    }
    let mut layer = Layer {
        text: String::with_capacity(text.len()),
        from: Vec::with_capacity(text.len() + 1),
    };
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let (sign, length) = sign(&text[at..]).unwrap_or((c, c.len_utf8()));
        layer.text.push(sign);
        layer.from.resize(layer.text.len(), from(at));
        at += length;
    }
    layer.from.push(from(at));
    Some(layer)
}

/// What a backslash and the letters behind it stand for, and how long they are
fn sign(rest: &str) -> Option<(char, usize)> {
    let behind = rest.strip_prefix('\\')?;
    let sign = match behind.chars().next()? {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'u' => {
            let code = u32::from_str_radix(behind.get(1..5)?, 16).ok()?;
            return Some((char::from_u32(code)?, 6));
        }
        c @ ('"' | '\'' | '\\' | '/' | '`') => c,
        _ => return None,
    };
    Some((sign, 2))
}
