//! What a program does, apart from the files that it names: steps that nobody
//! can undo, and steps that others see.
use super::super::refusal::Rule;
use super::{Care, Judged, git, roles};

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
        // From here on a known program has a name that nobody knows.
        "alias" if args.iter().any(|arg| arg.contains('=')) => return Ok(Care::Ask),
        "cp" | "install" | "ln" | "mv" if args.iter().any(|arg| is_a_program(arg)) => {
            return Ok(Care::Ask);
        }
        "open" if starts_an_app(args) => return Ok(Care::Ask),
        // They load the settings file of a project for another program.
        "dotenv" | "dotenv-cli" | "dotenvx" => return Ok(Care::Ask),
        _ if has("dotenv") && has("-m") => return Ok(Care::Ask),
        // Patterns can match hidden files from here on.
        _ if args.iter().any(|arg| {
            let arg = arg.to_ascii_lowercase().replace('_', "");
            matches!(arg.as_str(), "dotglob" | "globdots")
        }) =>
        {
            return Ok(Care::Ask);
        }
        "rm" => return remove(args),
        "find" if has("-delete") => return delete_found(args),
        "git" => return git::effects(args),
        "gh" => return github(args),
        _ => return Ok(Care::Usual),
    };
    Err(refused)
}

/// `/usr/bin/git`
fn is_a_program(path: &str) -> bool {
    path.starts_with('/') && roles::is_guarded(&super::name(path))
}

/// `open` shows a file or an address, or it starts another program.
fn starts_an_app(args: &[&str]) -> bool {
    let programs = [
        ".app",
        ".command",
        ".scpt",
        ".sh",
        ".terminal",
        ".tool",
        ".workflow",
    ];
    args.iter().any(|arg| {
        let arg = arg.trim_end_matches('/');
        matches!(arg, "-a" | "-b") || programs.iter().any(|ending| arg.ends_with(ending))
    })
}

/// `rm -r` on the whole working folder or on anything outside of it.
fn remove(args: &[&str]) -> Judged {
    let recursive = args.iter().any(|arg| {
        arg.len() > 3 && "--recursive".starts_with(arg)
            || !arg.starts_with("--") && arg.starts_with('-') && arg.contains(['r', 'R'])
    });
    match args.iter().find(|arg| is_outside(arg)) {
        Some(target) if recursive => Err(Rule::DeletesOutside.on(&format!("rm -r {target}"))),
        _ => Ok(Care::Usual),
    }
}

/// `find` deletes every file in its folders, unless a test chooses some.
fn delete_found(args: &[&str]) -> Judged {
    let tests = [
        "-empty", "-iname", "-ipath", "-mmin", "-mtime", "-name", "-path", "-regex", "-size",
    ];
    let mut folders = args.iter().take_while(|arg| !arg.starts_with('-'));
    match folders.find(|folder| is_outside(folder)) {
        Some(folder) if !args.iter().any(|arg| tests.contains(arg)) => {
            Err(Rule::DeletesOutside.on(&format!("find {folder} -delete")))
        }
        _ => Ok(Care::Usual),
    }
}

/// Whether a path is the working folder itself or lies outside of it.
fn is_outside(path: &str) -> bool {
    let folder = path.trim_end_matches(['/', '*']);
    matches!(folder, "" | "." | "./.")
        || path.starts_with(['/', '~'])
        || path.split('/').any(|part| part == "..")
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
