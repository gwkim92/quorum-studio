//! Programs that take a word of a deletion only for something to look for, to
//! show, to keep or to test. With an option that is not listed here nobody
//! knows what such a program does.
use super::text::Word;

mod checks;
mod looks;
pub(super) use checks::{pushes, runs};
pub(super) use looks::{literal, looks};

/// The options that a program can get.
#[derive(Clone, Copy)]
struct Takes {
    /// Letters behind one dash.
    letters: &'static str,
    /// The same, with a value behind them.
    values: &'static str,
    /// Names behind two dashes. With `=` they have a value, and with `?` they
    /// can have one behind an equals sign.
    names: &'static [&'static str],
}

/// These start nothing and write nothing, whatever they get.
const SHOWS: [&str; 24] = [
    "cat", "head", "tail", "wc", "ls", "echo", "pwd", "true", "false", ":", "basename", "dirname",
    "stat", "du", "df", "date", "sleep", "diff", "cmp", "cut", "tr", "nl", "jq", "which",
];

const GREP: Takes = Takes {
    letters: "rRnilLcvwxEFGPoqshHIaUbyz",
    values: "eABCm",
    names: &[
        "include=",
        "exclude=",
        "exclude-dir=",
        "color?",
        "colour?",
        "line-number",
        "ignore-case",
        "count",
        "files-with-matches",
        "files-without-match",
        "only-matching",
        "recursive",
        "fixed-strings",
        "extended-regexp",
        "perl-regexp",
        "word-regexp",
        "line-regexp",
        "invert-match",
        "no-filename",
        "with-filename",
        "no-messages",
        "quiet",
        "context=",
        "after-context=",
        "before-context=",
        "max-count=",
        "regexp=",
    ],
};
const RIPGREP: Takes = Takes {
    letters: "nNilcvwxFPSsuUoHIqp0",
    values: "eABCmtTgr",
    names: &[
        "files",
        "hidden",
        "no-ignore",
        "no-ignore-vcs",
        "glob=",
        "iglob=",
        "type=",
        "type-not=",
        "json",
        "stats",
        "sort=",
        "sortr=",
        "heading",
        "no-heading",
        "color=",
        "count",
        "count-matches",
        "files-with-matches",
        "files-without-match",
        "multiline",
        "max-depth=",
        "max-count=",
        "max-columns=",
        "pcre2",
        "trim",
        "vimgrep",
        "column",
        "only-matching",
        "replace=",
        "line-number",
        "no-line-number",
        "no-filename",
        "with-filename",
        "ignore-case",
        "smart-case",
        "case-sensitive",
        "fixed-strings",
        "word-regexp",
        "invert-match",
        "quiet",
        "context=",
        "after-context=",
        "before-context=",
        "regexp=",
    ],
};
const SORT: Takes = Takes {
    letters: "bdfgihMnRrsuVcCz",
    values: "kt",
    names: &[
        "reverse",
        "unique",
        "numeric-sort",
        "human-numeric-sort",
        "version-sort",
        "ignore-case",
        "stable",
        "key=",
        "field-separator=",
    ],
};
const UNIQ: Takes = Takes {
    letters: "cdDui",
    values: "fsw",
    names: &["count", "repeated", "unique", "ignore-case"],
};

const OF_HISTORY: &[&str] = &[
    "stat?",
    "shortstat",
    "numstat",
    "dirstat?",
    "summary",
    "name-only",
    "name-status",
    "oneline",
    "graph",
    "all",
    "branches?",
    "tags?",
    "remotes?",
    "decorate?",
    "no-decorate",
    "grep=",
    "author=",
    "committer=",
    "since=",
    "until=",
    "after=",
    "before=",
    "format=",
    "pretty?",
    "date=",
    "abbrev-commit",
    "abbrev?",
    "follow",
    "cached",
    "staged",
    "merge-base",
    "color?",
    "no-color",
    "word-diff?",
    "color-words?",
    "diff-filter=",
    "first-parent",
    "merges",
    "no-merges",
    "reverse",
    "max-count=",
    "skip=",
    "patch",
    "no-patch",
    "patch-with-stat",
    "ignore-all-space",
    "ignore-space-change",
    "ignore-blank-lines",
    "unified=",
    "function-context",
    "minimal",
    "patience",
    "histogram",
    "exit-code",
    "quiet",
    "check",
    "all-match",
    "invert-grep",
    "regexp-ignore-case",
    "extended-regexp",
    "fixed-strings",
    "perl-regexp",
    "pickaxe-regex",
    "pickaxe-all",
    "left-right",
    "cherry-pick",
    "full-history",
    "no-index",
    "text",
    "raw",
    "no-renames",
    "find-renames?",
    "find-copies?",
    "no-ext-diff",
    "no-textconv",
    "relative?",
];
const HISTORY: Takes = Takes {
    letters: "pusabwRzNMCDBtcmiEFPgqWr",
    values: "nSGUL",
    names: OF_HISTORY,
};
const STATUS: Takes = Takes {
    letters: "suzbv",
    values: "",
    names: &[
        "short",
        "branch",
        "porcelain?",
        "ignored?",
        "untracked-files?",
        "long",
        "show-stash",
        "verbose",
    ],
};
const BLAME: Takes = Takes {
    letters: "wMCesltnfpcb",
    values: "L",
    names: &["date=", "porcelain", "line-porcelain", "show-email"],
};
const ADD: Takes = Takes {
    letters: "AuNnvf",
    values: "",
    names: &[
        "all",
        "update",
        "intent-to-add",
        "dry-run",
        "verbose",
        "force",
        "renormalize",
        "ignore-errors",
    ],
};
const LISTS: Takes = Takes {
    letters: "comdsuzt",
    values: "",
    names: &[
        "others",
        "cached",
        "modified",
        "deleted",
        "stage",
        "exclude-standard",
        "error-unmatch",
        "full-name",
    ],
};
const REVISION: Takes = Takes {
    letters: "q",
    values: "",
    names: &[
        "abbrev-ref",
        "short?",
        "verify",
        "quiet",
        "show-toplevel",
        "show-prefix",
        "git-dir",
        "git-common-dir",
        "is-inside-work-tree",
        "symbolic-full-name",
    ],
};

