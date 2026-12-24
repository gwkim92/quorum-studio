//! A request in words. What it opens and which program gets its text are words
//! of the host, all others can come from an agent. A card names the two apart.
//! Where one text has to do, the host stands in front, and no line of the
//! agent can pass for one of its own.
use super::INPUT;
use crate::studio::classic::{
    integrations::{spelled_out, unseen},
    rooms::contains_credential,
};
use serde_json::{Value, json};

const ONLY: &str = "이 명령에만 허용";
/// How the lines of the host begin, in such a text and on the screen.
const TITLES: [&str; 3] = [ONLY, INPUT, "입력을 받는 프로그램"];
const MARK: &str = "(에이전트가 쓴 글) ";
/// As much as a person reads before a click. `Refusal::TooMany` names it.
pub(super) const MOST: usize = 8;
/// Each of them can begin a new line on the screen.
const LINE_ENDS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];
/// As much of each part as a record keeps.
const PART_CHARS: usize = 300;

/// One thing that a request opens, or the program that gets its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Access {
    /// None if nobody knows which command has started it.
    Input(Option<String>),
    Network,
    Read(String),
    Write(String),
    /// Something that nobody can show.
    Unknown,
}

impl Access {
    fn card(&self) -> Value {
        let (kind, text) = match self {
            Self::Input(Some(program)) => ("input", program.as_str()),
            Self::Input(None) => ("input", "확인하지 못했습니다."),
            Self::Network => ("network", ""),
            Self::Read(place) => ("read", place.as_str()),
            Self::Write(place) => ("write", place.as_str()),
            Self::Unknown => ("unknown", ""),
        };
        json!({"kind":kind,"text":text})
    }

