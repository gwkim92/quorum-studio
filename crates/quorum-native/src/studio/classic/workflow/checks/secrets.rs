//! Texts with invented secrets in the forms that once left a part of a value in
//! sight. The tests of every path that shows an output or a diff compare what is
//! left with what the plain rule of `hide_credentials` leaves.
use crate::source;

/// A text, and the invented values in it.
pub(crate) struct Text {
    pub(crate) text: String,
    pub(crate) values: Vec<String>,
}

const NAMES: &[&str] = &[
    "password",
    "DB_PASSWORD",
    "Password",
    "api_key",
    "client_secret",
    "TOKEN",
    "비밀번호",
];

// 1, 2 and 3 stand for invented values.
const VALUES: &[&str] = &[
    ": 1 2 3",
    "=1 2",
    " = 1",
    "=\"1 2\"",
    ": 'it''s 1'",
    "='it'\\''s 1' 2",
    "=\"a\\\"1\"",
    ": \"a\\\"b 1\" # 2",
    " is 1",
    " -> 1",
    "=1,2;3",
    ": 1 (old: 2)",
    ":\n  1\n  2",
    ": |\n    1\n    2",
    ": >-\n    1",
    "=1\\\n2",
    "=\"1\n2\"",
];

const FRAMES: &[&str] = &[
    "@",
    "not ok 1 - @",
    "    @",
    "export @ --user app",
    "{ \"name\": \"app\", @ }",
    "AssertionError: expected @ to equal 'x'",
    "const config = { user: 'app', @ };",
];

pub(crate) fn texts() -> impl Iterator<Item = Text> {
    let forms = NAMES.iter().flat_map(|name| {
        let values = VALUES.iter().map(move |value| (name, value));
        values.flat_map(|(name, value)| FRAMES.iter().map(move |frame| (name, value, frame)))
    });
    forms.map(|(name, form, frame)| {
        let value = |n: usize| format!("Inv{n}ntedZq7kP9wLx{n}");
        let mut values = Vec::new();
        let mut written = String::new();
        for c in form.chars() {
            match c.to_digit(10) {
                Some(n) => {
                    values.push(value(n as usize));
                    written.push_str(&value(n as usize));
                }
                None => written.push(c),
            }
        }
        let text = frame.replace('@', &format!("{name}{written}"));
        Text { text, values }
    })
}

impl Text {
    /// The same values where this text stands in another one.
    pub(crate) fn within(&self, text: String) -> Self {
        Self {
            text,
            values: self.values.clone(),
        }
    }

    /// The values that the rule for whole lines takes away.
    pub(crate) fn hidden(&self) -> impl Iterator<Item = &String> {
        let left = source::hide_credentials(&self.text).0;
        self.values
            .iter()
            .filter(move |value| !left.contains(*value))
    }

    /// None of them is left in what somebody reads.
    pub(crate) fn assert_hidden(&self, shown: &str) {
        for value in self.hidden() {
            assert!(
                !shown.contains(value.as_str()),
                "{}\n---\n{shown}",
                self.text
            );
        }
    }
}

#[test]
fn the_texts_have_values_that_only_the_whole_line_hides() {
    let all: Vec<_> = texts().collect();
    let hidden = all.iter().map(|text| text.hidden().count()).sum::<usize>();
    let values = all.iter().map(|text| text.values.len()).sum::<usize>();
    assert!(hidden * 10 > values * 8, "{hidden} of {values}");
    // The rule that hides values alone leaves the rest of many of them.
    let leaks = all.iter().filter(|text| {
        let shown = source::hide_values(&text.text);
        text.hidden().any(|value| shown.contains(value.as_str()))
    });
    assert!(leaks.count() > 100);
}
