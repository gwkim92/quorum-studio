//! Programs that delete files or take them away. In the project this is
//! ordinary work. Outside of it nobody can undo it.
use super::super::refusal::Rule;
use super::links::Target;
use super::output::ends_a_group;
use super::places::steps;
use super::shell::{self, Command, UNKNOWN};
use super::{Care, Judged, written};

pub(super) const DELETE: &[&str] = &["rm", "rmdir", "shred", "srm", "trash", "unlink"];
/// Programs that hand over a list of names as they get it.
const HAND_ON: &[&str] = &["cat", "sort", "tee", "tr", "uniq"];
/// Options with which a search names some of the files only.
const SOME: &[&str] = &["--glob", "--iglob", "--type", "-e", "-g", "-t"];
/// Tests with which `find` chooses some of the files in its folders.
const CHOOSE: &[&str] = &[
    "-empty", "-iname", "-ipath", "-mmin", "-mtime", "-name", "-path", "-regex", "-size",
];

/// Other words with which its tests and actions can begin. In front of the
/// folders stand options, and some of them take a word of their own.
const BEGIN: &[&str] = &[
    "-delete",
    "-depth",
    "-follow",
    "-maxdepth",
    "-mindepth",
    "-not",
    "-type",
];
/// With these `find` follows a link that it gets, and with the last two every
/// link on its way.
const FOLLOW: &[&str] = &["-H", "-L", "-follow"];

/// Programs that hand on some of the lines, each as it is.
const SELECT: &[&str] = &["egrep", "fgrep", "grep", "head", "tail"];

/// Where a path lies, as far as its text tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Inside,
    /// Below a folder for files that nobody keeps.
    Temporary,
    /// The working folder with everything in it.
    Whole,
    /// The folder in which Git keeps the history.
    History,
    /// An absolute path. It can be one of the project, which nobody knows here.
    Absolute,
    /// Around or beside the project.
    Outside,
    Unknown,
}

/// None if the program does not delete anything. `folder` is the one to which
/// the text has changed before.
pub(super) fn of(name: &str, args: &[&str], folder: &str) -> Option<Judged> {
    match name {
        "find" => Some(found(args, folder)),
        "mv" => Some(Ok(moved(args, folder))),
        "rsync" => Some(Ok(mirrored(args, folder))),
        _ => DELETE.contains(&name).then(|| deleted(name, args, folder)),
    }
}

/// The paths that the program takes away or fills.
pub(super) fn targets(name: &str, args: &[&str]) -> Vec<Target> {
    let target = |follows: bool| move |path: &str| Target::new(path, follows);
    let has = |start: &str| args.iter().any(|arg| arg.starts_with(start));
    // `--target-directory=x`
    let named = args.iter().filter_map(|arg| arg.strip_prefix("--"));
    let named = named.filter_map(|arg| Some(arg.split_once('=')?.1));
    match name {
        "find" if takes_in(args) => {
            let follows = args.iter().any(|arg| FOLLOW.contains(arg));
            match starts(args) {
                (folders, true) => folders.into_iter().map(target(follows)).collect(),
                _ => vec![Target::unknown()],
            }
        }
        // The last word is the place to which they go, and a link there leads
        // on.
        "mv" => {
            let into = has("-t") || has("--target");
            let mut all: Vec<_> = operands(args).map(target(into)).collect();
            if let Some(last) = all.last_mut() {
                last.follows = true;
            }
            all.extend(named.map(target(true)));
            all
        }
        "rsync" if has("--del") || has("--remove-source") => {
            let here = operands(args).filter(|path| !path.contains(':'));
            here.map(target(true)).collect()
        }
        _ if DELETE.contains(&name) => operands(args).map(target(false)).collect(),
        _ => Vec::new(),
    }
}

/// What a command deletes or moves that gets the names from others, as in
/// `find x | xargs rm`.
pub(super) fn handed_over(commands: &[Command], at: usize) -> Vec<Target> {
    let command = &commands[at];
    let program = written::innermost(command).map(|(name, _)| name);
    let takes = program.is_some_and(|name| name == "mv" || DELETE.contains(&name.as_str()));
    if !command.piped || !takes || written::is_alone(command) {
        return Vec::new();
    }
    let start = commands[..at].iter().rposition(|command| !command.piped);
    let start = start.unwrap_or(0);
    let mut programs = commands[start..at].iter().map(written::innermost);
    let first = programs.next().flatten();
    let first = first.filter(|_| !ends_a_group(&commands[start]));
    let hands_on = |name: &str| HAND_ON.contains(&name) || SELECT.contains(&name);
    let whole = programs.all(|program| program.is_some_and(|(name, _)| hands_on(&name)));
    match first {
        Some((name, args)) if whole => {
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            listed(&name, &args)
        }
        _ => vec![Target::unknown()],
    }
}

