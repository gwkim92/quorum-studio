//! Read a shell text without running it. The approval card, the deny list and
//! the "same command" grant need to know what one line would do. A text that
//! is not plainly one command is never treated as one.
use std::{
    borrow::Cow,
    path::{Component, Path},
    str::Chars,
};

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];
const SHELL_DIRS: &[&str] = &[
    "",
    "/bin",
    "/usr/bin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
];
// Words that only talk about a secret, as in a search for `password`.
const SECRET_WORDS: &[&str] = &[
    ".env.example",
    ".env.sample",
    ".env.template",
    "password",
    "authorization",
    "api_key",
    "api-key",
];

/// Split into words like a POSIX shell. Nothing is expanded, so a text that
/// asks the shell for more than splitting has no word list.
fn words(text: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => found.extend(word.take()),
            '\'' => single_quoted(&mut chars, word.get_or_insert_default())?,
            '"' => double_quoted(&mut chars, word.get_or_insert_default())?,
            '\\' => {
                let escaped = chars.next().filter(|c| *c != '\n')?;
                word.get_or_insert_default().push(escaped);
            }
            c if c.is_control() || ";&|<>()`$*?[]{}".contains(c) => return None,
            '~' | '#' | '!' | '=' if word.is_none() => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    found.extend(word);
    Some(found)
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

/// Codex reports `npm test` as `/bin/zsh -lc 'npm test'`. The user decides
/// about the inner text. Every other form stays exactly as it was sent.
pub(crate) fn unwrap_shell(command: &str) -> Cow<'_, str> {
    match words(command).and_then(shell_script) {
        Some(script) => Cow::Owned(script),
        None => Cow::Borrowed(command),
    }
}

fn shell_script(words: Vec<String>) -> Option<String> {
    let shell = Path::new(words.first()?);
    if !SHELLS.contains(&shell.file_name()?.to_str()?)
        || !SHELL_DIRS.contains(&shell.parent()?.to_str()?)
    {
        return None;
    }
    let script = match &words[1..] {
        [flags, script] if flags == "-c" || flags == "-lc" => script,
        [login, flags, script] if login == "-l" && flags == "-c" => script,
        _ => return None,
    };
    (!script.trim().is_empty()).then(|| script.clone())
}

/// The text that Codex wants to type into a program which already runs.
pub(crate) fn typed_text(command: &str) -> Option<String> {
    typed(command).map(|(_, text)| text)
}

/// The same with the number of the program. Codex asks with
/// `write_stdin --session-id 5 y`, and quotes for a shell what is more than
/// one word. None for every other form.
pub(crate) fn typed(command: &str) -> Option<(u64, String)> {
    let mut words = words(command)?;
    let text = words.pop().filter(|text| !text.is_empty())?;
    match words.as_slice() {
        [program, option, session] if program == "write_stdin" && option == "--session-id" => {
            Some((session.parse().ok()?, text))
        }
        _ => None,
    }
}

/// Such a request for another text.
pub(crate) fn types(program: u64, text: &str) -> String {
    let text = text.replace('\'', r"'\''");
    format!("write_stdin --session-id {program} '{text}'")
}

/// The characters of a command that can be remembered. A chain, a redirect,
/// an expansion or an invisible character has no place here, not even inside
/// quotes that another program may evaluate.
fn plain(c: char) -> bool {
    c.is_alphanumeric() || " _-./@+%,:=~#!'\"\\*?[]{}()".contains(c)
}

/// The words of a text that runs exactly one command as written.
pub(crate) fn single_command(command: &str) -> Option<Vec<String>> {
    command
        .chars()
        .all(plain)
        .then(|| words(command))
        .flatten()
        .filter(|words| !words.is_empty())
}

