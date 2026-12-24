//! What tells a real key or password from a type, an example or a sentence.

// Values that only show where a secret belongs.
const PLACEHOLDERS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "example",
    "sample",
    "dummy",
    "fake",
    "mock",
    "test",
    "placeholder",
    "change",
    "your",
    "insert",
    "replace",
    "redacted",
    "xxx",
    "***",
    "...",
];

// The digits in these names say nothing about a value.
const METHODS: &[&str] = &[
    "argon2", "base64", "ed25519", "es256", "hs256", "md5", "oauth2", "rs256", "sha-256", "sha1",
    "sha256", "sha512", "utf8", "x25519", "x509",
];

/// How a value stands in the text. The less that says, the more the value has
/// to look like one.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Form {
    /// `"value"`
    Quoted,
    /// `NAME=value`
    Joined,
    /// `name: value`, which can be a type or an expression as well
    Bare,
    /// A word of a sentence
    Told,
}

pub(super) fn placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let digits = value.bytes().filter(u8::is_ascii_digit).count();
    // A long value of all kinds of letters can have such a word by chance.
    let chance = digits > 0 && value.len() >= 12 && {
        let any = |part: fn(&u8) -> bool| value.bytes().any(|c| part(&c));
        any(u8::is_ascii_uppercase) && any(u8::is_ascii_lowercase)
    };
    digits < 4 && !chance && PLACEHOLDERS.iter().any(|word| lower.contains(word))
}

/// People choose a password, and a program makes every other secret.
pub(super) fn plausible(value: &str, form: Form, password: bool) -> bool {
    if password && value.len() >= 4 && value.bytes().all(|c| c.is_ascii_digit()) {
        return form != Form::Told;
    }
    if value.len() < 7
        || !value.is_ascii()
        || value.contains([' ', '(', '<', '{', '$'])
        || value.starts_with(['.', '~', '['])
        || value.starts_with('/') && !random_path(value)
        || value.starts_with('%') && value.ends_with('%')
        || value.contains("://")
        || placeholder(value)
    {
        return false;
    }
    let mut plain = value.to_ascii_lowercase();
    if plain.contains(|c: char| c.is_ascii_digit()) {
        for method in METHODS {
            plain = plain.replace(method, "");
        }
    }
    // A program mixes letters and digits in one word.
    let made = plain.split(|c: char| !c.is_ascii_alphanumeric()).any(mixed);
    let chosen = password && (mixed(&plain) || form != Form::Bare && has_signs(&plain));
    match form {
        Form::Quoted => made || chosen,
        Form::Joined | Form::Bare => (made || chosen) && !expression(value),
        Form::Told => made && random(value.trim_end_matches(['.', '!', '?', ':'])),
    }
}

/// The value of a key can begin with a slash as well.
pub(super) fn random_path(value: &str) -> bool {
    let any = |part: fn(&u8) -> bool| value.bytes().any(|c| part(&c));
    let all = any(u8::is_ascii_digit) && any(u8::is_ascii_lowercase);
    value.len() >= 20 && all && any(u8::is_ascii_uppercase) && !value.contains('.')
}

fn mixed(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit()) && text.contains(|c: char| c.is_ascii_alphabetic())
}

fn has_signs(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_alphanumeric())
        && text.contains(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
}

/// `args[1]`, `libc::u32`, `config.v2.key`, `Uint8Array`, `15minutes`, or the
/// name of the next entry
fn expression(value: &str) -> bool {
    let name = |part: &str| {
        let short = part.len() < 12 || !mixed(part);
        short && part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    };
    let dotted = value.contains('.') && value.split('.').all(name);
    dotted
        || kind(value)
        || quantity(value)
        || value.contains('[')
        || value.contains("::")
        || value.ends_with(':')
}

/// `Uint8Array`: words with capital letters and one number between them
fn kind(value: &str) -> bool {
    let capital = |c: char| c.is_ascii_uppercase();
    let behind = value.trim_start_matches(|c: char| !c.is_ascii_digit());
    let behind = behind.trim_start_matches(|c: char| c.is_ascii_digit());
    behind.starts_with(capital) && numbers(value) == 1 && is_type(value)
}

/// Every word of a type begins with a capital letter and has some small ones.
pub(super) fn is_type(name: &str) -> bool {
    let mut words = name.split_inclusive(|c: char| c.is_ascii_uppercase());
    // Each part ends with the capital letter of the next word.
    let start = words.next().is_some_and(|start| start.len() == 1);
    let ends = |word: &str| word.ends_with(|c: char| c.is_ascii_uppercase());
    start
        && name.bytes().all(|c| c.is_ascii_alphanumeric())
        && words.all(|word| word.len() >= if ends(word) { 3 } else { 2 })
}

fn quantity(value: &str) -> bool {
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    unit.len() < value.len() && unit.bytes().all(|c| c.is_ascii_lowercase())
}

/// Letters and digits in turns, as nobody writes them in a sentence.
fn random(value: &str) -> bool {
    let constant = value.contains('_') && !value.contains(|c: char| c.is_ascii_lowercase());
    value.len() >= 12 && numbers(value) >= 2 && !constant && !value.contains(['.', '/', ':', '='])
}

fn numbers(value: &str) -> usize {
    let numbers = value.split(|c: char| !c.is_ascii_digit());
    numbers.filter(|number| !number.is_empty()).count()
}