/// The places of the names that a program writes. Only for a few of them the
/// words tell this.
fn listed(name: &str, args: &[&str]) -> Vec<Target> {
    let names = |letters: [char; 2]| {
        let mut short = args.iter().filter(|arg| !arg.starts_with("--"));
        short.any(|arg| arg.starts_with('-') && arg.contains(letters))
    };
    let known = match name {
        "find" => return targets("find", &[args, &["-delete"]].concat()),
        "echo" | "printf" => !args.iter().any(|arg| arg.contains(char::is_whitespace)),
        "fd" | "ls" => true,
        "git" => args.contains(&"ls-files") || args.contains(&"--name-only"),
        "ag" | "rg" => names(['l', 'L']) || args.contains(&"--files"),
        "egrep" | "fgrep" | "grep" => names(['l', 'L']),
        _ => false,
    };
    match known {
        true => targets("rm", args),
        false => vec![Target::unknown()],
    }
}

fn deleted(name: &str, args: &[&str], folder: &str) -> Judged {
    let recursive = args.iter().any(|arg| {
        arg.len() > 3 && "--recursive".starts_with(arg)
            || !arg.starts_with("--") && arg.starts_with('-') && arg.contains(['r', 'R'])
    });
    let mut care = Care::Usual;
    for target in operands(args) {
        match place(target, folder) {
            Place::Inside | Place::Temporary => {}
            Place::Absolute | Place::Unknown if !recursive => {}
            Place::Absolute | Place::Outside | Place::Whole if recursive => {
                return Err(Rule::DeletesOutside.on(&format!("{name} -r {target}")));
            }
            Place::Unknown => care = care.max(Care::Unclear),
            _ => care = Care::Ask,
        }
    }
    Ok(care)
}

/// The words with which `find` deletes what it finds
fn deletes_in(args: &[&str]) -> Option<String> {
    let deletes = |pair: &&[&str]| {
        let starts = pair[0].starts_with("-exec") || pair[0].starts_with("-ok");
        starts && DELETE.contains(&super::name(pair[1]).as_str())
    };
    match args.windows(2).find(deletes) {
        Some(pair) => Some(pair.join(" ")),
        None => args.contains(&"-delete").then(|| "-delete".to_owned()),
    }
}

/// Whether `find` deletes or moves something
fn takes_in(args: &[&str]) -> bool {
    let moves = |pair: &[&str]| {
        let starts = pair[0].starts_with("-exec") || pair[0].starts_with("-ok");
        starts && matches!(super::name(pair[1]).as_str(), "mv" | "rsync")
    };
    deletes_in(args).is_some() || args.windows(2).any(moves)
}

/// The folders in which `find` begins, and whether this is certain.
fn starts<'a>(args: &[&'a str]) -> (Vec<&'a str>, bool) {
    let option = |arg: &&&str| arg.starts_with(['-', '(', '!']);
    let known = |arg: &&str| matches!(*arg, "-H" | "-L" | "-P");
    let before = args.iter().take_while(option).count();
    let (options, rest) = args.split_at(before);
    let folders = rest.iter().take_while(|arg| !option(arg));
    let folders: Vec<_> = folders.copied().collect();
    let first = options.iter().find(|arg| !known(arg));
    let begins = first.is_some_and(|arg| {
        arg.starts_with(['(', '!']) || CHOOSE.contains(arg) || BEGIN.contains(arg)
    });
    if begins || folders.is_empty() {
        return (vec!["."], begins || first.is_none());
    }
    (folders, first.is_none())
}

fn found(args: &[&str], folder: &str) -> Judged {
    let Some(action) = deletes_in(args) else {
        return Ok(Care::Usual);
    };
    let chooses = args.iter().any(|arg| CHOOSE.contains(arg));
    let (starts, certain) = starts(args);
    let mut care = match !certain || args.iter().any(|arg| FOLLOW[1..].contains(arg)) {
        true => Care::Ask,
        false => Care::Usual,
    };
    for start in starts {
        match place(start, folder) {
            Place::Inside | Place::Temporary => {}
            Place::Absolute | Place::Whole if chooses => {}
            Place::Absolute | Place::Outside | Place::Whole if !chooses => {
                return Err(Rule::DeletesOutside.on(&format!("find {start} {action}")));
            }
            Place::Unknown => care = care.max(Care::Unclear),
            _ => care = Care::Ask,
        }
    }
    Ok(care)
}

/// `git ls-files | xargs rm` and `rm $(ls)`: whether a list that nobody has
/// narrowed tells what goes.
pub(super) fn takes_a_whole_list(commands: &[Command]) -> bool {
    let mut lists = lists(commands).into_iter();
    lists.any(|list| list.iter().all(names_all))
}

/// The commands that hand a list of names over to one that deletes them
fn lists(commands: &[Command]) -> Vec<Vec<Command>> {
    let mut start = 0;
    let mut all = Vec::new();
    for (at, command) in commands.iter().enumerate() {
        if !command.piped {
            start = at;
        }
        let program = written::innermost(command).map(|(name, _)| name);
        if program.is_some_and(|name| DELETE.contains(&name.as_str())) {
            let inner = command.words.iter().flat_map(|word| &word.inner);
            let inner = inner.map(|inner| shell::read(&inner.text).unwrap_or_default().commands);
            all.push(commands[start..at].to_vec());
            all.extend(inner);
        }
    }
    all.retain(|list| !list.is_empty());
    all
}