/// Whether a command only shows, stages or prepares something: it makes no
/// link, deletes nothing and starts nothing of the project.
pub(super) fn reads(program: &str, words: &[Word]) -> bool {
    let first = words.first().map(|word| word.text.as_str());
    let plain = || words.iter().all(|word| !word.open);
    match program {
        _ if SHOWS.contains(&program) => true,
        // With this letter it writes a list of its own.
        "file" => !words.iter().any(|word| {
            word.text.starts_with('-') && (word.text.contains('C') || word.text == "--compile")
        }),
        // Some shells work out a number behind a comparison, and what stands
        // in it.
        "test" | "[" => {
            let brackets = program == "test" || words.last().is_some_and(|last| last.text == "]");
            brackets && plain() && !words.iter().any(is_worked_out)
        }
        // It can set a variable.
        "printf" => {
            first.is_none_or(|text| !text.starts_with('-') && !words.iter().any(is_worked_out))
        }
        "command" => matches!(words, [option, name] if option.text == "-v" && !name.open),
        "mkdir" | "touch" | "chmod" => plain(),
        // Copies of whole folders bring their links along.
        "cp" => {
            let letters = |text: &str| text[1..].chars().all(|c| "finvp".contains(c));
            plain()
                && words
                    .iter()
                    .all(|word| !word.text.starts_with('-') || letters(&word.text))
        }
        "set" => matches!(
            texts(words).as_slice(),
            ["-e" | "-u" | "-x" | "-eu" | "-ex" | "-eux"]
                | ["-euo" | "-eo" | "-euxo" | "-o", "pipefail"]
        ),
        "grep" | "egrep" | "fgrep" => operands(words, &GREP).is_some(),
        "rg" => operands(words, &RIPGREP).is_some(),
        "sort" => operands(words, &SORT).is_some(),
        // A second file would take the result.
        "uniq" => operands(words, &UNIQ).is_some_and(|files| {
            files.len() < 2 && files.iter().all(|file| file.pattern.is_none())
        }),
        "sed" => shows_lines(words),
        "awk" => shows_fields(words),
        "git" => git_reads(words),
        // It reads the file and does not run it.
        "node" => matches!(words, [option, file]
            if matches!(option.text.as_str(), "--check" | "-c") && !file.text.starts_with('-') && !file.open),
        _ => false,
    }
}

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|word| word.text.as_str()).collect()
}

fn is_worked_out(word: &Word) -> bool {
    word.text.contains(['$', '`']) || word.text.contains('[') && word.text.len() > 1
}

/// What stands beside the options. None if one of them is not listed.
fn operands<'a>(words: &'a [Word], takes: &Takes) -> Option<Vec<&'a Word>> {
    let mut found = Vec::new();
    let mut rest = words.iter();
    let mut options = true;
    while let Some(word) = rest.next() {
        // A name that comes with a pattern could be an option.
        if word.pattern == Some(0) {
            return None;
        }
        let text = word.text.as_str();
        if !options || !text.starts_with('-') || text == "-" {
            found.push(word);
            continue;
        }
        // What looks like an option here could be one.
        let is_value = |word: &&Word| !word.text.starts_with("--") && word.pattern != Some(0);
        let mut value = || rest.next().filter(is_value);
        if text == "--" {
            options = false;
        } else if let Some(long) = text.strip_prefix("--") {
            let (name, given) = match long.split_once('=') {
                Some((name, _)) => (name, true),
                None => (long, false),
            };
            let known = |known: &&&str| known.trim_end_matches(['=', '?']) == name;
            let takes = takes.names.iter().find(known)?;
            if given && !takes.ends_with(['=', '?']) {
                return None;
            }
            if !given && takes.ends_with('=') {
                value()?;
            }
        } else if text[1..].chars().any(|c| !c.is_ascii_digit()) {
            let mut letters = text[1..].chars();
            while let Some(c) = letters.next() {
                if takes.values.contains(c) {
                    if letters.as_str().is_empty() {
                        value()?;
                    }
                    break;
                }
                if !takes.letters.contains(c) {
                    return None;
                }
            }
        }
    }
    Some(found)
}

