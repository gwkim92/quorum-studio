//! Git: which option takes a text depends on the action, and some options
//! start a program.
use super::super::refusal::Rule;
use super::roles::Role::{
    self, Choice, Command, File, ForEach, Joined, Name, Other, Script, Setting, Text,
};
use super::roles::{Options, Program, SEARCH, SEARCH_LETTERS, Taken};
use super::shell::UNKNOWN;
use super::{Care, Judged};

/// Options in front of the action.
const OWN: Options = &[
    ("-C", &[Other]),
    ("-c", &[Setting]),
    ("--config-env", &[Setting]),
    ("--exec-path", &[Other]),
    ("--git-dir", &[Other]),
    ("--namespace", &[Text]),
    ("--work-tree", &[Other]),
];
const OWN_FLAGS: &str = "-p -P -h -v --paginate --no-pager --bare --version --help \
    --no-replace-objects --literal-pathspecs --no-optional-locks";
const MESSAGE: Options = &[
    ("-m", &[Text]),
    ("--message", &[Text]),
    ("-F", &[File]),
    ("--file", &[File]),
];
const COMMIT: Options = &[
    ("-C", &[Text]),
    ("-c", &[Text]),
    ("--author", &[Text]),
    ("--date", &[Text]),
    ("--fixup", &[Text]),
    ("--trailer", &[Text]),
];
const HISTORY: Options = &[
    ("-S", &[Text]),
    ("-G", &[Text]),
    ("-n", &[Text]),
    ("--grep", &[Text]),
    ("--author", &[Text]),
    ("--committer", &[Text]),
    ("--since", &[Text]),
    ("--until", &[Text]),
    ("--format", &[Text]),
    ("--pretty", &[Text]),
    ("-O", &[File]),
];
const PAGER: Options = &[("-O", &[ForEach]), ("--open-files-in-pager", &[ForEach])];
const OTHER_SIDE: Options = &[
    ("--upload-pack", &[Script]),
    ("--receive-pack", &[Script]),
    ("--exec", &[Script]),
    ("-u", &[Script]),
];
const STARTS: Options = &[
    ("-x", &[Script]),
    ("--exec", &[Script]),
    ("--extcmd", &[Script]),
    ("--command", &[Script]),
];
const FILTERS: Options = &[
    ("--env-filter", &[Script]),
    ("--tree-filter", &[Script]),
    ("--index-filter", &[Script]),
    ("--msg-filter", &[Script]),
    ("--commit-filter", &[Script]),
    ("--tag-name-filter", &[Script]),
];

/// Settings on the command line that change only the output or the author.
/// Others can start a program or send data elsewhere.
const HARMLESS_SETTINGS: &[&str] = &[
    "advice.",
    "color.",
    "commit.gpgsign=",
    "core.quotepath=",
    "init.defaultbranch=",
    "user.email=",
    "user.name=",
];

/// Actions that stay on this computer or only fetch something. Another word
/// can be the name of a setting or of a program that nobody has looked at.
const ACTIONS: &[&str] = &[
    "add",
    "am",
    "annotate",
    "apply",
    "archive",
    "bisect",
    "blame",
    "branch",
    "bundle",
    "cat-file",
    "check-attr",
    "check-ignore",
    "check-ref-format",
    "checkout",
    "cherry",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "count-objects",
    "describe",
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "fetch",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "hash-object",
    "help",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge",
    "merge-base",
    "merge-tree",
    "mv",
    "name-rev",
    "notes",
    "patch-id",
    "pull",
    "range-diff",
    "rebase",
    "reflog",
    "remote",
    "restore",
    "rev-list",
    "rev-parse",
    "revert",
    "rm",
    "shortlog",
    "show",
    "show-branch",
    "show-ref",
    "sparse-checkout",
    "stage",
    "stash",
    "status",
    "submodule",
    "switch",
    "symbolic-ref",
    "tag",
    "update-index",
    "verify-commit",
    "verify-tag",
    "version",
    "whatchanged",
    "worktree",
];

const LFS_USUAL: &[&str] = &["fetch", "ls-files", "pull", "status", "track", "version"];

/// One role for each word behind `git`.
pub(super) fn roles<'a>(words: &[&'a str]) -> Vec<Taken<'a>> {
    let mut taken = Program::before_a_command(OWN, OWN_FLAGS, false).roles(words);
    let Some(at) = taken.iter().position(|taken| taken.role == Command) else {
        return taken;
    };
    taken.truncate(at + 1);
    taken[at].role = Text;
    let behind = &words[at + 1..];
    taken.extend(action(words[at], behind).roles(behind));
    taken
}

