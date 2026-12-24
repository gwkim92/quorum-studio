//! The words of a deletion or a move, anywhere in a text. They are looked for
//! without reading the text as a shell would, so nothing can hide one that
//! stands there.
use std::cell::LazyCell;

mod names;

/// Programs that delete or move files, wherever their name stands.
const PROGRAMS: [&str; 23] = [
    "rm",
    "rmdir",
    "unlink",
    "mv",
    "rimraf",
    "del-cli",
    "trash-put",
    "srm",
    "shred",
    "grm",
    "grmdir",
    "gunlink",
    "gmv",
    "gshred",
    "move-item",
    "zmv",
    "mmv",
    "qmv",
    "vidir",
    "trash-rm",
    "trash-empty",
    "rmtrash",
    "safe-rm",
];
/// These are also usual words. They count where a command can start.
const WORDS: [&str; 5] = ["trash", "rename", "del", "erase", "remove-item"];
/// Options with which another program deletes or moves files.
const OPTIONS: [&str; 4] = [
    "-delete",
    "--remove-source-files",
    "--remove-files",
    "-sdel",
];
/// Words in front of a command that starts another one.
const STARTERS: [&str; 16] = [
    "xargs", "sudo", "doas", "env", "exec", "command", "builtin", "time", "nohup", "nice", "do",
    "then", "else", "find", "fd", "npx",
];
/// Programs that run a text as commands.
const RUNS_TEXTS: [&str; 12] = [
    "sh", "bash", "zsh", "dash", "ksh", "fish", "eval", "trap", "alias", "ssh", "su", "perl",
];
/// Names in a program text that say it by themselves.
const NAMES: [&str; 23] = [
    "rmtree",
    "removedirs",
    "rmsync",
    "unlinksync",
    "rmdirsync",
    "renamesync",
    "removesync",
    "movesync",
    "remove_tree",
    "remove_dir",
    "remove_dir_all",
    "remove_file",
    "removeall",
    "trashitem",
    "deletefile",
    "send2trash",
    "move_to_trash",
    "rm_rf",
    "rm_r",
    "rm_f",
    "deletesync",
    "deleterecursively",
    "deleteifexists",
];
/// Calls that delete or move a file if their name is not a part of another.
const CALLS: [&str; 7] = [
    "unlink",
    "rmdir",
    "rename",
    "rm",
    "mv",
    "emptydir",
    "emptydirsync",
];
/// What a program text has to name, and the words that are a sign beside it.
const PAIRS: [(&str, &[&str]); 10] = [
    ("os", &["remove", "unlink", "rmdir", "rename", "renames"]),
    ("shutil", &["move"]),
    ("fs", &["remove", "unlink", "rmdir", "rename", "move"]),
    ("fsp", &["remove", "unlink", "rmdir", "rename", "move"]),
    ("path", &["unlink", "rmdir"]),
    ("pathlib", &["unlink", "rmdir"]),
    ("deno", &["remove", "removesync", "rename"]),
    ("fileutils", &["rm", "rmdir", "mv", "move", "remove"]),
    ("osascript", &["delete", "move"]),
    ("filemanager", &["remove", "move", "removeitem", "moveitem"]),
];
/// The same with the exact way in which they stand together.
const PHRASES: [&str; 22] = [
    "file.delete",
    "file.rename",
    "file.unlink",
    "dir.delete",
    "dir.rmdir",
    "dir.unlink",
    "fs::rename",
    "fs::remove",
    "file::copy",
    "os.replace",
    "(os).replace",
    "file::delete",
    "file::rename",
    "file::unlink",
    "dir::delete",
    "dir::rmdir",
    "dir::unlink",
    "file.move",
    "files.delete",
    "files.move",
    "directory.delete",
    "directory.move",
];
/// What a path of Ruby can do with its file.
const OF_A_PATH: [&str; 4] = ["delete", "rename", "unlink", "rmdir"];

/// A shell joins two lines behind a backslash, but not every one: a line of a
/// note ends where it ends. So both readings count.
pub(super) fn found(text: &str) -> bool {
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    has_a_sign(&joined)
        || joined.len() < text.len() && (has_a_sign(text) || has_a_sign(&behind_notes(text)))
        || names::puts_one_together(text)
}