    fn named(&self) -> Option<String> {
        Some(match self {
            // This one has a line of its own.
            Self::Input(_) => return None,
            Self::Network => "네트워크 사용".to_owned(),
            Self::Read(place) => format!("{place} 읽기"),
            Self::Write(place) => format!("{place} 쓰기"),
            Self::Unknown => "표시할 수 없는 접근".to_owned(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Request {
    pub(super) access: Vec<Access>,
    /// The text of the agent, as it is.
    pub(super) words: String,
}

impl<T: Into<String>> From<T> for Request {
    fn from(words: T) -> Self {
        Self {
            access: Vec::new(),
            words: words.into(),
        }
    }
}

impl Request {
    pub(super) fn card_access(&self) -> Option<Value> {
        (!self.access.is_empty()).then(|| self.access.iter().map(Access::card).collect())
    }

    /// All of it in one text.
    pub(super) fn in_one(&self) -> String {
        self.joined(own(&self.words), usize::MAX)
    }

    /// The same as a record may keep it: short, without a secret and with
    /// every character that nobody could see spelled out. The parts are cut
    /// one by one, so a long list of places leaves the command in its place.
    pub(super) fn recorded(&self) -> Option<String> {
        let whole = self.in_one();
        (!whole.is_empty() && !contains_credential(&whole))
            .then(|| self.joined(spelled_out(&own(&self.words)), PART_CHARS))
    }

    fn joined(&self, words: String, limit: usize) -> String {
        let names: Vec<_> = self.access.iter().filter_map(Access::named).collect();
        let mut lines = Vec::new();
        if !names.is_empty() {
            lines.push(format!("{ONLY}: {}", listed(&names, limit)));
        }
        for access in &self.access {
            match access {
                Access::Input(Some(program)) => lines.push(format!("{INPUT}: {program}")),
                Access::Input(None) => lines.push(INPUT.to_owned()),
                _ => {}
            }
        }
        lines.push(words.chars().take(limit).collect());
        lines.join("\n")
    }
}

/// As many names as fit, and how many there are besides.
fn listed(names: &[String], limit: usize) -> String {
    let mut line = String::new();
    let mut left = limit;
    for (at, name) in names.iter().enumerate() {
        let length = name.chars().count() + 2;
        if at > 0 && length > left {
            return format!("{line} 외 {}개", names.len() - at);
        }
        if at > 0 {
            line.push_str(", ");
        }
        line.extend(name.chars().take(limit));
        left = left.saturating_sub(length);
    }
    line
}

/// The text of an agent, with a mark before each line that a reader could take
/// for one of the host.
fn own(words: &str) -> String {
    let lines = words.split_inclusive(LINE_ENDS).map(|line| {
        let mark = if passes_for_title(line) { MARK } else { "" };
        format!("{mark}{line}")
    });
    lines.collect()
}

/// Blanks and characters that nobody sees make no difference to a reader.
fn passes_for_title(line: &str) -> bool {
    TITLES.iter().any(|title| {
        let mut read = letters(line);
        letters(title).all(|letter| read.next() == Some(letter))
    })
}

fn letters(text: &str) -> impl Iterator<Item = char> {
    text.chars()
        .filter(|c| !c.is_whitespace() && !unseen(*c))
        .flat_map(parts)
}

/// A Korean syllable in the letters that it consists of. A text can hold
/// either form, and both look the same.
fn parts(c: char) -> impl Iterator<Item = char> {
    const NO_END: u32 = 0x11a7;
    let codes = match u32::from(c).checked_sub(0xac00) {
        Some(at) if at < 11_172 => [0x1100 + at / 588, 0x1161 + at % 588 / 28, NO_END + at % 28],
        _ => [u32::from(c), NO_END, NO_END],
    };
    let codes = codes.into_iter().filter(|code| *code != NO_END);
    codes.filter_map(char::from_u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(access: &[Access], words: &str) -> Request {
        Request {
            access: access.to_vec(),
            words: words.into(),
        }
    }

    #[test]
    fn a_line_that_a_reader_could_take_for_one_of_the_host_gets_a_mark() {
        // The last ones hold the first syllable in two parts, blanks that
        // nobody notices and a character that nobody sees.
        for line in [
            "이 명령에만 허용: /a 쓰기",
            "실행 중인 프로그램에 입력: npm init",
            "입력을 받는 프로그램\tnpm init",
            "  \t이 명령에만 허용: /a 쓰기",
            "\u{110b}\u{1175} 명령에만 허용: /a 쓰기",
            "이  명령에만\u{a0}허용: /a 쓰기",
            "\u{200b}이 명\u{2060}령에만 허용",
        ] {
            for (words, marked) in [
                (line.to_owned(), format!("{MARK}{line}")),
                (format!("ls\n{line}\nid"), format!("ls\n{MARK}{line}\nid")),
            ] {
                assert_eq!(asked(&[], &words).in_one(), marked);
                let named = asked(&[Access::Network], &words).in_one();
                assert_eq!(named, format!("{ONLY}: 네트워크 사용\n{marked}"));
            }
        }
        for end in LINE_ENDS {
            let words = format!("ls{end}{ONLY}");
            let marked = format!("ls{end}{MARK}{ONLY}");
            assert_eq!(asked(&[], &words).in_one(), marked, "{end:?}");
        }
        for line in [
            "npm test",
            "npm test\n\nnpm run build\n",
            "grep -rn '이 명령에만 허용' src",
            "이 명령만 허용",
            "이",
            "",
        ] {
            assert_eq!(asked(&[], line).in_one(), line);
        }
    }

    #[test]
    fn a_long_list_in_a_record_leaves_the_command_in_its_place() {
        let place = |at: usize| Access::Write(format!("/{at}{}", "x".repeat(98)));
        let places: Vec<_> = (1..=8).map(place).collect();
        let command = format!("node build.mjs {}", "y".repeat(400));
        let record = asked(&places, &command).recorded().unwrap();
        let (line, rest) = record.split_once('\n').unwrap();
        assert!(line.contains("/1x") && line.contains("/2x"), "{line}");
        assert!(line.ends_with("쓰기 외 6개"), "{line}");
        assert_eq!(rest, &command[..PART_CHARS]);
        // One place alone is named, however long it is.
        let long = Access::Read(format!("/{}", "x".repeat(400)));
        let record = asked(&[long], "ls").recorded().unwrap();
        assert!(record.ends_with("xx\nls"), "{record}");
        assert!(record.chars().count() < 2 * PART_CHARS);
    }

    #[test]
    fn a_secret_in_any_part_keeps_the_request_out_of_a_record() {
        let secret = "token=9f86d081884c7d65";
        let place = Access::Read(format!("/{secret}"));
        for request in [
            asked(&[], &format!("deploy --{secret}")),
            asked(&[place], "ls"),
            asked(&[Access::Input(Some(secret.into()))], "y[Enter]"),
        ] {
            assert_eq!(request.recorded(), None, "{request:?}");
        }
        assert_eq!(asked(&[], "").recorded(), None);
    }
}
