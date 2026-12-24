//! Files that a text loads or writes itself, and whether it can run them
//! afterwards. A script that a command line writes and starts does the same as
//! its commands.
use super::deletes;
use super::name;
use super::output::ends_a_group;
use super::places;
use super::programs::{RUN_A_FILE, assigns, has_a_program, unknown};
use super::roles::{self, Role};
use super::shell::{self, Command, UNKNOWN, Word};
use std::collections::HashMap;

/// Programs and words of a shell that start no file of the project. Whatever is
/// missing here could, as a test runner or `make` does.
const START_NOTHING: &[&str] = &[
    "break", "cd", "chmod", "clear", "continue", "curl", "date", "declare", "done", "esac", "exit",
    "export", "false", "fi", "for", "gh", "hash", "kill", "local", "lsof", "popd", "ps", "pushd",
    "pwd", "readonly", "return", "set", "shift", "sleep", "true", "type", "typeset", "uname",
    "unset", "wait", "wget", "which",
];
/// Programs that put what they read into the files that they name.
const FILL_FILES: &[&str] = &["dd", "install", "split", "tee"];
/// Programs whose last word tells where they put a file, unless `-t` does.
const PUT_FILES: &[&str] = &["cp", "install", "ln", "mv"];
/// Programs that change a file in place with `-i`.
const CHANGE_FILES: &[&str] = &["gsed", "perl", "ruby", "sed"];
/// Programs that check a document or put it into another form.
const SHOW_FILES: &[&str] = &[
    "cspell",
    "markdownlint",
    "markdownlint-cli2",
    "pandoc",
    "prettier",
    "vale",
];
/// Ends of files that people read. Nothing runs them unless a command names
/// them.
const FOR_PEOPLE: &[&str] = &[
    ".adoc",
    ".csv",
    ".log",
    ".markdown",
    ".md",
    ".mdx",
    ".rst",
    ".txt",
    "ignore",
];

/// Whether a command could start a file of the project.
pub(super) fn starts_a_file(command: &Command) -> bool {
    innermost(command).is_some_and(|(program, _)| {
        let name = program.as_str();
        // `then` and `xargs` alone start nothing.
        let alone = roles::takes_names(name) && !roles::SHELLS.contains(&name);
        !alone && !roles::is_text_tool(name) && !START_NOTHING.contains(&name)
    }) || files(command).iter().any(|file| file.contains(".husky/"))
        || inner_commands(command).any(|inner| inner.iter().any(starts_a_file))
}

/// The names that something gets which a program copies, moves or links, and
/// the name of the place to which it goes. Only a plain copy makes no link.
pub(super) fn placed(program: &str, args: &[&str]) -> (Vec<String>, Option<String>) {
    let puts = PUT_FILES.contains(&program) || program == "rsync";
    if !puts || copies_files(program, args) {
        return (Vec::new(), None);
    }
    let words = args.iter().filter(|arg| !arg.starts_with('-'));
    let names = words.map(|word| name(word.trim_end_matches('/')));
    let named = |name: &String| !matches!(name.as_str(), "" | "." | "..");
    let mut names: Vec<_> = names.filter(named).collect();
    // The last word of `ln` is the link itself.
    let place = if program == "ln" { None } else { names.pop() };
    (names, place)
}

fn copies_files(program: &str, args: &[&str]) -> bool {
    matches!(program, "cp" | "install") && !args.iter().any(|arg| arg.starts_with('-'))
}

/// Whether a command could make a link of which its words tell nothing, as a
/// program does that unpacks or builds something.
pub(super) fn could_link(command: &Command) -> bool {
    let program = innermost(command).is_some_and(|(program, args)| {
        let name = program.as_str();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let puts = PUT_FILES.contains(&name) && !copies_files(name, &args);
        let reads = roles::is_text_tool(name) && name != "git";
        let nothing = START_NOTHING.contains(&name) && name != "gh";
        puts || !reads && !nothing && !deletes::DELETE.contains(&name)
    });
    program || inner_commands(command).any(|inner| inner.iter().any(could_link))
}