/// The text with joined lines, except for those behind a line with a `#`.
fn behind_notes(text: &str) -> String {
    let (mut joined, mut notes) = (String::new(), false);
    for line in text.split_inclusive('\n') {
        notes |= line.contains('#');
        match line.strip_suffix("\\\n") {
            Some(line) if !notes => joined.push_str(line),
            _ => {
                joined.push_str(line);
                notes = false;
            }
        }
    }
    joined
}

fn has_a_sign(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    // A name in pieces, as in r''m, is still that name for a shell.
    let joined = text.replace(['\'', '"', '\\'], "");
    let apart = text.replace(['\'', '"', '\\'], " ");
    [&text, &joined, &apart]
        .into_iter()
        .any(|text| runs_a_program(text))
        || spells_letters(&text)
        || calls(&joined)
        || replaces_a_file(&text)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || "_-./@+".contains(c)
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A character by its number, as in $'\x72m'.
fn spells_letters(text: &str) -> bool {
    text.split("$'").skip(1).any(|rest| {
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '\'' => return false,
                '\\' => {
                    let escaped = chars.next().unwrap_or_default();
                    if escaped.is_ascii_digit() || matches!(escaped, 'x' | 'u') {
                        return true;
                    }
                }
                _ => (),
            }
        }
        false
    })
}

/// Whether a program in this text runs another text as commands.
pub(super) fn runs_texts(text: &str) -> bool {
    words(text).any(|word| RUNS_TEXTS.contains(&base(word)))
}

fn runs_a_program(text: &str) -> bool {
    // Every place where a shell could start a command begins a new piece.
    let starts = |c: char| ";&|(){}`\n\r".contains(c);
    let quote = |c: char| matches!(c, '\'' | '"');
    // A quoted text starts with a command only if something runs it.
    let runs_texts = runs_texts(text);
    let names_a_tree = LazyCell::new(|| {
        text.split(|c: char| !is_name(c))
            .any(|word| matches!(word, "clean" | "worktree"))
    });
    zips_away(text)
        || text
            .split(|c| starts(c) || quote(c))
            .any(|piece| names_one(piece) || git(piece, || *names_a_tree) || gio(piece))
        || text
            .split(|c| starts(c) || runs_texts && quote(c))
            .any(first)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty())
}

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn names_one(piece: &str) -> bool {
    let of_git = LazyCell::new(|| is_of_git(piece));
    words(piece).any(|word| {
        PROGRAMS.contains(&base(word))
            || OPTIONS.contains(&word)
            || (word == "--del" || word.starts_with("--dele")) && !*of_git
    })
}

/// Whether this runs Git or the program of GitHub itself. There the option to
/// delete means a branch on the server. A path can have such a name as well.
fn is_of_git(piece: &str) -> bool {
    const BEFORE: [&str; 13] = [
        "xargs", "sudo", "env", "exec", "command", "time", "nohup", "nice", "do", "then", "else",
        "if", "!",
    ];
    let mut words = piece.split_whitespace();
    let program = words.find(|word| !sets_a_value(word) && !BEFORE.contains(word));
    program.is_some_and(|word| matches!(base(word), "git" | "gh"))
        && !words.any(|word| base(word) == "rsync")
}

/// `NAME=x`, `NAME+=x` and `NAME[1]=x`
fn sets_a_value(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let name = name.trim_end_matches('+');
        let name = name.split_once('[').map_or(name, |(name, _)| name);
        !name.is_empty() && name.chars().all(is_name)
    })
}

/// A usual word at the start of a command, or behind one that starts another.
fn first(piece: &str) -> bool {
    let words_of = piece.split_whitespace();
    let mut command = words_of.skip_while(|word| sets_a_value(word)).peekable();
    // A shell completes a pattern to the name of a program.
    let of_system = |word: &&str| word.starts_with("/bin/") || word.starts_with("/usr/bin/");
    if command
        .peek()
        .is_some_and(|word| of_system(word) && word.contains(['*', '?', '[']))
    {
        return true;
    }
    let mut words = command.flat_map(words).map(base);
    match words.next() {
        Some(word) if WORDS.contains(&word) => true,
        Some(word) if STARTERS.contains(&word) => words.any(|word| WORDS.contains(&word)),
        _ => false,
    }
}

