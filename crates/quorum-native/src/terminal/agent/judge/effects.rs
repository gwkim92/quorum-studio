//! What a program does, apart from the files that it names: steps that nobody
//! can undo, and steps that others see.
use super::super::refusal::{Refusal, Rule};
use super::places::{self, Use};
use super::{Care, Judged, deletes, environment, git, others, output, reserved, roles};

/// Programs for the settings, services and users of the whole computer, and
/// the beginnings of the actions with which they only tell something.
const MACHINE: &[(&str, &[&str])] = &[
    ("chgrp", &[]),
    ("chown", &[]),
    ("crontab", &["-l"]),
    ("csrutil", &["status"]),
    ("defaults", &["domains", "find", "read"]),
    ("dscl", &["-list", "-read", "-search"]),
    ("hdiutil", &["imageinfo", "info"]),
    (
        "launchctl",
        &["blame", "getenv", "list", "print", "version"],
    ),
    ("networksetup", &["-get", "-list"]),
    ("nvram", &["-p"]),
    ("passwd", &[]),
    ("pmset", &["-g"]),
    ("softwareupdate", &["--history", "--list", "-l"]),
    ("spctl", &["--assess", "--status", "-a"]),
    ("systemctl", &["cat", "is-", "list-", "show", "status"]),
    ("systemsetup", &["-get", "-list"]),
    (
        "tmutil",
        &["destinationinfo", "latestbackup", "list", "status"],
    ),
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
/// Programs for which a number is a port, also without a colon.
const TAKE_PORTS: &[&str] = &[
    "fuser",
    "kill-port",
    "nc",
    "ncat",
    "netcat",
    "socat",
    "telnet",
];

const STEPS_OF_GIT: &[&str] = &["clean", "config", "credential", "push", "reset"];

/// `folder` is the one to which the text has changed before.
pub(super) fn of(name: &str, args: &[&str], folder: &str) -> Judged {
    // `python3 -m twine upload`
    let module = args.iter().position(|arg| *arg == "-m");
    let module = module.filter(|_| roles::is_python(name));
    if let Some([module, rest @ ..]) = module.map(|at| &args[at + 1..]) {
        return of(module, rest, folder);
    }
    if let Some(refused) = refused(name, args) {
        return Err(refused);
    }
    if is_a_question(name, args) {
        return Ok(Care::Ask);
    }
    if name == "git" {
        return git::effects(args);
    }
    // `git-push` in the folder of Git's own programs
    let action = name.strip_prefix("git-");
    if let Some(action) = action.filter(|action| STEPS_OF_GIT.contains(action)) {
        return git::effects(&[&[action], args].concat());
    }
    let judged = deletes::of(name, args, folder).or_else(|| others::of(name, args));
    judged.unwrap_or(Ok(Care::Usual))
}

fn refused(name: &str, args: &[&str]) -> Option<Refusal> {
    let first = args.iter().find(|arg| !arg.starts_with('-'));
    let machine = matches!(
        name,
        "diskutil" | "fdisk" | "halt" | "poweroff" | "reboot" | "shutdown"
    );
    match name {
        "sudo" | "doas" | "su" => Some(Rule::Root.on(name)),
        "dd" if args.iter().any(|arg| arg.starts_with("if=")) => Some(Rule::Machine.on(name)),
        _ if machine || name.starts_with("mkfs") => Some(Rule::Machine.on(name)),
        "chmod" => {
            let mode = first.filter(|mode| opens_to_all(mode))?;
            Some(Rule::OpenToAll.on(&format!("chmod {mode}")))
        }
        "security" => {
            let action = first.filter(|action| !KEYCHAIN_LOOKS.contains(action))?;
            Some(Rule::Login.on(&format!("security {action}")))
        }
        _ if TAKE_PORTS.contains(&name) => {
            let own = |arg: &&&str| {
                let mut numbers = arg.split(|c: char| !c.is_ascii_digit());
                numbers.any(|number| number.parse().is_ok_and(reserved))
            };
            args.iter().find(own).map(|arg| Rule::QuorumPort.on(arg))
        }
        _ => None,
    }
}

/// Whether the user decides about this program each time.
fn is_a_question(name: &str, args: &[&str]) -> bool {
    match name {
        // From here on a known program has a name that nobody knows.
        "alias" => args.iter().any(|arg| arg.contains('=')),
        "cp" | "install" | "ln" | "mv" => args.iter().any(|arg| is_a_program(arg)),
        "open" => starts_an_app(args),
        // They load the settings file of a project for another program.
        "dotenv" | "dotenv-cli" | "dotenvx" => true,
        // They would stop this host with the others.
        "killall" | "pgrep" | "pkill" => {
            let mut args = args.iter().map(|arg| arg.to_ascii_lowercase());
            args.any(|arg| arg.contains("quorum"))
        }
        "xattr" => args.iter().any(|arg| arg.contains("quarantine")),
        // `less +!x` starts a program.
        "less" | "more" => args
            .iter()
            .any(|arg| arg.starts_with('+') && arg.contains(['!', '|'])),
        "printenv" => environment::printed(args),
        "docker" | "podman" => mounts_a_home(args),
        "fd" => {
            let mut args = args.iter();
            output::builds(name, args.as_slice())
                && args.any(|arg| matches!(*arg, "-X" | "-x") || arg.starts_with("--exec"))
        }
        // It makes a variable of every file.
        "zmodload" => args.iter().any(|arg| arg.ends_with("mapfile")),
        _ if changes_the_machine(name, args) => true,
        // Patterns can match hidden files from here on.
        _ => args.iter().any(|arg| {
            let arg = arg.to_ascii_lowercase().replace('_', "");
            matches!(arg.as_str(), "dotglob" | "globdots")
        }),
    }
}

/// Whether a container gets a whole home folder, or the whole disk.
fn mounts_a_home(args: &[&str]) -> bool {
    let holds = |path: &str| places::holds_closed_places(path, Use::Content);
    let short = |value: &str| value.split_once(':').is_some_and(|(path, _)| holds(path));
    let mut pairs = args.iter().zip(args.iter().skip(1).chain(&[""]));
    pairs.any(|(option, next)| match option.split_once('=') {
        Some(("-v" | "--volume", value)) => short(value),
        None if matches!(*option, "-v" | "--volume") => short(next),
        _ => option.split(',').any(|part| {
            let path = part.trim_start_matches("--mount=");
            let path = path.strip_prefix("source=").or(path.strip_prefix("src="));
            path.is_some_and(holds)
        }),
    })
}

fn changes_the_machine(name: &str, args: &[&str]) -> bool {
    let Some((_, looks)) = MACHINE.iter().find(|(program, _)| *program == name) else {
        return false;
    };
    // `systemctl --user status` and `dscl . -read`
    let mut words = args.iter().filter(|arg| !matches!(**arg, "--user" | "."));
    let action = words.next().copied().unwrap_or_default();
    !looks.iter().any(|look| action.starts_with(look))
}

/// Whether this mode of `chmod` lets everybody change a file.
fn opens_to_all(mode: &str) -> bool {
    if mode.len() > 2 && mode.chars().all(|c| c.is_digit(8)) {
        return mode.ends_with(['2', '3', '6', '7']);
    }
    // `a+rwx` and `u=rw,go=rw`
    let gives = |part: &str| {
        let (who, what) = part.split_once(['+', '=']).unwrap_or_default();
        who.contains(['a', 'o']) && what.contains('w')
    };
    mode.split(',').any(gives)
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
