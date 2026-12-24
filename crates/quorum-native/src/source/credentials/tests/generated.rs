//! Texts that nobody would write, put together from all that the filter knows.
//! It runs while a project is locked, so no text may stop it.
use super::super::*;
use super::measured::Made;

const NAMES: &[&str] = &[
    "Authorization",
    "token",
    "DB_PASSWORD",
    "PASS",
    "api key",
    "session ID",
    "X-Api-Key",
    "Set-Cookie",
    "max_tokens",
    "--password",
    "비밀번호는",
    "인증코드",
    "- name: SECRET",
    "Unexpected token",
];
const SIGNS: &[&str] = &[
    "=", " = ", ":", ": ", ":=", " => ", "==", "!==", "::", "=~", ", ", ",", " ", " is ", "://",
    ": str = ", "=\\", "]: ", "*:", "> ",
];
const QUOTES: &[&str] = &[
    "\"", "'", "`", "\"\"\"", "'''", "```", "\"\"", "\\\"", "\\\\\\\"", "\\", "b'", "Some(\"",
    "&[\"",
];
const OPENS: &[&str] = &[
    "(",
    "[",
    "{",
    "<",
    "$(",
    "${",
    "Some(",
    "&[",
    "$(cat <<EOF",
    "<<-'E'",
    "`cat << E",
    "<<<\"_",
    "|",
    ">-",
    "|2",
];
const CLOSES: &[&str] = &[
    ")", "]", "}", ">", "</", "</token>", "EOF", "\nE\n", ",", ";", "&", "%", "$", "#", "//", "|",
];
const SCHEMES: &[&str] = &[
    "Bearer",
    "bearer",
    "Basic",
    "Token",
    "key",
    "jwt",
    "ApiKey",
    "DPoP",
    "Digest",
    "hmac",
    "AWS4-HMAC-SHA256",
];
const ENDS: &[&str] = &["\n", "\r\n", "\r", "\n\n", "\\n", "\n \n", "\u{2028}"];
const BLANKS: &[&str] = &[" ", "  ", "\t", " \t ", "\u{a0}", "\u{3000}"];
const FRONTS: &[&str] = &[
    "    ",
    "+",
    "-",
    "+  ",
    "E   - ",
    "> ",
    "08:00:1",
    "  12 | ",
    "\u{1b}[31m-",
    "# ",
    "가 ",
];
// Letters of two to four bytes, one that gets longer in small letters, and
// signs without a width
const WIDE: &[&str] = &[
    "é", "한글", "의", "😀", "İ", "ﬁ", "ẞ", "\u{301}", "\u{200b}", "\0",
];
const VALUES: &[&str] = &[
    "x",
    "null",
    "1234",
    "hunter2hunter2",
    "9f86d081884c7d65==",
    "sid=a1; Path=/; b=\"c",
    "Signature=ab12, a=b",
    "$TOKEN",
    "app:hunter2@host/a",
    "https://token:x1y2z3@host",
    "://",
    "@",
    "-u app:hunter2hunter2 ",
    "--user=\"",
    "ghp_",
    "github_pat_",
    "eyJhbGciOiJIUzI1NiJ9.eyJ",
    "-----BEGIN RSA PRIVATE KEY-----",
    "-----BEGIN PRIVATE KEY",
    "-----END PRIVATE KEY BLOCK -----",
    "PRIVATE KEY",
    "Proc-Type: 4,ENCRYPTED",
    "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7",
    "ab+/Cd==\\n",
    "value: ",
];
const ALL: &[&[&str]] = &[
    NAMES, SIGNS, QUOTES, OPENS, CLOSES, SCHEMES, ENDS, BLANKS, FRONTS, WIDE, VALUES,
];
/// A name that opens a text, and the lines of that text
const SHAPE: &[&[&str]] = &[
    FRONTS, NAMES, SIGNS, OPENS, QUOTES, ENDS, FRONTS, SCHEMES, BLANKS, VALUES, ENDS, SCHEMES,
    BLANKS, ENDS, QUOTES, CLOSES,
];

fn one<T: Copy>(made: &mut Made, list: &[T]) -> T {
    list[made.number(list.len())]
}

fn any(made: &mut Made) -> &'static str {
    let list = one(made, ALL);
    one(made, list)
}

fn text(made: &mut Made) -> String {
    let mut text = String::new();
    // Only a part of a long text is looked at, and that can end in a letter.
    if made.number(16) == 0 {
        let count = 200 + made.number(400);
        text += &one(made, WIDE).repeat(count);
    }
    for _ in 0..=made.number(3) {
        if made.number(3) == 0 {
            for _ in 0..made.number(12) {
                text += any(made);
            }
            continue;
        }
        for list in SHAPE {
            match made.number(16) {
                0..=4 => {}
                5 => text += any(made),
                _ => text += one(made, list),
            }
        }
    }
    // It was cut somewhere.
    let cut = |made: &mut Made, text: &str| {
        let ends = text.char_indices().map(|(at, _)| at);
        ends.chain([text.len()])
            .nth(made.number(text.chars().count() + 1))
            .unwrap_or_default()
    };
    if made.number(4) == 0 {
        text.truncate(cut(made, &text));
    }
    if made.number(4) == 0 {
        text = text.split_off(cut(made, &text));
    }
    text
}

#[test]
fn no_text_stops_the_filter() {
    let mut made = Made(27);
    let (mut hidden, mut refused) = (0, 0);
    for _ in 0..20_000 {
        let text = text(&mut made);
        // Behind these the guard would answer for them.
        let shown = shown::without_values(&text);
        assert_eq!(shown.lines().count(), text.lines().count(), "{text:?}");
        let _ = (without_lines(&text), holds_key(&text), has_parameter(&text));
        hidden += usize::from(shown != text);
        refused += usize::from(holds_credential(&text));
    }
    // Plain texts would prove nothing.
    assert!(hidden > 3_000 && refused > 3_000, "{hidden} {refused}");
}
