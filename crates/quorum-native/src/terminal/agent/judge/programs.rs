//! The program of a command and the commands that it starts in turn.
use super::super::refusal::{Refusal, Rule};
use super::words::{self, Use};
use super::{Care, Judged, effects, script};
use crate::terminal::gh_guard::{Segment, Word, is_shell_ident, tokenize};

const SHELLS: &[&str] = &["bash", "dash", "fish", "ksh", "sh", "zsh"];
const INTERPRETERS: &[&str] = &["node", "perl", "php", "python", "python3", "ruby"];
/// Words that only stand before a command, and their options with a value.
const STARTERS: &[(&str, &[&str])] = &[
    ("!", &[]),
    ("{", &[]),
    ("builtin", &[]),
    ("bunx", &[]),
    ("caffeinate", &["-t", "-w"]),
    ("command", &[]),
    ("do", &[]),
    ("elif", &[]),
    ("else", &[]),
    ("env", &["--chdir", "--unset", "-C", "-P", "-u"]),
    ("exec", &["-a"]),
    ("gtimeout", &["--kill-after", "--signal", "-k", "-s"]),
    ("if", &[]),
    ("nice", &["-n"]),
    ("nohup", &[]),
    ("npx", &["--package", "-p"]),
    ("pnpx", &[]),
    ("stdbuf", &["-e", "-i", "-o"]),
    ("then", &[]),
    ("time", &["-f", "-o"]),
    ("timeout", &["--kill-after", "--signal", "-k", "-s"]),
    ("until", &[]),
    ("watch", &["--interval", "-n"]),
    ("while", &[]),
    (
        "xargs",
        &[
            "-E", "-I", "-J", "-L", "-P", "-R", "-S", "-a", "-d", "-n", "-s",
        ],
    ),
];
/// Programs that read or change text and open no connection. A port in their
/// words is only text.
const TEXT_TOOLS: &[&str] = &[
    "[", "[[", "ag", "awk", "base64", "bat", "cat", "cp", "cut", "diff", "echo", "egrep", "fgrep",
    "find", "git", "grep", "head", "jq", "less", "ls", "mkdir", "more", "mv", "od", "printf", "rg",
    "rm", "sed", "sort", "stat", "strings", "tail", "tee", "test", "touch", "tr", "uniq", "wc",
    "xxd", "yq",
];
/// Options of `find` that only choose files and print their names.
const FIND_TESTS: &[&str] = &[
    "-H",
    "-L",
    "-P",
    "-a",
    "-and",
    "-depth",
    "-empty",
    "-iname",
    "-ipath",
    "-maxdepth",
    "-mindepth",
    "-mtime",
    "-name",
    "-newer",
    "-not",
    "-o",
    "-or",
    "-path",
    "-print",
    "-print0",
    "-prune",
    "-regex",
    "-size",
    "-type",
];

pub(super) fn command(words: &[Word], depth: usize) -> Judged {
    for word in words.iter().filter(|word| assigns(word)) {
        let value = word.unquoted.split_once('=').map_or("", |(_, value)| value);
        words::file(value, Use::Any)?;
    }
    let Some((head, rest)) = program(words) else {
        return Ok(Care::Usual);
    };
    // `env -S` and `npx -c` take a whole text.
    if head.unquoted.contains(char::is_whitespace) {
        return script(&head.unquoted, depth + 1);
    }
    let name = name(head);
    let args: Vec<&str> = rest.iter().map(|word| word.unquoted.as_str()).collect();
    words::file(&head.unquoted, Use::Any)?;
    check_words(&name, &args)?;
    let started = match name.as_str() {
        "eval" => script(&args.join(" "), depth + 1)?,
        "find" => started_by_find(rest, depth)?,
        "npm" | "pnpm" | "yarn" | "bun" => match after_exec(rest) {
            Some(words) => command(words, depth + 1)?,
            None => Care::Usual,
        },
        _ if SHELLS.contains(&name.as_str()) => match input(rest) {
            Input::Text(text) => script(text, depth + 1)?,
            Input::File => Care::Usual,
            Input::Pipe => Care::Ask,
        },
        _ => Care::Usual,
    };
    Ok(started.max(effects::of(&name, &args)?))
}

fn check_words(name: &str, args: &[&str]) -> std::result::Result<(), Refusal> {
    let text_tool = TEXT_TOOLS.contains(&name);
    let used = match text_tool {
        true if shows_names(name, args) => Use::Names,
        true => Use::Text,
        false => Use::Any,
    };
    for word in words::files(name, args) {
        words::file(word, used)?;
    }
    if text_tool {
        return Ok(());
    }
    for word in args {
        words::port(word)?;
        if matches!(*word, "local-token" | "connect-code") {
            return Err(Rule::QuorumData.on(word));
        }
    }
    Ok(())
}

