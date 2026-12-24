//! Steps that others see or that nobody can undo, found by their words. This is
//! for a text of which nobody knows whether something runs it, such as a file
//! that the same command line writes.
use super::places::decoded;

const STEPS: &[&str] = &[
    "gh auth",
    "gh pr create",
    "gh run rerun",
    "gh workflow",
    "git clean",
    "git config",
    "git push",
    "git reset",
    "npm publish",
    "printenv",
    "sudo ",
];
const PARTS: &[&str] = &[
    "--no-verify",
    "/dev/tcp/",
    "/dev/udp/",
    "connect-code",
    "local-token",
];
/// Options that sound like one that asks nothing, and do something else.
const HARMLESS: &[&str] = &[
    "--force-color",
    "--force-exclude",
    "--force-recreate",
    "--force-reinstall",
    "--force-rm",
    "--forceexit",
];

pub(super) fn named_in(text: &str) -> bool {
    [text, &decoded(text)].into_iter().any(named)
}

fn named(text: &str) -> bool {
    let plain = text.to_lowercase().replace(['\'', '"', '\\'], "");
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    STEPS.iter().any(|step| has_words(&line, step))
        || PARTS.iter().any(|part| line.contains(part))
        || line.match_indices("--force").any(|(at, _)| {
            let option = |c: char| c.is_alphanumeric() || c == '-';
            let end = line[at..].find(|c| !option(c));
            let option = &line[at..end.map_or(line.len(), |length| at + length)];
            !HARMLESS.contains(&option)
        })
}

/// Whether these words stand there, and not only as a part of longer ones.
fn has_words(line: &str, words: &str) -> bool {
    line.match_indices(words).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let behind = line[at + words.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric)
            && (words.ends_with(' ') || !behind.is_some_and(char::is_alphanumeric))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_found_in_every_kind_of_text() {
        for text in [
            "git push",
            "x:\n\tgit  push origin",
            "x:\\n\\tgit push",
            "{\"scripts\":{\"x\":\"git push\"}}",
            "/usr/bin/git push",
            "'git' push",
            "a=git push",
            "sudo ls",
            "x --force",
            "x --force-with-lease",
            "x --force=1",
            "cat </dev/tcp/x/80",
        ] {
            assert!(named_in(text), "{text}");
        }
        for text in [
            "legit push",
            "git pushes",
            "git, push",
            "git pull",
            "pseudo code",
            "docker compose up --force-recreate",
            "jest --forceExit",
            "a force",
        ] {
            assert!(!named_in(text), "{text}");
        }
    }
}
