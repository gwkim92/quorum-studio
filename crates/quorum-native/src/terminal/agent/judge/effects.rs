//! What a program does, apart from the files that it names: steps that nobody
//! can undo, and steps that others see.
use super::super::refusal::{Refusal, Rule};
use super::{Care, Judged, deletes, git, others, reserved, roles};

/// Programs for the settings, services and users of the whole computer.
const MACHINE: &[&str] = &[
    "chgrp",
    "chown",
    "crontab",
    "csrutil",
    "defaults",
    "dscl",
    "hdiutil",
    "launchctl",
    "networksetup",
    "nvram",
    "passwd",
    "pmset",
    "softwareupdate",
    "spctl",
    "systemctl",
    "systemsetup",
    "tmutil",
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
        "killall" | "pgrep" | "pkill" => args.iter().any(|arg| arg.contains("quorum")),
        "xattr" => args.iter().any(|arg| arg.contains("quarantine")),
        _ if MACHINE.contains(&name) => true,
        // Patterns can match hidden files from here on.
        _ => args.iter().any(|arg| {
            let arg = arg.to_ascii_lowercase().replace('_', "");
            matches!(arg.as_str(), "dotglob" | "globdots")
        }),
    }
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