fn action(name: &str, words: &[&str]) -> Program {
    let has = |word: &str| words.contains(&word);
    let new = |options, rest: Role| Program::new(options, rest);
    match name {
        "commit" => new(MESSAGE, Choice).more(COMMIT).letters("aeiopqsvz"),
        "merge" | "notes" | "stash" | "tag" => new(MESSAGE, Choice).letters("aefknopqsuvz"),
        "blame" | "diff" | "log" | "shortlog" | "show" | "whatchanged" => new(HISTORY, Choice),
        "grep" => {
            let search = new(SEARCH, Choice).more(PAGER);
            search.with_pattern().letters(SEARCH_LETTERS)
        }
        "check-ignore" | "ls-files" | "ls-tree" | "status" => new(&[], Name),
        "rm" if has("--cached") => new(&[], Name),
        "archive" | "clone" | "fetch" | "ls-remote" | "pull" => {
            new(OTHER_SIDE, Choice).letters("aflnpqtv")
        }
        "push" => new(OTHER_SIDE_OF_A_PUSH, Choice),
        "difftool" | "maintenance" | "rebase" => new(STARTS, Choice).letters("dfginpqrvy"),
        "filter-branch" => new(FILTERS, Choice),
        "bisect" if words.first() == Some(&"run") => new(&[], Command).first(Text, &[]),
        "submodule" if has("foreach") => new(&[], Joined).first(Text, &[]),
        "config" => new(&[], Setting),
        _ => new(&[], Choice),
    }
}

// `-u` of a push names no program.
const OTHER_SIDE_OF_A_PUSH: Options = &[("--receive-pack", &[Script]), ("--exec", &[Script])];

/// What Git changes, for others or without a way back.
pub(super) fn effects(words: &[&str]) -> Judged {
    let own = Program::before_a_command(OWN, OWN_FLAGS, false).roles(words);
    let at = own.iter().position(|taken| taken.role == Command);
    let settings = own.iter().filter(|taken| taken.role == Setting);
    let mut settings = settings.map(|taken| taken.text);
    let mut own_words = words[..at.unwrap_or(words.len())].iter();
    let care = match settings.any(|setting| !is_harmless(setting))
        || own_words.any(|word| word.starts_with("--exec-path=") || word.starts_with("--work-tree"))
    {
        true => Care::Ask,
        false => Care::Usual,
    };
    match at {
        Some(at) => Ok(care.max(action_effects(words[at], &words[at + 1..])?)),
        None => Ok(care),
    }
}

fn is_harmless(setting: &str) -> bool {
    let setting = setting.to_ascii_lowercase();
    setting == "core.pager=cat"
        || HARMLESS_SETTINGS
            .iter()
            .any(|start| setting.starts_with(start))
}

fn action_effects(action: &str, words: &[&str]) -> Judged {
    let has = |option: &str| words.iter().any(|word| is_short_for(word, option));
    let letter = |letter: char| words.iter().any(|word| own_letters(word).contains(letter));
    let shown = |word: &str| format!("git {action} {word}");
    if has("--no-verify") || action == "commit" && letter('n') {
        return Err(Rule::SkipsChecks.on(&shown("--no-verify")));
    }
    let refused = match action {
        "push" => match words.iter().find(|word| overwrites(word)) {
            Some(word) => Rule::ForcedPush.on(&shown(word)),
            None => return Ok(Care::Ask),
        },
        "reset" => match ["--hard", "--merge", "--keep"]
            .into_iter()
            .find(|option| has(option))
        {
            Some(option) => Rule::LosesWork.on(&shown(option)),
            None if only_takes_back(words) => return Ok(Care::Usual),
            None => return Ok(Care::Ask),
        },
        "clean" if !words.contains(&"--dry-run") && !letter('n') => Rule::LosesWork.on("git clean"),
        "credential" => Rule::Login.on("git credential"),
        "config" if only_reads_a_setting(words) => return Ok(Care::Usual),
        "config" => return Ok(Care::Ask),
        "grep" => return Ok(Care::Usual),
        "lfs" if words.first().is_some_and(|word| LFS_USUAL.contains(word)) => {
            return Ok(Care::Usual);
        }
        // A number instead of a path can name every version of every file.
        "cat-file" if !words.iter().any(|word| word.contains(':')) => {
            let shows = words.iter().any(|word| word.starts_with("--batch"));
            return Ok(match shows || letter('p') || words.contains(&"blob") {
                true => Care::Ask,
                false => Care::Usual,
            });
        }
        // `ext::` stands for a program.
        _ if !ACTIONS.contains(&action)
            || has("--force")
            || letter('f')
            || has("--ext-diff")
            || words.iter().any(|word| word.contains("ext::"))
            || throws_away(action, words) =>
        {
            return Ok(Care::Ask);
        }
        _ => return Ok(Care::Usual),
    };
    Err(refused)
}

