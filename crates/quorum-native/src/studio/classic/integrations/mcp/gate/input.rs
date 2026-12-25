//! Text for a program that an earlier command has left running. Codex types it
//! exactly as it stands in the request. A text without Enter stays in the line
//! of the program and joins the next one, so a card has to name every key.
use super::{
    Refusal,
    command::{is_forbidden, why_forbidden},
    request::{Access, Request},
};
use crate::{studio::classic::integrations::spelled_out, terminal::typed_text};

/// What some keys send. All others without a picture are Ctrl and a letter.
const KEYS: [(&str, &str); 10] = [
    ("\r", "Enter"),
    ("\n", "Enter"),
    ("\t", "Tab"),
    (" ", "Space"),
    ("\u{7f}", "Backspace"),
    ("\u{1b}[A", "↑"),
    ("\u{1b}[B", "↓"),
    ("\u{1b}[C", "→"),
    ("\u{1b}[D", "←"),
    ("\u{1b}", "Esc"),
];
/// As much of the running command as a card shows.
const PROGRAM_CHARS: usize = 60;

/// The names of the keys, if the text consists of nothing else.
fn keys(mut text: &str) -> Option<String> {
    let mut names = String::new();
    while let Some(first) = text.chars().next() {
        let known = KEYS.iter().find(|(sent, _)| text.starts_with(sent));
        let (name, length) = match known {
            Some((sent, name)) => ((*name).to_owned(), sent.len()),
            None if first < ' ' => (format!("Ctrl+{}", char::from(first as u8 + 64)), 1),
            None => return None,
        };
        names.push_str(&format!("[{name}]"));
        text = &text[length..];
    }
    Some(names)
}

fn read(text: &str) -> String {
    keys(text).unwrap_or_else(|| {
        let lines = text.replace(['\r', '\n'], "[Enter]\n");
        spelled_out(&lines.trim_end_matches('\n').replace('\t', "[Tab]"))
    })
}

/// The program that gets such a text, by the command that has started it.
pub(super) fn into(program: Option<&str>) -> Access {
    Access::Input(program.map(|program| first_line(program.trim())))
}

fn first_line(program: &str) -> String {
    let line = program.lines().next().unwrap_or_default();
    let line: String = line.chars().take(PROGRAM_CHARS).collect();
    let more = if line.len() < program.len() {
        "…"
    } else {
        ""
    };
    spelled_out(&line) + more
}

/// Such a text with the names of its keys.
pub(super) fn shown(command: &str) -> String {
    typed_text(command).map_or_else(|| spelled_out(command), |text| read(&text))
}

/// Such a request in words, for the record of one that nobody was asked about.
pub(crate) fn typed_request(command: &str, program: Option<&str>) -> Request {
    Request {
        access: vec![into(program)],
        words: shown(command),
    }
}

/// What the rules about commands have to read. A shell runs each line of such
/// a text as a command. None if nobody can tell what would be typed.
pub(super) fn lines(command: &str) -> Option<String> {
    typed_text(command).map(|text| text.replace('\r', "\n"))
}

/// Whether the last line of such a text has no end yet. One letter or a number
/// is the answer to a question of the program.
pub(super) fn goes_on(command: &str) -> bool {
    let lines = lines(command).unwrap_or_default();
    let last = lines.rsplit('\n').next().unwrap_or_default();
    let answer = last.chars().count() < 2 || last.chars().all(|c| c.is_ascii_digit());
    !answer && keys(&lines).is_none()
}

/// Why nobody is asked about such a text. Keys can change what stands in a
/// line, so they come alone.
pub(super) fn refusal(command: &str) -> Option<Refusal> {
    let Some(lines) = lines(command) else {
        return Some(Refusal::Unreadable);
    };
    if keys(&lines).is_some() {
        return None;
    }
    if is_forbidden(&lines) {
        return Some(why_forbidden(&lines));
    }
    lines.contains('\t').then_some(Refusal::Invisible)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(text: &str) -> String {
        format!("write_stdin --session-id 5 '{text}'")
    }

    #[test]
    fn a_card_names_every_key_of_a_text() {
        for (text, shown) in [
            ("y\n", "y[Enter]"),
            ("y", "y"),
            ("one\ntwo\n", "one[Enter]\ntwo[Enter]"),
            ("one\r\ntwo", "one[Enter]\n[Enter]\ntwo"),
            ("\n", "[Enter]"),
            (" \r", "[Space][Enter]"),
            ("\u{3}", "[Ctrl+C]"),
            ("\u{4}", "[Ctrl+D]"),
            ("\u{1c}", "[Ctrl+\\]"),
            ("\u{1b}", "[Esc]"),
            ("\u{1b}[B\u{1b}[B\t\n", "[↓][↓][Tab][Enter]"),
        ] {
            let command = asked(text);
            assert_eq!(super::shown(&command), shown);
            assert_eq!(refusal(&command), None, "{text:?}");
        }
    }

    #[test]
    fn a_text_that_nobody_can_check_gets_no_card() {
        for (text, why) in [
            // Keys among the letters: the program reads something else.
            ("npm publisx\u{7f}h\n", Refusal::Invisible),
            ("npm i\u{1b}[D\u{1b}[Dx\n", Refusal::Invisible),
            ("cat no\t\n", Refusal::Invisible),
            ("echo \u{200b}\n", Refusal::Invisible),
            ("npm publish\n", Refusal::Forbidden),
            ("ls\rnpm publish\r", Refusal::Forbidden),
            ("npm\tpublish\n", Refusal::Forbidden),
            ("sudo ls\u{7f}\n", Refusal::Forbidden),
            ("", Refusal::Unreadable),
        ] {
            assert_eq!(refusal(&asked(text)), Some(why), "{text:?}");
        }
        assert_eq!(refusal(&asked(&"x".repeat(2_001))), Some(Refusal::TooLong));
        assert_eq!(refusal("npm test"), Some(Refusal::Unreadable));
        // The record still says what it was.
        for (text, shown) in [
            ("npm publisx\u{7f}h\n", "npm publisx\\u{7f}h[Enter]"),
            ("npm\tpublish\n", "npm[Tab]publish[Enter]"),
        ] {
            assert_eq!(super::shown(&asked(text)), shown);
        }
        assert_eq!(super::shown("npm test"), "npm test");
    }

    #[test]
    fn a_card_names_the_program_in_one_line() {
        let long = "x".repeat(PROGRAM_CHARS);
        for (program, shown) in [
            ("npm init".to_owned(), "npm init".to_owned()),
            (" sh \n".into(), "sh".into()),
            ("cat <<'EOF'\nx\nEOF".into(), "cat <<'EOF'…".into()),
            (long.clone(), long.clone()),
            (format!("{long}y"), format!("{long}…")),
            ("run \u{202e}x".into(), "run \\u{202e}x".into()),
        ] {
            assert_eq!(into(Some(&program)), Access::Input(Some(shown)));
        }
        assert_eq!(into(None), Access::Input(None));
    }
}
