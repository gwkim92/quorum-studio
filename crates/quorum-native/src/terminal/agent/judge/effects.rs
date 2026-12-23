//! What a program does, apart from the files that it names: steps that nobody
//! can undo, and steps that others see.
use super::super::refusal::Rule;
use super::{Care, Judged};

/// Settings on the command line of Git that change only its output or the
/// author. Others can start a program or send data elsewhere.
const HARMLESS_SETTINGS: &[&str] = &[
    "advice.",
    "color.",
    "commit.gpgsign=",
    "core.quotepath=",
    "init.defaultbranch=",
    "user.email=",
    "user.name=",
];
/// What the keychain tool of macOS does without showing or changing a login.
const KEYCHAIN_LOOKS: &[&str] = &[
    "cms",
    "default-keychain",
    "error",
    "find-identity",
    "help",
    "list-keychains",
    "show-keychain-info",
    "verify-cert",
];
/// Actions of the GitHub tool that change nothing on GitHub.
const GITHUB_READS: &[&str] = &[
    "checkout", "checks", "clone", "diff", "download", "list", "status", "view", "watch",
];

pub(super) fn of(name: &str, args: &[&str]) -> Judged {
    let has = |word: &str| args.contains(&word);
    let refused = match name {
        "sudo" | "doas" | "su" => Rule::Root.on(name),
        "diskutil" | "fdisk" | "halt" | "poweroff" | "reboot" | "shutdown" => {
            Rule::Machine.on(name)
        }
        _ if name.starts_with("mkfs") => Rule::Machine.on(name),
        "dd" if args.iter().any(|arg| arg.starts_with("if=")) => Rule::Machine.on(name),
        "chmod" if has("777") || has("0777") => Rule::OpenToAll.on("chmod 777"),
        "security" => match args.iter().find(|arg| !arg.starts_with('-')) {
            Some(action) if !KEYCHAIN_LOOKS.contains(action) => {
                Rule::Login.on(&format!("security {action}"))
            }
            _ => return Ok(Care::Usual),
        },
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "poetry" | "uv"
            if has("publish") && !has("run") && !has("--dry-run") =>
        {
            Rule::Publish.on(&format!("{name} publish"))
        }
        "rm" => return remove(args),
        "git" => return git(args),
        "gh" => return github(args),
        _ => return Ok(Care::Usual),
    };
    Err(refused)
}

/// `rm -r` on the whole working folder or on anything outside of it.
fn remove(args: &[&str]) -> Judged {
    let recursive =
        args.contains(&"--recursive") || args.iter().any(|arg| letters(arg).contains(['r', 'R']));
    let outside = |arg: &&&str| {
        let folder = arg.trim_end_matches(['/', '*']);
        matches!(folder, "" | "." | "$PWD" | "${PWD}")
            || ["/", "~", "$HOME", "${HOME}"]
                .iter()
                .any(|start| arg.starts_with(start))
            || arg.split('/').any(|part| part == "..")
    };
    match args.iter().find(outside) {
        Some(target) if recursive => Err(Rule::DeletesOutside.on(&format!("rm -r {target}"))),
        _ => Ok(Care::Usual),
    }
}

/// The letters of a word such as `-an`.
fn letters(arg: &str) -> &str {
    arg.strip_prefix('-')
        .filter(|letters| !letters.starts_with('-'))
        .unwrap_or_default()
}

fn git(args: &[&str]) -> Judged {
    let mut care = Care::Usual;
    let mut rest = args;
    while let Some((option, after)) = rest.split_first().filter(|(arg, _)| arg.starts_with('-')) {
        let setting = after.first().copied().unwrap_or_default();
        if *option == "-c" && !is_harmless(setting)
            || option.starts_with("--config-env")
            || option.starts_with("--exec-path=")
        {
            care = Care::Ask;
        }
        let valued = matches!(
            *option,
            "-C" | "-c" | "--config-env" | "--git-dir" | "--namespace" | "--work-tree"
        );
        rest = if valued {
            after.get(1..).unwrap_or_default()
        } else {
            after
        };
    }
    let Some((action, args)) = rest.split_first() else {
        return Ok(care);
    };
    Ok(care.max(git_action(action, args)?))
}

fn is_harmless(setting: &str) -> bool {
    let setting = setting.to_ascii_lowercase();
    setting == "core.pager=cat"
        || HARMLESS_SETTINGS
            .iter()
            .any(|start| setting.starts_with(start))
}

fn git_action(action: &str, args: &[&str]) -> Judged {
    let has = |word: &str| args.contains(&word);
    let letter = |letter: char| args.iter().any(|arg| own_letters(arg).contains(letter));
    let shown = |word: &str| format!("git {action} {word}");
    if has("--no-verify") || action == "commit" && letter('n') {
        return Err(Rule::SkipsChecks.on(&shown("--no-verify")));
    }
    let refused = match action {
        "push" => match args.iter().find(|arg| overwrites(arg)) {
            Some(arg) => Rule::ForcedPush.on(&shown(arg)),
            None => return Ok(Care::Ask),
        },
        "reset" => match ["--hard", "--merge", "--keep"]
            .into_iter()
            .find(|arg| has(arg))
        {
            Some(arg) => Rule::LosesWork.on(&shown(arg)),
            None => return Ok(Care::Ask),
        },
        "clean" if !has("--dry-run") && !letter('n') => Rule::LosesWork.on("git clean"),
        "credential" => Rule::Login.on("git credential"),
        "config" => return Ok(Care::Ask),
        "grep" => return Ok(Care::Usual),
        // A variable can stand for every action.
        _ if has("--force") || letter('f') || action.starts_with('$') => return Ok(Care::Ask),
        _ => return Ok(Care::Usual),
    };
    Err(refused)
}

fn overwrites(arg: &str) -> bool {
    arg.starts_with("--force")
        || arg.starts_with('+')
        || arg == "--mirror"
        || own_letters(arg).contains('f')
}

/// The options in a word such as `-am`, up to one that takes the rest of the
/// word as its value.
fn own_letters(arg: &str) -> &str {
    let letters = letters(arg);
    let end = letters.find(['m', 'F', 'C', 'c', 't', 'o']);
    &letters[..end.unwrap_or(letters.len())]
}

fn github(args: &[&str]) -> Judged {
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let has = |first: &str, second: &str| words.windows(2).any(|pair| pair == [first, second]);
    let shows_token = args.contains(&"--show-token") || args.contains(&"-t");
    let refused = match words[..] {
        ["auth", "status", ..] if !shows_token => return Ok(Care::Usual),
        ["auth", ..] => Rule::GitHubLogin.on("gh auth"),
        ["workflow", "list" | "view", ..] => return Ok(Care::Usual),
        ["workflow", ..] => Rule::GitHubWrite.on("gh workflow"),
        _ if has("pr", "create") => Rule::GitHubWrite.on("gh pr create"),
        _ if has("run", "rerun") => Rule::GitHubWrite.on("gh run rerun"),
        ["api", ..] if !sends(args) => return Ok(Care::Usual),
        [] | ["help" | "search" | "status" | "version", ..] => return Ok(Care::Usual),
        [_, action, ..] if GITHUB_READS.contains(&action) => return Ok(Care::Usual),
        _ => return Ok(Care::Ask),
    };
    Err(refused)
}

/// Whether a call of the GitHub interface does more than fetch something.
fn sends(args: &[&str]) -> bool {
    let sending = [
        "--field",
        "--input",
        "--method",
        "--raw-field",
        "-F",
        "-X",
        "-f",
    ];
    args.iter()
        .any(|arg| sending.iter().any(|option| arg.starts_with(option)))
}