/// `git clean`, `git rm`, `git mv` and the same for a checkout beside it.
/// `names_a_tree` tells whether the whole text has a word for one of them.
fn git(piece: &str, names_a_tree: impl Fn() -> bool) -> bool {
    let words: Vec<&str> = piece.split_whitespace().collect();
    let Some(at) = words.iter().position(|word| base(word) == "git") else {
        return false;
    };
    let rest = &words[at + 1..];
    match rest {
        ["clean" | "rm" | "mv", ..] => true,
        ["worktree", rest @ ..] => rest.iter().any(|word| matches!(*word, "remove" | "move")),
        // An option can take the next word, and a variable can be any word.
        [option, ..] if option.starts_with('-') || option.contains('$') => names_a_tree(),
        _ => false,
    }
}

/// `gio trash` and its like
fn gio(piece: &str) -> bool {
    let mut words = words(piece).map(base);
    words.any(|word| word == "gio")
        && words.any(|word| matches!(word, "trash" | "remove" | "move" | "rename"))
}

/// `zip -m` deletes what it has packed.
fn zips_away(text: &str) -> bool {
    let mut words = text.split(|c: char| !is_word(c));
    words.any(|word| base(word) == "zip")
        && words.any(|word| {
            word == "--move"
                || word.strip_prefix('-').is_some_and(|letters| {
                    letters.contains('m') && letters.chars().all(|c| c.is_ascii_alphabetic())
                })
        })
}

fn calls(text: &str) -> bool {
    let names: Vec<&str> = text.split(|c| !is_name(c)).collect();
    names.iter().any(|name| NAMES.contains(name))
        || PAIRS
            .iter()
            .any(|(of, does)| names.contains(of) && names.iter().any(|name| does.contains(name)))
        || PHRASES.iter().any(|phrase| text.contains(phrase))
        || names.contains(&"bun") && text.contains(".delete(")
        || ["pathname.new(", "pathname("]
            .iter()
            .any(|path| text.contains(path))
            && names.iter().any(|name| OF_A_PATH.contains(name))
        || takes_from_os(text)
        || CALLS.iter().any(|name| is_called(text, name))
}

/// Python can call the same function of `os` by another name. Alone the word
/// is one for texts.
fn takes_from_os(text: &str) -> bool {
    const WORD: &str = "replace";
    let named = |list: &str| list.split(|c| !is_name(c)).any(|name| name == WORD);
    let imported = text.split("from os import").skip(1).any(|rest| {
        let rest = rest.trim_start();
        let list = match rest.strip_prefix('(') {
            Some(list) => list.split(')').next(),
            None => rest.split([';', '\n']).next(),
        };
        list.is_some_and(named)
    });
    let renamed = text.split("os as ").skip(1).any(|rest| {
        let name = rest.split(|c| !is_name(c)).next().unwrap_or_default();
        !name.is_empty() && text.contains(&format!("{name}.{WORD}("))
    });
    imported || renamed || text.contains("getattr(os") && named(text)
}

fn is_called(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        !before.is_some_and(is_name) && text[at + name.len()..].trim_start().starts_with('(')
    })
}

/// A path replaces another file with one value. A text needs two for it.
fn replaces_a_file(text: &str) -> bool {
    text.split(".replace(").skip(1).any(|rest| {
        let (mut depth, mut quote) = (0usize, None);
        for c in rest.chars() {
            match (quote, c) {
                (Some(open), c) if c == open => quote = None,
                (Some(_), _) => (),
                (None, '\'' | '"') => quote = Some(c),
                (None, '(' | '[' | '{') => depth += 1,
                (None, ')') if depth == 0 => return !rest.trim_start().starts_with(')'),
                (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
                (None, ',') if depth == 0 => return false,
                _ => (),
            }
        }
        false
    })
}