/// Whether the program only works with the names of files.
fn shows_names(name: &str, args: &[&str]) -> bool {
    let has = |word: &str| args.contains(&word);
    match name {
        "ls" | "mkdir" | "stat" | "test" | "touch" | "[" | "[[" => true,
        "find" => args
            .iter()
            .all(|arg| !arg.starts_with('-') || FIND_TESTS.contains(arg)),
        "git" => {
            has("check-ignore") || has("ls-files") || has("status") || has("rm") && has("--cached")
        }
        _ => false,
    }
}

fn assigns(word: &Word) -> bool {
    let name = word.unquoted.split_once('=').map(|(name, _)| name);
    name.is_some_and(is_shell_ident)
}

fn name(head: &Word) -> String {
    let path = head.unquoted.to_ascii_lowercase();
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

/// The word that names a program and the words behind it, without what only
/// stands before a command.
fn program(mut words: &[Word]) -> Option<(&Word, &[Word])> {
    loop {
        let start = words.iter().position(|word| !assigns(word))?;
        let (head, rest) = words[start..].split_first()?;
        let name = name(head);
        let Some((_, valued)) = STARTERS.iter().find(|(starter, _)| *starter == name) else {
            return Some((head, rest));
        };
        words = after_options(rest, valued);
    }
}

fn after_options<'a>(mut words: &'a [Word], valued: &[&str]) -> &'a [Word] {
    while let Some((word, rest)) = words.split_first() {
        let text = word.unquoted.as_str();
        // `timeout 5m`
        let number = text.trim_end_matches(['s', 'm', 'h', 'd']);
        words = if valued.contains(&text) {
            rest.get(1..).unwrap_or_default()
        } else if text.starts_with('-') || number.parse::<f64>().is_ok() {
            rest
        } else {
            break;
        };
    }
    words
}

/// The command behind `npm exec`, `pnpm dlx` or `bun x`.
fn after_exec(words: &[Word]) -> Option<&[Word]> {
    let action = words
        .iter()
        .position(|word| !word.unquoted.starts_with('-'))?;
    matches!(words[action].unquoted.as_str(), "exec" | "dlx" | "x")
        .then(|| after_options(&words[action + 1..], &["--package", "-p"]))
}

/// The commands that `find` starts for each file.
fn started_by_find(mut words: &[Word], depth: usize) -> Judged {
    let is = |word: &Word, names: &[&str]| names.contains(&word.unquoted.as_str());
    let mut care = Care::Usual;
    while let Some(at) = words
        .iter()
        .position(|word| is(word, &["-exec", "-execdir", "-ok", "-okdir"]))
    {
        words = &words[at + 1..];
        let end = words.iter().position(|word| is(word, &[";", "+"]));
        let (inner, rest) = words.split_at(end.unwrap_or(words.len()));
        care = care.max(command(inner, depth + 1)?);
        words = rest;
    }
    Ok(care)
}

/// Where a shell gets its commands from.
enum Input<'a> {
    Text(&'a str),
    File,
    Pipe,
}

fn input(words: &[Word]) -> Input<'_> {
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let Some(flags) = word.unquoted.strip_prefix(['-', '+']) else {
            return Input::File;
        };
        if flags.starts_with('-') {
            continue;
        }
        if flags.contains('c') {
            return words
                .next()
                .map_or(Input::Pipe, |text| Input::Text(&text.unquoted));
        }
        if flags.contains('s') {
            return Input::Pipe;
        }
        // `-o pipefail`
        if flags.ends_with('o') {
            words.next();
        }
    }
    Input::Pipe
}

/// The program that runs what was just loaded, as in `curl … | sh`,
/// `sh <(curl …)` and `sh -c "$(curl …)"`.
pub(super) fn run_a_download(commands: &[Segment]) -> Option<String> {
    let loads = |command: &Segment| {
        let program = program(&command.words).map(|(head, _)| name(head));
        matches!(program.as_deref(), Some("curl" | "wget"))
    };
    let loaded = commands.iter().any(loads);
    commands.iter().find_map(|command| {
        let (head, args) = program(&command.words)?;
        let name = name(head);
        let shell = SHELLS.contains(&name.as_str());
        let from_pipe = shell && matches!(input(args), Input::Pipe)
            || INTERPRETERS.contains(&name.as_str()) && args.iter().all(|arg| arg.unquoted == "-");
        let mut inner = args.iter().flat_map(|word| &word.substitutions);
        let built = (shell || matches!(name.as_str(), "eval" | "source" | "."))
            && inner.any(|text| tokenize(text).is_ok_and(|inner| inner.iter().any(loads)));
        (built || loaded && from_pipe).then_some(name)
    })
}