/// `sed -n` with a script that only prints lines
fn shows_lines(words: &[Word]) -> bool {
    let options = words.iter().take_while(|word| word.text.starts_with('-'));
    let (options, rest) = words.split_at(options.count());
    let known = |word: &Word| {
        matches!(
            word.text.as_str(),
            "-n" | "-E" | "-r" | "-nE" | "-En" | "-nr"
        )
    };
    let silent = options.iter().any(|word| word.text.contains('n'));
    let Some((script, files)) = rest.split_first() else {
        return false;
    };
    let is_file = |word: &Word| !word.text.starts_with('-') && word.pattern != Some(0);
    options.iter().all(known)
        && silent
        && script.pattern.is_none()
        && !script.open
        && files.iter().all(is_file)
        && prints(&script.text)
}

/// `12p`, `1,80p`, `$p`, `/from/,/to/p`, and several of them behind `;`
fn prints(script: &str) -> bool {
    let mut rest = script;
    loop {
        let Some(mut after) = after_address(rest) else {
            return false;
        };
        if let Some(second) = after.strip_prefix(',') {
            let Some(end) = after_address(second.strip_prefix('+').unwrap_or(second)) else {
                return false;
            };
            after = end;
        }
        let Some(end) = after.trim_start_matches(' ').strip_prefix('p') else {
            return false;
        };
        match end.trim_start_matches(' ') {
            "" => return true,
            more => match more.strip_prefix(';') {
                Some(more) => rest = more.trim_start_matches(' '),
                None => return false,
            },
        }
    }
}

fn after_address(script: &str) -> Option<&str> {
    if let Some(rest) = script.strip_prefix('$') {
        return Some(rest);
    }
    let Some(pattern) = script.strip_prefix('/') else {
        let rest = script.trim_start_matches(|c: char| c.is_ascii_digit());
        return (rest.len() < script.len()).then_some(rest);
    };
    let (mut chars, mut in_brackets) = (pattern.char_indices(), false);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => drop(chars.next()?),
            // A bracket at the start of a set stands for itself.
            '[' if matches!(pattern[at + 1..].chars().next()?, ']' | '^') => return None,
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            '\n' => return None,
            '/' if in_brackets => return None,
            '/' => return Some(&pattern[at + 1..]),
            _ => (),
        }
    }
    None
}

/// `awk` with a program that only prints. It has no way to a file or to
/// another program but these signs and words.
fn shows_fields(words: &[Word]) -> bool {
    let words = match words {
        [option, separator, rest @ ..] if option.text == "-F" && !separator.open => rest,
        [option, rest @ ..] if option.text.starts_with("-F") && !option.open => rest,
        _ => words,
    };
    let Some((program, files)) = words.split_first() else {
        return false;
    };
    let text = &program.text;
    let is_file = |word: &Word| !word.text.starts_with('-') && word.pattern != Some(0);
    program.pattern.is_none()
        && !program.open
        && !text.starts_with('-')
        && !text.contains(['|', '>', '<', '@'])
        && !text.contains("\\\n")
        && !text.contains("system")
        && !text.contains("getline")
        && files.iter().all(is_file)
}

fn git_reads(words: &[Word]) -> bool {
    let words = match words {
        [first, rest @ ..] if first.text == "--no-pager" => rest,
        _ => words,
    };
    let Some((command, rest)) = words.split_first() else {
        return false;
    };
    let takes = match command.text.as_str() {
        "diff" | "log" | "show" | "shortlog" => HISTORY,
        "status" => STATUS,
        "blame" => BLAME,
        "add" => ADD,
        "ls-files" => LISTS,
        "rev-parse" => REVISION,
        "grep" => GREP,
        _ => return false,
    };
    operands(rest, &takes).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_script_that_prints_is_a_reading() {
        for script in [
            "1p",
            "1,80p",
            "$p",
            "5,$p",
            "5,+3p",
            "/a b/p",
            "/a/,/b/p",
            "/a\\/b/,$p",
            "1p;5,9p",
            "1p; /x[a-z]/p",
            "/rm -rf/,/^}/p",
        ] {
            assert!(prints(script), "{script}");
        }
        for script in [
            "",
            "p",
            "1",
            "1d",
            "1,80d",
            "1w x",
            "1p;w x",
            "/a/w x",
            "s/a/b/",
            "s/a/b/w x",
            "1e rm",
            "/[/p;/]/w x/p",
            "/[]/p]/w x/p",
            "/[^/]/w x/p",
            "\\,a,p",
            "1p\nw x",
            "1,2,3p",
            "1!p",
            "{p;w x\n}",
            "/a/I,/b/p",
            "1~2p",
            "/a\\",
            "/a",
        ] {
            assert!(!prints(script), "{script}");
        }
    }
}
