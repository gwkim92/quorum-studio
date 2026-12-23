//! Files, places and ports in the words of a command.
use super::super::refusal::{Refusal, Rule};
use super::super::reserved;
use crate::source::{environment_file, secret};

type Checked = std::result::Result<(), Refusal>;

/// What a program does with the files that it names.
#[derive(Clone, Copy)]
pub(super) enum Use {
    /// It never opens them.
    Names,
    /// It shows, moves or changes their text.
    Text,
    /// It may use a certificate or a key without showing it.
    Any,
}

/// Keys and logins of other programs, wherever the home folder is.
const LOGINS: &[&str] = &[
    ".aws",
    ".azure",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".claude/.credentials.json",
    ".codex/auth.json",
    ".config/gcloud",
    ".config/gh",
    ".config/git/credentials",
    ".docker/config.json",
    ".gem/credentials",
    ".gemini/oauth_creds.json",
    ".git-credentials",
    ".gnupg",
    ".kube",
    ".netrc",
    ".pypirc",
    ".ssh",
    "library/keychains",
    "~/.npmrc",
];
const PRIVATE_KEYS: &[&str] = &["id_dsa", "id_ecdsa", "id_ed25519", "id_rsa", "id_xmss"];
const QUORUM: &[&str] = &[
    "application support/quorum",
    "application%20support/quorum",
    ".local/state/quorum-studio",
    ".quorum-native",
];
/// Settings that code reads by name. They are no files.
const IN_CODE: &[&str] = &["Deno.env", "import.meta.env", "process.env"];
/// How a word begins that names what a program leaves out.
const EXCLUDED: &[&str] = &["!", ":!", ":(exclude", ":^", "--exclude", "--ignore"];
const LEFT_OUT: &[&str] = &["--exclude", "--ignore"];
const GIT_TEXTS: &[&str] = &["--author", "--grep", "--message"];

/// The words of a command that can name a file. What a program prints, looks
/// for, leaves out or stores as a message is only text.
pub(super) fn files<'a>(program: &str, args: &[&'a str]) -> Vec<&'a str> {
    let args = without(args, |arg| LEFT_OUT.contains(&arg));
    match program {
        "echo" | "printf" => Vec::new(),
        "git" => match args.iter().position(|arg| *arg == "grep") {
            Some(at) => without_pattern(&args[at + 1..], "e"),
            None => without(&args, takes_git_text)
                .into_iter()
                .filter(|arg| !is_git_text(arg))
                .collect(),
        },
        "ag" | "egrep" | "fgrep" | "grep" | "rg" | "sed" => without_pattern(&args, "e"),
        "jq" | "yq" => without_pattern(&args, ""),
        _ => args,
    }
}

/// `-m TEXT`, `-am TEXT`, `-S TEXT` and `--grep TEXT`
fn takes_git_text(arg: &str) -> bool {
    let letters = arg.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
    GIT_TEXTS.contains(&arg) || letters.is_some_and(|rest| rest.ends_with(['m', 'S', 'G']))
}

/// `-mTEXT`, `-STEXT` and `--grep=TEXT`
fn is_git_text(arg: &str) -> bool {
    ["-m", "-S", "-G"]
        .iter()
        .chain(GIT_TEXTS)
        .any(|option| arg.starts_with(option))
}

/// The words behind the pattern of a search. `letter` is the option that can
/// give the pattern as well.
fn without_pattern<'a>(args: &[&'a str], letter: &str) -> Vec<&'a str> {
    let short = |arg: &str| {
        let letters = arg.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
        !letter.is_empty() && letters.is_some_and(|rest| rest.contains(letter))
    };
    let long = |arg: &str| arg.starts_with("--regexp") || arg.starts_with("--expression");
    let takes = |arg: &str| {
        matches!(arg, "--regexp" | "--expression") || short(arg) && arg.ends_with(letter)
    };
    let mut rest = without(args, takes);
    if !args.iter().any(|arg| short(arg) || long(arg)) {
        if let Some(at) = rest.iter().position(|arg| !arg.starts_with('-')) {
            rest.remove(at);
        }
    }
    rest
}

/// The words apart from these options and the word behind each of them.
fn without<'a>(args: &[&'a str], takes: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let mut kept = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if takes(arg) {
            args.next();
        } else {
            kept.push(*arg);
        }
    }
    kept
}

/// Refuse a word that names a place with secrets.
pub(super) fn file(word: &str, used: Use) -> Checked {
    if EXCLUDED.iter().any(|start| word.starts_with(start)) {
        return Ok(());
    }
    let lower = word.to_lowercase();
    if QUORUM.iter().any(|place| lower.contains(place)) {
        return Err(Rule::QuorumData.on(word));
    }
    // A small program inside a word names its files in quotes.
    if word.contains(['\'', '"', '`']) {
        let mut quoted = word.split(['\'', '"', '`']).skip(1).step_by(2);
        return quoted.try_for_each(|part| place(part, used));
    }
    let value = match word.strip_prefix("--") {
        Some(option) => option.split_once('=').map_or("", |(_, value)| value),
        None => word,
    };
    // `HEAD:path`, `host:path` and `/path:/path`
    value
        .split(':')
        .try_for_each(|part| place(part.trim_start_matches('@'), used))
}

fn place(path: &str, used: Use) -> Checked {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.contains(char::is_whitespace) || IN_CODE.contains(&name) {
        return Ok(());
    }
    let key = PRIVATE_KEYS.iter().any(|key| name.starts_with(key)) && !name.ends_with(".pub");
    let lower = at_home(path).to_lowercase();
    let parts = format!("/{lower}/");
    let login = LOGINS
        .iter()
        .any(|login| parts.contains(&format!("/{login}/")));
    // Linux shows the settings of every process below its number.
    let process = lower
        .strip_prefix("/proc/")
        .is_some_and(|rest| rest.contains('/'));
    if key || login || process {
        return Err(Rule::Login.on(path));
    }
    // `.env*` and `*.env` also stand for the file itself.
    let pattern = ['*', '?', '[', ']', '{', '}'];
    let mut ends = [name.split(pattern).next(), name.rsplit(pattern).next()]
        .into_iter()
        .flatten();
    let hidden = match used {
        Use::Names => false,
        Use::Text => ends.any(secret),
        Use::Any => ends.any(environment_file),
    };
    if hidden {
        return Err(Rule::Secret.on(path));
    }
    Ok(())
}

/// The path with `~` for the home folder, however it is written.
fn at_home(path: &str) -> String {
    let home = crate::tools::home().ok();
    let home = home.as_deref().and_then(|home| home.to_str());
    ["$HOME", "${HOME}"]
        .into_iter()
        .chain(home)
        .find_map(|home| path.strip_prefix(home))
        .map_or_else(|| path.to_owned(), |rest| format!("~{rest}"))
}

/// Refuse a word that addresses a port of this host.
pub(super) fn port(word: &str) -> Checked {
    let device = ["/dev/tcp/", "/dev/udp/"]
        .iter()
        .find_map(|device| word.strip_prefix(device))
        .and_then(|address| address.split('/').nth(1));
    let taken = word.split(':').skip(1).chain(device).any(|rest| {
        let digits = rest.trim_start();
        let end = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        digits[..end].parse().is_ok_and(reserved)
    });
    if taken {
        return Err(Rule::QuorumPort.on(word));
    }
    Ok(())
}