/// Whether a text runs several commands, one after or into the other. Only a
/// sign that certainly does so counts, unlike the one in `2>&1`.
pub(crate) fn joins_commands(text: &str) -> bool {
    let mut chars = text.trim().chars();
    let mut last = ' ';
    while let Some(c) = chars.next() {
        let next = chars.clone().next();
        let redirects = c == '&' && (matches!(last, '<' | '>') || next == Some('>'));
        let read = match c {
            '\'' => single_quoted(&mut chars, &mut String::new()),
            '"' => double_quoted(&mut chars, &mut String::new()),
            '\\' => chars.next().map(drop),
            ';' | '&' | '|' | '\n' if next.is_some() && !redirects => return true,
            _ => Some(()),
        };
        if read.is_none() {
            return false;
        }
        last = c;
    }
    false
}

/// Whether an argument may name a place outside `root`. The options of each
/// program are unknown, so every part that could be a path counts.
pub(crate) fn leaves_folder(words: &[String], root: &Path) -> bool {
    match root.canonicalize() {
        Ok(root) => words.iter().any(|word| word_leaves(word, &root)),
        Err(_) => true,
    }
}

fn word_leaves(word: &str, root: &Path) -> bool {
    let plain = |c: char| c.is_alphanumeric() || "._-/@+%~*{}=:,".contains(c);
    if word.contains('/') && !word.chars().all(plain) {
        return true;
    }
    word.split(['=', ':', ',']).any(|part| {
        let path = Path::new(part);
        part.starts_with('~')
            || part.starts_with('-') && part.contains('/')
            || path.components().any(|c| c == Component::ParentDir)
            || !stays_inside(&root.join(path), root)
    })
}

// A link inside the folder can point anywhere. A name that does not exist
// yet is judged by its nearest existing parent.
fn stays_inside(path: &Path, root: &Path) -> bool {
    path.ancestors()
        .find(|p| p.symlink_metadata().is_ok())
        .and_then(|p| p.canonicalize().ok())
        .is_some_and(|real| real.starts_with(root))
}