fn names_all(command: &Command) -> bool {
    let Some((name, args)) = written::innermost(command) else {
        return false;
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let has = |option: &&str| args.iter().any(|arg| arg.starts_with(option));
    let mut words = operands(&args);
    let mut everything = || words.all(|word| matches!(word.trim_end_matches('/'), "." | "*"));
    match name.as_str() {
        "fd" | "ls" => everything() && !SOME.iter().any(&has),
        "find" => found(&[&args[..], &["-delete"]].concat(), "") != Ok(Care::Usual),
        // Files that Git does not know are nowhere else.
        "git" if args.first() == Some(&"ls-files") => {
            has(&"-o") || has(&"--others") || operands(&args[1..]).next().is_none()
        }
        "rg" => has(&"--files") && everything() && !SOME.iter().any(has),
        _ => HAND_ON.contains(&name.as_str()),
    }
}

fn moved(args: &[&str], folder: &str) -> Care {
    let words: Vec<_> = operands(args).collect();
    // The last word tells where it goes, unless an option does.
    let into = args
        .iter()
        .any(|arg| arg.starts_with("-t") || arg.starts_with("--target"));
    let from = &words[..words.len().saturating_sub(usize::from(!into))];
    let care = from.iter().map(|path| care_for(path, folder)).max();
    care.unwrap_or_default()
}

/// `rsync` deletes what only the target has, or what it has copied.
fn mirrored(args: &[&str], folder: &str) -> Care {
    let has = |start: &str| args.iter().any(|arg| arg.starts_with(start));
    let words: Vec<_> = operands(args).collect();
    let Some((target, sources)) = words.split_last() else {
        return Care::Usual;
    };
    let there = |path: &&str| match path.contains(':') {
        true => Care::Ask,
        false => care_for(path, folder),
    };
    let target = Some(target).filter(|_| has("--del")).map(there);
    let sources = sources.iter().filter(|_| has("--remove-source")).map(there);
    sources.chain(target).max().unwrap_or_default()
}

/// Whether the user decides when files leave this place.
fn care_for(path: &str, folder: &str) -> Care {
    match place(path, folder) {
        Place::Inside | Place::Temporary | Place::Absolute => Care::Usual,
        Place::Unknown => Care::Unclear,
        Place::Whole | Place::History | Place::Outside => Care::Ask,
    }
}

/// The words that are no options.
fn operands<'a>(args: &[&'a str]) -> impl Iterator<Item = &'a str> {
    let end = args.iter().position(|arg| *arg == "--");
    let (before, behind) = args.split_at(end.unwrap_or(args.len()));
    let before = before.iter().filter(|arg| !arg.starts_with('-'));
    before.chain(behind.iter().skip(1)).copied()
}

/// The place of a path, seen from the folder to which the text has changed.
fn place(path: &str, folder: &str) -> Place {
    let left = match steps(folder)[..] {
        [] => folder.starts_with('/'),
        ["~"] | ["..", ..] => true,
        // Any other folder can be the project itself.
        _ => false,
    };
    match place_of(path) {
        Place::Inside if left => Place::Outside,
        alone => alone,
    }
}

fn place_of(path: &str) -> Place {
    let named = |step: &str| step.contains(char::is_alphanumeric);
    if path.split('/').any(|step| step == "..") {
        return Place::Outside;
    }
    // The folders of `find` tell where this is.
    if path.starts_with("{}") {
        return Place::Inside;
    }
    let below = below_temporary(path);
    let all = steps(path);
    // A lock that a stopped command has left is nothing to keep.
    let history = all.contains(&".git") && !path.ends_with(".lock");
    let first = steps(below.unwrap_or(path)).first().copied();
    let first = first.unwrap_or_default();
    match below {
        Some(_) if named(first) => Place::Temporary,
        None if path.starts_with('/') && named(first) => Place::Absolute,
        None if path.starts_with(['/', '~']) => Place::Outside,
        _ if first.starts_with(UNKNOWN) => Place::Unknown,
        // `/tmp/*`
        Some(_) => Place::Outside,
        None if history => Place::History,
        None if all.iter().any(|step| named(step)) => Place::Inside,
        None => Place::Whole,
    }
}

/// Whether a place lies below a folder for temporary files.
pub(super) fn is_temporary(path: &str) -> bool {
    below_temporary(path).is_some_and(|rest| !steps(rest).is_empty())
}

/// The part of a path behind a folder for temporary files.
fn below_temporary(path: &str) -> Option<&str> {
    let path = path.strip_prefix("/private").unwrap_or(path);
    let folders = ["/tmp/", "/var/tmp/"];
    let short = folders.iter().find_map(|folder| path.strip_prefix(folder));
    // `/var/folders/ab/cd/T/x`
    short.or_else(|| path.strip_prefix("/var/folders/")?.splitn(4, '/').nth(3))
}
