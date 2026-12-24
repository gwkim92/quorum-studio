//! Programs that search, read or list, whatever option they get. This is no
//! permission to run one: it tells that nothing was deleted when one has run.
use super::super::text::Word;
use std::borrow::Cow;

/// They start nothing and write nothing.
const LOOKS: [&str; 25] = [
    "grep", "egrep", "fgrep", "id", "whoami", "uname", "expr", "seq", "paste", "rev", "tac",
    "numfmt", "printenv", "column", "comm", "fold", "od", "hexdump", "strings", "realpath",
    "readlink", "shasum", "md5", "md5sum", "cksum",
];
/// Actions of `find` that start a program, delete or write.
const ACTIONS: [&str; 9] = [
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls",
];
/// Commands of Git that show something.
const OF_GIT: [&str; 16] = [
    "status",
    "log",
    "diff",
    "show",
    "shortlog",
    "blame",
    "grep",
    "ls-files",
    "ls-tree",
    "rev-parse",
    "rev-list",
    "describe",
    "show-ref",
    "for-each-ref",
    "merge-base",
    "name-rev",
];

pub(in super::super) fn looks(program: &str, words: &[Word]) -> bool {
    if super::reads(program, words) {
        return true;
    }
    let texts = super::texts(words);
    let end = texts.iter().position(|text| *text == "--");
    let options = texts[..end.unwrap_or(texts.len())]
        .iter()
        .filter(|text| text.starts_with('-') && text.len() > 1);
    let long = |starts: &[&str]| {
        let starts = |text: &&&str| starts.iter().any(|start| text.starts_with(start));
        options.clone().any(|text| starts(&text))
    };
    let short = |letters: &[char], values: &str| {
        let mut short = options.clone().filter(|text| !text.starts_with("--"));
        short.any(|text| {
            let given = text.split(|c| values.contains(c)).next().unwrap_or(text);
            given.contains(letters)
        })
    };
    match program {
        _ if LOOKS.contains(&program) => true,
        "rg" => {
            let starts = |text: &&str| {
                let name = text.split('=').next();
                matches!(name, Some("--pre" | "--hostname-bin" | "--search-zip"))
            };
            !options.clone().any(starts) && !short(&['z'], "ABCEMTdefgjmrt")
        }
        "find" => !texts.iter().any(|text| ACTIONS.contains(text)),
        // These can write to a file.
        "sort" => !long(&["--o", "--co"]) && !short(&['o'], "kt"),
        "base64" => !long(&["--o"]) && !short(&['o'], ""),
        "uniq" => texts.len() - options.clone().count() < 2,
        "git" => git_looks(&texts),
        _ => false,
    }
}

fn git_looks(words: &[&str]) -> bool {
    let (command, rest) = match words {
        [
            "--no-pager" | "-P" | "--no-optional-locks",
            command,
            rest @ ..,
        ] => (command, rest),
        ["-C", _, command, rest @ ..] => (command, rest),
        [command, rest @ ..] => (command, rest),
        [] => return false,
    };
    let end = rest.iter().position(|word| *word == "--");
    let mut options = rest[..end.unwrap_or(rest.len())]
        .iter()
        .filter(|word| word.starts_with('-'));
    match *command {
        // Without an option in front it makes a branch.
        "branch" => rest.first().is_none_or(|word| word.starts_with('-')) && options.all(lists),
        "grep" => !options
            .any(|word| word.starts_with("--op") || !word.starts_with("--") && word.contains('O')),
        command => {
            OF_GIT.contains(&command)
                && !options.any(|word| {
                    *word == "--ext"
                        || word.starts_with("--ext-")
                        || word.starts_with("--out") && !word.starts_with("--output-indicator")
                })
        }
    }
}

/// Whether an option of `git branch` only chooses what it shows.
fn lists(option: &&str) -> bool {
    const SHOWS: [&str; 16] = [
        "abbrev",
        "all",
        "color",
        "column",
        "contains",
        "format",
        "ignore-case",
        "list",
        "merged",
        "no-abbrev",
        "no-color",
        "no-column",
        "no-contains",
        "no-merged",
        "omit-empty",
        "points-at",
    ];
    match option.strip_prefix("--") {
        Some(long) => {
            let name = long.split('=').next().unwrap_or(long);
            SHOWS.contains(&name)
                || matches!(
                    name,
                    "remotes" | "show-current" | "sort" | "verbose" | "quiet"
                )
        }
        None => option[1..].chars().all(|c| "ailqrv".contains(c)),
    }
}

/// `!` and `#` mostly stand for themselves where a shell runs a text, but only
/// a simple text has a reading. Here another sign will do that is no part of a
/// name. In a pattern of a shell the first one can turn the meaning around.
pub(in super::super) fn literal(command: &str) -> Cow<'_, str> {
    if !command.contains(['!', '#']) {
        return Cow::Borrowed(command);
    }
    let mut last = ' ';
    let mut chars = command.chars().peekable();
    let mut found = String::with_capacity(command.len());
    while let Some(c) = chars.next() {
        let ends = |c: char| c.is_whitespace() || ";&|()<>".contains(c);
        let next = chars.peek().copied().unwrap_or(' ');
        found.push(match c {
            '!' if last != '[' && ends(next) && next != '(' => '_',
            '!' if last != '[' && next != '(' => ':',
            '#' if !ends(last) && last != '$' => ':',
            _ => c,
        });
        last = c;
    }
    Cow::Owned(found)
}