/// Whether the program is the first word, so that no other one gives it names.
pub(super) fn is_alone(command: &Command) -> bool {
    let first = command.words.iter().flat_map(|word| word.filled(unknown));
    let first = first.map(|word| name(&word)).next();
    innermost(command).map(|(name, _)| name) == first
}

fn inner_commands(command: &Command) -> impl Iterator<Item = Vec<Command>> {
    let inner = command.parts().flat_map(|word| &word.inner);
    inner.map(|inner| shell::read(&inner.text).unwrap_or_default().commands)
}

/// The words of a program among which are the files that it changes.
pub(super) fn changed<'a, 'b>(name: &str, args: &'b [&'a str]) -> &'b [&'a str] {
    let into = |arg: &&str| arg.starts_with("-t") || arg.starts_with("--target");
    match name {
        "chmod" | "tee" => args,
        _ if PUT_FILES.contains(&name) && !args.iter().any(into) => {
            &args[args.len().saturating_sub(1)..]
        }
        _ if PUT_FILES.contains(&name) || changes_in_place(name, args) => args,
        _ => &[],
    }
}

fn changes_in_place(name: &str, args: &[&str]) -> bool {
    let in_place = |arg: &&str| arg.starts_with("-i") || arg.starts_with("--in-place");
    CHANGE_FILES.contains(&name) && args.iter().any(in_place)
}

/// The texts that the commands put into files, except for files that are only
/// there to be read.
pub(super) fn into_files(commands: &[Command]) -> Vec<String> {
    let mut all = Vec::new();
    let mut start = 0;
    for (at, command) in commands.iter().enumerate() {
        if !command.piped {
            start = at;
        }
        let for_people = |file: &String| {
            let file = name(file);
            FOR_PEOPLE.iter().any(|end| file.ends_with(end)) && only_shows(commands, &file)
        };
        if files(command).iter().all(for_people) && !writes_in_code(command) {
            continue;
        }
        // A group writes what all of its commands print.
        let group = command.words.is_empty() || ends_a_group(command);
        let from = if group { 0 } else { start };
        all.extend(commands[from..=at].iter().map(text_of));
    }
    all
}

/// The files that a command fills by redirection, or as its program does.
fn files(command: &Command) -> Vec<String> {
    let words = command.writes.iter().flat_map(|word| word.filled(unknown));
    let mut files: Vec<String> = words.collect();
    let program = innermost(command).filter(|(name, _)| FILL_FILES.contains(&name.as_str()));
    let (_, args) = program.unwrap_or_default();
    files.extend(args.into_iter().filter(|arg| !arg.starts_with('-')));
    files.retain(|file| !file.starts_with("/dev/"));
    files
}