/// Whether `git config` shows one value that is no login, or only the names of
/// the settings. A name alone reads, a name with a value writes.
fn only_reads_a_setting(words: &[&str]) -> bool {
    const PLACES: &[&str] = &[
        "--global",
        "--local",
        "--show-origin",
        "--show-scope",
        "--system",
    ];
    const READ: &[&str] = &["--get", "--get-all", "get"];
    // The rest can hold a login, name a program or lead to another file.
    const SHOWN: &[&str] = &[
        "branch.", "core.", "init.", "pull.", "push.", "remote.", "user.",
    ];
    let words: Vec<_> = words.iter().filter(|word| !PLACES.contains(word)).collect();
    let key = match words[..] {
        [list, names] | [names, list] if *names == "--name-only" => {
            return matches!(*list, "--list" | "-l" | "list");
        }
        [key] => key,
        [read, key] if READ.contains(read) => key,
        _ => return false,
    };
    let key = key.to_ascii_lowercase();
    SHOWN.iter().any(|start| key.starts_with(start)) && !key.contains(UNKNOWN)
}

/// Whether `git reset` stays at the commit, so that it only takes back what
/// `git add` has done.
fn only_takes_back(words: &[&str]) -> bool {
    let words = words.split(|word| *word == "--").next();
    let mut names = words
        .into_iter()
        .flatten()
        .filter(|word| !word.starts_with('-'));
    names.next().is_none_or(|name| *name == "HEAD")
}

/// Whether an action drops work or names that nobody finds again easily, or
/// changes where the project is sent.
fn throws_away(action: &str, words: &[&str]) -> bool {
    let has = |option: &str| words.iter().any(|word| is_short_for(word, option));
    let letters = |letters: &[char]| words.iter().any(|word| own_letters(word).contains(letters));
    let first = words.iter().find(|word| !word.starts_with('-'));
    let first = first.copied().unwrap_or_default();
    let everything = words
        .iter()
        .any(|word| matches!(word.trim_end_matches('/'), "." | "*" | ":" | ":(top)"));
    match action {
        "branch" => letters(&['D', 'M', 'C']),
        "checkout" => everything,
        "gc" => words.iter().any(|word| word.starts_with("--prune")),
        "reflog" => matches!(first, "delete" | "drop" | "expire"),
        "remote" => !matches!(first, "" | "get-url" | "show" | "update"),
        // Without the files it only takes back what `git add` has done.
        "restore" => {
            let only_added = has("--staged") || letters(&['S']);
            everything && (!only_added || has("--worktree") || letters(&['W']))
        }
        "stash" => matches!(first, "clear" | "drop"),
        "switch" => has("--discard-changes"),
        "tag" => has("--delete") || letters(&['d']),
        _ => false,
    }
}

/// Whether Git takes this word for a long option. It accepts every beginning
/// that stands for one option only.
fn is_short_for(word: &str, option: &str) -> bool {
    word == option || word.len() > 4 && option.starts_with(word)
}

fn overwrites(word: &str) -> bool {
    word.starts_with("--force")
        || is_short_for(word, "--force")
        || is_short_for(word, "--mirror")
        || word.starts_with('+')
        || own_letters(word).contains('f')
}

/// The options in a word such as `-am`, up to one that takes the rest of the
/// word as its value.
fn own_letters(word: &str) -> &str {
    let letters = word
        .strip_prefix('-')
        .filter(|letters| !letters.starts_with('-') && !letters.contains(' '))
        .unwrap_or_default();
    let end = letters.find(['m', 'F', 'C', 'c', 't', 'o', 'S', 'G']);
    &letters[..end.unwrap_or(letters.len())]
}
