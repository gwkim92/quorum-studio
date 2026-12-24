//! Text for a program that an earlier command has left running. Codex types it
//! exactly as it stands in the request. A text without Enter stays in the line
//! of the program and joins the next one, so a card has to name every key.
use super::{
    INPUT, Refusal,
    command::{is_forbidden, why_forbidden},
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
/// As much of the running command as fits above the text.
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

/// The line above such a text, with the command that has started the program.
pub(super) fn into(program: Option<&str>) -> String {
    let Some(program) = program.map(str::trim) else {
        return INPUT.to_owned();
    };
    let line = program.lines().next().unwrap_or_default();
    let line: String = line.chars().take(PROGRAM_CHARS).collect();
    let more = if line.len() < program.len() {
        "…"
    } else {
        ""
    };
    format!("{INPUT}: {}{more}", spelled_out(&line))
}

pub(super) fn shown(into: &str, command: &str) -> String {
    let text = typed_text(command).map_or_else(|| spelled_out(command), |text| read(&text));
    format!("{into}\n{text}")
}

/// The same for the record of a refused request.
pub(crate) fn typed_request(command: &str, program: Option<&str>) -> String {
    shown(&into(program), command)
}

/// What the rules about commands have to read. A shell runs each line of such
/// a text as a command. None if nobody can tell what would be typed.
pub(super) fn lines(command: &str) -> Option<String> {
    typed_text(command).map(|text| text.replace('\r', "\n"))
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
            assert_eq!(typed_request(&command, None), format!("{INPUT}\n{shown}"));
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
            let request = typed_request(&asked(text), None);
            assert_eq!(request, format!("{INPUT}\n{shown}"));
        }
        assert_eq!(
            typed_request("npm test", None),
            format!("{INPUT}\nnpm test")
        );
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
            assert_eq!(into(Some(&program)), format!("{INPUT}: {shown}"));
        }
        assert_eq!(into(None), INPUT);
    }
}