/// The deny list also matches words that merely talk about a secret. Without
/// them the rest of the command must still pass the same list.
pub(crate) fn only_names_secrets(command: &str, denied: impl Fn(&str) -> bool) -> bool {
    let mut rest = command.to_ascii_lowercase();
    for word in SECRET_WORDS {
        rest = rest.replace(word, "word");
    }
    denied(command) && !denied(&rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_for_a_running_program_is_read_as_codex_writes_it() {
        let sent = |text: &str| typed_text(&format!("write_stdin --session-id 58420 {text}"));
        // As two installed versions have sent it.
        for (text, typed) in [
            ("exit", "exit"),
            ("'y\n'", "y\n"),
            ("'one\r\ntwo\n'", "one\r\ntwo\n"),
            ("'\u{1b}[A'", "\u{1b}[A"),
            ("'\u{4}'", "\u{4}"),
            ("'a\tb\n'", "a\tb\n"),
            ("'한국어 \u{200b}\n'", "한국어 \u{200b}\n"),
            ("'say \"x\" $HOME `id`\n'", "say \"x\" $HOME `id`\n"),
            ("\"it's\n\"", "it's\n"),
            (r#""a\\nb""#, r"a\nb"),
            (r#""a'b\\'c""#, r"a'b\'c"),
        ] {
            assert_eq!(sent(text).as_deref(), Some(typed), "{text}");
        }
        for text in ["", "''", "a b", r#""$(id)""#, "a;b", "'a"] {
            assert_eq!(sent(text), None, "{text}");
        }
        for command in [
            "npm test",
            "write_stdin 5 y",
            "write_stdin --session-id x y",
            "write_stdin --session 5 y",
            "other --session-id 5 y",
        ] {
            assert_eq!(typed_text(command), None, "{command}");
        }
    }

    #[test]
    fn several_commands_are_told_from_one_with_a_redirect() {
        for text in ["a && b", "a; b", "a | b", "a\nb", "a & b", "echo 'x' ; b"] {
            assert!(joins_commands(text), "{text}");
        }
        for text in [
            "npm test > log.txt 2>&1",
            "npm test &> log.txt",
            "echo 'a && b' \"c; d\" e\\;f",
            "npm start &",
            "npm test;\n",
            "ls ~/Library",
            "echo \"$HOME\"",
        ] {
            assert!(!joins_commands(text), "{text}");
        }
    }

    #[test]
    fn only_a_plain_login_shell_wrapper_is_removed() {
        for (sent, shown) in [
            ("/bin/zsh -lc 'npm test'", "npm test"),
            (
                "bash -c 'npm test && npm run lint'",
                "npm test && npm run lint",
            ),
            (
                "/bin/bash -l -c \"git commit -m 'work'\"",
                "git commit -m 'work'",
            ),
            (r#"/bin/zsh -lc 'echo '\''a'\'''"#, "echo 'a'"),
            (r#"/bin/zsh -lc "echo \"\$HOME\"""#, r#"echo "$HOME""#),
            ("/bin/zsh -lc 'a\nb'", "a\nb"),
        ] {
            assert_eq!(unwrap_shell(sent), shown, "{sent}");
        }
        for kept in [
            "npm test",
            "./bash -lc 'npm test'",
            "/tmp/zsh -lc 'npm test'",
            "/bash -lc 'npm test'",
            "bash -lc 'npm test' extra",
            "bash -lc 'npm test' && rm file",
            "bash -lc \"$(cat script)\"",
            "bash -lc 'unterminated",
            "bash -lc ' '",
            "bash script.sh",
            "env bash -lc 'npm test'",
        ] {
            assert_eq!(unwrap_shell(kept), kept);
        }
    }

    #[test]
    fn a_single_command_has_no_links_redirects_or_expansion() {
        assert_eq!(
            single_command("npm run build -- --mode 'my mode'").unwrap(),
            ["npm", "run", "build", "--", "--mode", "my mode"]
        );
        assert!(single_command("npx eslint \"src/**/*.ts\"").is_some());
        for text in [
            "",
            "npm test && npm run build",
            "npm test; ls",
            "npm test | tee log",
            "npm test > log",
            "npm test &",
            "echo $HOME",
            "echo `id`",
            "echo \"$(id)\"",
            "sh -c 'npm test; id'",
            "rm *.log",
            "npm test\nid",
            "npm test # note",
            "npm test ^ id",
            "npm\u{200b} test",
        ] {
            assert_eq!(single_command(text), None, "{text}");
        }
    }

    #[test]
    fn a_path_outside_the_folder_is_found_in_any_argument_form() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir(dir.path().join("other")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("other"), root.join("linked")).unwrap();
        let leaves = |text: &str| leaves_folder(&single_command(text).unwrap(), &root);
        for inside in [
            "npm run build",
            "node src/new/file.js",
            "npx eslint 'src/**/*.{ts,tsx}'",
            "npm install @scope/name",
            "git log a..b",
            "cargo test --test=name",
        ] {
            assert!(!leaves(inside), "{inside}");
        }
        for outside in [
            "cat /etc/hosts",
            "cat ../other/file",
            "node src/../../other/file.js",
            "cat 'my dir/../../x'",
            "tool --config=/etc/tool",
            "tool --config=~/tool",
            "cc -I/usr/include x.c",
            "cat linked/file",
            "tool --file=linked/file",
            "git clone https://example.test/x",
            "/usr/bin/env node",
        ] {
            assert!(leaves(outside), "{outside}");
        }
        assert!(leaves_folder(&["npm".into()], &root.join("missing")));
    }

    #[test]
    fn a_search_for_a_secret_word_is_not_a_secret() {
        let harmless = |text| only_names_secrets(text, crate::terminal::denied_agent_command);
        for text in [
            "grep -rn password src",
            "rg -n api_key src",
            "node --test tests/password.test.mjs",
            "git log --oneline --grep authorization",
            "cat .env.example",
        ] {
            assert!(harmless(text), "{text}");
        }
        for text in [
            "npm test",
            "cat .env",
            "cat .env.example .env",
            "git push origin password",
            "curl -H 'Authorization: Bearer abc'",
            "sudo grep password file",
        ] {
            assert!(!harmless(text), "{text}");
        }
    }
}
