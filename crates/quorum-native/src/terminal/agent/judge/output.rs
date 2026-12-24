//! Where the output of a command goes. What is only shown is a text. What
//! another program takes for names or for commands is one of these.
use super::code;
use super::roles;
use super::shell::{self, Command, Kind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Output {
    /// On the screen, in a file, or to a program that treats it as text.
    #[default]
    Shown,
    /// To a program of which nobody knows what it does with it.
    Read,
    /// To a program that takes it for names or for commands.
    Named,
}

/// The output of each command, when `last` takes that of the whole text.
pub(super) fn of_all(commands: &[Command], last: Output) -> Vec<Output> {
    let mut all = vec![last; commands.len()];
    let mut start = 0;
    for (at, command) in commands.iter().enumerate() {
        if has_inner(command, Kind::Reader) {
            all[at] = Output::Named;
        }
        if !command.piped {
            start = at;
            continue;
        }
        // A group hands over what all of its commands write.
        let from = if ends_a_group(&commands[start]) {
            0
        } else {
            start
        };
        let taken = taken_by(command);
        for output in &mut all[from..at] {
            *output = taken.max(*output);
        }
    }
    all
}

fn has_inner(command: &Command, kind: Kind) -> bool {
    let mut inner = command.words.iter().flat_map(|word| &word.inner);
    inner.any(|inner| inner.kind == kind)
}

pub(super) fn ends_a_group(command: &Command) -> bool {
    let word = command
        .words
        .first()
        .map(|word| word.filled(|_| String::new()));
    let word = word.unwrap_or_default().join(" ");
    command.closes || matches!(word.as_str(), "}" | "done" | "esac" | "fi")
}

/// How a program behind a pipe takes what it reads.
fn taken_by(command: &Command) -> Output {
    let unknown = |_: &str| shell::UNKNOWN.to_string();
    let head = command
        .words
        .first()
        .map(|word| word.filled(unknown).concat());
    let name = super::name(&head.unwrap_or_default());
    // `tee >(xargs cat)`
    if roles::takes_names(&name) || has_inner(command, Kind::Reader) {
        return Output::Named;
    }
    match roles::is_text_tool(&name) {
        true => Output::Shown,
        false => Output::Read,
    }
}

/// Whether a text of commands makes new text, as `$(rev <<< vne.)` does.
pub(super) fn is_built(text: &str) -> bool {
    words_of_all(text).iter().any(|words| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let head = words.split_first();
        head.is_some_and(|(head, words)| builds(&super::name(head), words))
    })
}

/// What a command prints, if its words tell it.
pub(super) fn known(text: &str) -> Option<String> {
    let all = words_of_all(text);
    let [words] = all.as_slice() else {
        return None;
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["which", program] | ["command", "-v", program] => {
            (!program.contains(shell::UNKNOWN)).then(|| format!("/{program}"))
        }
        ["pwd", ..] | ["git", "rev-parse", "--show-toplevel"] => Some(".".to_owned()),
        ["mktemp", words @ ..] => {
            let path = words
                .iter()
                .find(|word| word.contains("/") && word.contains("XX"));
            let path = path.filter(|path| !path.starts_with(shell::UNKNOWN));
            let usual = format!("/tmp/tmp.{}", shell::UNKNOWN);
            Some(path.map_or(usual, |path| (*path).to_owned()))
        }
        _ => None,
    }
}

fn words_of_all(text: &str) -> Vec<Vec<String>> {
    let unknown = |_: &str| shell::UNKNOWN.to_string();
    let commands = shell::read(text).unwrap_or_default().commands;
    let words = |command: &Command| {
        let words = command.words.iter().flat_map(|word| word.filled(unknown));
        words.collect()
    };
    commands.iter().map(words).collect()
}

/// Whether the output of a program can repeat a text from its words.
pub(super) fn repeats(name: &str, words: &[&str]) -> bool {
    // `grep -l` and `grep -v` print names, or lines without the pattern.
    let quiet = |word: &&str| {
        let letters = word.strip_prefix('-').unwrap_or_default();
        !letters.starts_with('-') && letters.contains(['l', 'L', 'c', 'q', 'v'])
    };
    match (name, words.first()) {
        ("gh" | "test" | "[" | "[[", _) => false,
        ("ag" | "egrep" | "fgrep" | "grep" | "rg", _) | ("git", Some(&"grep")) => {
            !words.iter().any(quiet)
        }
        ("git", Some(&action)) => !matches!(
            action,
            "commit" | "log" | "merge" | "notes" | "stash" | "tag"
        ),
        _ => true,
    }
}

/// Whether a program makes new text out of what it gets, so that its words
/// and files do not tell which names it writes.
pub(super) fn builds(name: &str, words: &[&str]) -> bool {
    let program = words.iter().find(|word| !word.starts_with('-'));
    let program = program.copied().unwrap_or_default();
    match name {
        "echo" => words.first().is_some_and(|word| word.starts_with('-')),
        "printf" => !matches!(program, "%s\\n" | "%s\\0" | "%s\n"),
        "sed" | "gsed" => code::sed_changes(program),
        "awk" | "gawk" => program.contains(['"', '(']),
        "jq" | "yq" => program.contains('"'),
        "tr" => !words
            .iter()
            .all(|word| word.chars().all(|c| "-ds\\nrt0 \n".contains(c))),
        "basename" => words.len() > 1,
        // They name hidden or ignored files, which a pattern leaves out.
        "du" | "ls" | "tree" => has_letter(words, &['a', 'A']),
        "ag" | "rg" => has_letter(words, &['u', '.']) || names_all(words),
        "fd" => has_letter(words, &['H', 'I', 'u']) || names_all(words),
        "git" => match program {
            "ls-files" => {
                has_letter(words, &['i'])
                    || words.contains(&"--ignored")
                    || (has_letter(words, &['o']) || words.contains(&"--others"))
                        && !words.contains(&"--exclude-standard")
            }
            _ => names_all(words),
        },
        "base64" | "bc" | "column" | "compgen" | "dc" | "fold" | "iconv" | "join" | "od"
        | "openssl" | "paste" | "pr" | "rev" | "xxd" => true,
        _ => roles::language(name).is_some(),
    }
}

/// Whether one of the short options, also in a word such as `-la`, is this one.
fn has_letter(words: &[&str], letters: &[char]) -> bool {
    let mut short = words.iter().filter_map(|word| word.strip_prefix('-'));
    short.any(|word| !word.starts_with('-') && word.contains(letters))
}

fn names_all(words: &[&str]) -> bool {
    let options = ["--hidden", "--ignored", "--no-ignore", "--unrestricted"];
    let mut words = words.iter();
    words.any(|word| options.iter().any(|option| word.starts_with(option)))
}
