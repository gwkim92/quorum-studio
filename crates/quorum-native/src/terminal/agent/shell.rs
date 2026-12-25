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

/// The script of a line that only hands it to a shell, the way an agent reports
/// what it ran. The shell has to be one of the system: every other program could
/// call itself one.
pub(crate) fn script_of(line: &str) -> Option<String> {
    let [command] = <[_; 1]>::try_from(commands(line)?).ok()?;
    let [shell, option, script] = <[String; 3]>::try_from(command).ok()?;
    let runs = matches!(option.as_str(), "-c" | "-lc") && known_shell(&shell);
    runs.then_some(script)
}

fn known_shell(program: &str) -> bool {
    let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    ["/bin/sh", "/bin/bash", "/bin/zsh"].contains(&program)
        || listed.lines().any(|line| line.trim() == program)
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
    fn a_command_of_an_agent_is_read_out_of_its_shell() {
        for (line, script) in [
            ("/bin/zsh -lc 'npm test'", "npm test"),
            ("/bin/bash -c 'npm test'", "npm test"),
            ("/bin/zsh -lc \"npm test\"", "npm test"),
            (
                "/bin/zsh -lc \"CI=1 npm test -- --test-name-pattern '합계'\"",
                "CI=1 npm test -- --test-name-pattern '합계'",
            ),
            ("/bin/zsh -lc 'npm test | tail -5'", "npm test | tail -5"),
            ("/bin/zsh -lc 'npm test\necho done'", "npm test\necho done"),
        ] {
            assert_eq!(script_of(line).as_deref(), Some(script), "{line}");
        }
        for line in [
            "npm test",
            "/bin/zsh -lc 'npm test' extra",
            "/bin/zsh 'npm test'",
            "/bin/zsh -lc 'npm test' && true",
            "/tmp/zsh -lc 'npm test'",
            "zsh -lc 'npm test'",
            "/usr/bin/env -lc 'npm test'",
        ] {
            assert_eq!(script_of(line), None, "{line}");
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