/// Whether the code of a command can write a file, too.
fn writes_in_code(command: &Command) -> bool {
    let Some((name, args)) = innermost(command) else {
        return false;
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if changes_in_place(&name, &args) {
        return true;
    }
    let mut taken = roles::of(&name, &args).roles(&args).into_iter();
    let has_code = taken.any(|taken| matches!(taken.role, Role::Code(_)));
    roles::language(&name).is_some() && (has_code || !command.texts.is_empty())
}

/// Whether every command that names this file only shows it, keeps it or checks
/// it, and whatever reads the output of such a command does the same.
fn only_shows(commands: &[Command], file: &str) -> bool {
    let mut goes_on = false;
    commands.iter().all(|command| {
        let parts = command.words.iter().chain(&command.reads);
        let mut words = parts.flat_map(|word| word.filled(unknown));
        let mut inner = command.parts().flat_map(|word| &word.inner);
        goes_on &= command.piped;
        goes_on |= inner.any(|inner| inner.text.contains(file))
            || words.any(|word| word == "." || places::can_be(&word, file));
        let inside = |inner: Vec<Command>| only_shows(&inner, file);
        !goes_on || is_harmless_to(file, command) && inner_commands(command).all(inside)
    })
}

fn is_harmless_to(file: &str, command: &Command) -> bool {
    let program = innermost(command).map(|(name, _)| name);
    let program = program.as_deref().unwrap_or_default();
    let shows = roles::is_text_tool(program) || SHOW_FILES.contains(&program);
    let other = |other: &String| name(other) != file;
    shows && !PUT_FILES.contains(&program) && !files(command).iter().any(other)
}

/// The text of each file that a command writes by redirection, by its name.
pub(super) fn by_name(commands: &[Command]) -> HashMap<String, String> {
    let mut all = HashMap::new();
    for command in commands.iter().filter(|command| !command.writes.is_empty()) {
        // Nobody has looked at its unknown parts as names or commands.
        let text = text_of(command).replace(UNKNOWN, &unknown("").repeat(2));
        for file in command.writes.iter().flat_map(|word| word.filled(unknown)) {
            all.insert(name(&file), text.clone());
        }
    }
    all
}

/// The text that a command prints or reads, if its words tell it.
fn text_of(command: &Command) -> String {
    let texts = |words: &[Word]| {
        let texts = words.iter().flat_map(|word| word.filled(unknown));
        texts.collect::<Vec<_>>().join(" ")
    };
    match command.words.split_first() {
        _ if !command.texts.is_empty() => texts(&command.texts),
        Some((_, rest)) => texts(rest),
        None => String::new(),
    }
}

/// The program behind all others that only start one, with its words.
pub(super) fn innermost(command: &Command) -> Option<(String, Vec<String>)> {
    let mut words: Vec<String> = command
        .words
        .iter()
        .flat_map(|w| w.filled(unknown))
        .collect();
    loop {
        let start = words.iter().position(|word| !assigns(word))?;
        let args: Vec<&str> = words[start + 1..].iter().map(String::as_str).collect();
        let name = name(&words[start]);
        let taken = roles::of(&name, &args).roles(&args);
        match taken.iter().position(|taken| taken.role == Role::Command) {
            Some(at) => words = args[at..].iter().map(|arg| (*arg).to_owned()).collect(),
            None => return Some((name, args.iter().map(|arg| (*arg).to_owned()).collect())),
        }
    }
}

/// The names of the files into which `curl` or `wget` puts what it loads.
pub(super) fn saved_by(command: &Command) -> Vec<String> {
    let Some((program, args)) = innermost(command) else {
        return Vec::new();
    };
    let (short, long) = match program.as_str() {
        "curl" => ('o', "--output"),
        "wget" => ('O', "--output-document"),
        _ => return Vec::new(),
    };
    let mut files: Vec<String> = command
        .writes
        .iter()
        .flat_map(|w| w.filled(unknown))
        .collect();
    for (at, arg) in args.iter().enumerate() {
        let letters = arg.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
        let behind = letters.and_then(|letters| letters.split_once(short));
        let behind = behind.map(|(_, value)| value).or(arg.strip_prefix(long));
        match behind.map(|value| value.trim_start_matches('=')) {
            Some("") => files.extend(args.get(at + 1).cloned()),
            Some(value) => files.push(value.to_owned()),
            // `curl -O` and `wget` take the name from the address.
            None if arg.contains("://") => {
                let path = arg.split(['?', '#']).next().unwrap_or_default();
                files.push(path.to_owned());
            }
            None => {}
        }
    }
    files.iter().map(|file| name(file)).collect()
}

/// The program that runs what was just loaded, as in `curl … | sh`,
/// `sh <(curl …)` and `sh -c "$(curl …)"`.
pub(super) fn run_a_download(commands: &[Command]) -> Option<String> {
    let loads = |command: &Command| {
        let program = innermost(command).map(|(name, _)| name);
        matches!(program.as_deref(), Some("curl" | "wget"))
    };
    let loaded = commands.iter().any(loads);
    commands.iter().find_map(|command| {
        let (name, args) = innermost(command)?;
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let shell = roles::SHELLS.contains(&name.as_str()) || name == "eval";
        if !shell && !RUN_A_FILE.contains(&name.as_str()) && roles::language(&name).is_none() {
            return None;
        }
        let taken = roles::of(&name, &args).roles(&args);
        let from_pipe = command.piped && !has_a_program(&name, &taken);
        let parts = command.words.iter().chain(&command.texts);
        let mut inner = parts.flat_map(|word| &word.inner);
        let built = inner.any(|inner| {
            let inner = shell::read(&inner.text).unwrap_or_default();
            inner.commands.iter().any(loads)
        });
        (built || loaded && from_pipe).then_some(name)
    })
}
