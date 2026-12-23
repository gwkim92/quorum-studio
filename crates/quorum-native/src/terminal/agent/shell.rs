//! The commands of a shell line and their words. Nothing is expanded or run,
//! so a line that asks the shell for more than that has no structure here.
use std::str::Chars;

/// The commands of a line in their order, whatever joins them.
pub(super) fn commands(line: &str) -> Option<Vec<Vec<String>>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            // `&&` and `||` only leave an empty command between their signs.
            ';' | '&' | '|' | '\n' => {
                words.extend(word.take());
                commands.push(std::mem::take(&mut words));
            }
            '\'' => single_quoted(&mut chars, word.get_or_insert_default())?,
            '"' => double_quoted(&mut chars, word.get_or_insert_default())?,
            '\\' => {
                let escaped = chars.next().filter(|c| *c != '\n')?;
                word.get_or_insert_default().push(escaped);
            }
            c if c.is_control() || "$`()<>".contains(c) => return None,
            '~' | '#' if word.is_none() => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    commands.push(words);
    commands.retain(|words| !words.is_empty());
    Some(commands)
}

fn single_quoted(chars: &mut Chars<'_>, word: &mut String) -> Option<()> {
    loop {
        match chars.next()? {
            '\'' => return Some(()),
            c => word.push(c),
        }
    }
}

fn double_quoted(chars: &mut Chars<'_>, word: &mut String) -> Option<()> {
    loop {
        match chars.next()? {
            '"' => return Some(()),
            '$' | '`' => return None,
            '\\' => match chars.next()? {
                '\n' => return None,
                c @ ('"' | '\\' | '$' | '`') => word.push(c),
                c => word.extend(['\\', c]),
            },
            c => word.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_split_like_a_shell_does_it() {
        for (line, expected) in [
            ("npm test", vec![vec!["npm", "test"]]),
            (
                "tsc -p . && node --test 'my dir/*.mjs'",
                vec![
                    vec!["tsc", "-p", "."],
                    vec!["node", "--test", "my dir/*.mjs"],
                ],
            ),
            (
                "a || b; c | d & e\nf",
                vec![
                    vec!["a"],
                    vec!["b"],
                    vec!["c"],
                    vec!["d"],
                    vec!["e"],
                    vec!["f"],
                ],
            ),
            (
                r#"grep "a \"b\" c" d\ e ''"#,
                vec![vec!["grep", r#"a "b" c"#, "d e", ""]],
            ),
            ("echo 'a && b'", vec![vec!["echo", "a && b"]]),
            ("  ", vec![]),
        ] {
            assert_eq!(commands(line).unwrap(), expected, "{line}");
        }
    }

    #[test]
    fn a_line_with_more_than_words_has_no_structure() {
        for line in [
            "echo $HOME",
            "echo \"$(id)\"",
            "echo `id`",
            "(cd a; b)",
            "a > b",
            "cat < b",
            "a # note",
            "cat ~/file",
            "echo 'open",
            "echo \"open",
            "a \\\nb",
            "a\u{0}b",
        ] {
            assert_eq!(commands(line), None, "{line:?}");
        }
    }
}
