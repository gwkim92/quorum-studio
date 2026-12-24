//! Programs that delete files or take them away. In the project this is
//! ordinary work. Outside of it nobody can undo it.
use super::super::refusal::Rule;
use super::places::steps;
use super::shell::UNKNOWN;
use super::{Care, Judged};

const DELETE: &[&str] = &["rm", "rmdir", "shred", "srm", "trash", "unlink"];
/// Tests with which `find` chooses some of the files in its folders.
const CHOOSE: &[&str] = &[
    "-empty", "-iname", "-ipath", "-mmin", "-mtime", "-name", "-path", "-regex", "-size",
];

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

fn found(args: &[&str], folder: &str) -> Judged {
    let deletes = |pair: &&[&str]| {
        let starts = pair[0].starts_with("-exec") || pair[0].starts_with("-ok");
        starts && DELETE.contains(&super::name(pair[1]).as_str())
    };
    let action = match args.windows(2).find(deletes) {
        Some(pair) => pair.join(" "),
        None if args.contains(&"-delete") => "-delete".to_owned(),
        None => return Ok(Care::Usual),
    };
    let chooses = args.iter().any(|arg| CHOOSE.contains(arg));
    let folders = args
        .iter()
        .take_while(|arg| !arg.starts_with(['-', '(', '!']));
    let mut folders: Vec<_> = folders.copied().collect();
    if folders.is_empty() {
        folders.push(".");
    }
    let mut care = Care::Usual;
    for start in folders {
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
    let first = steps(below.unwrap_or(path)).first().copied();
    let first = first.unwrap_or_default();
    match below {
        Some(_) if named(first) => Place::Temporary,
        None if path.starts_with('/') && named(first) => Place::Absolute,
        None if path.starts_with(['/', '~']) => Place::Outside,
        _ if first.starts_with(UNKNOWN) => Place::Unknown,
        // `/tmp/*`
        Some(_) => Place::Outside,
        None if all.last() == Some(&".git") => Place::History,
        None if all.iter().any(|step| named(step)) => Place::Inside,
        None => Place::Whole,
    }
}

/// The part of a path behind a folder for temporary files.
fn below_temporary(path: &str) -> Option<&str> {
    let path = path.strip_prefix("/private").unwrap_or(path);
    let folders = ["/tmp/", "/var/tmp/"];
    let short = folders.iter().find_map(|folder| path.strip_prefix(folder));
    // `/var/folders/ab/cd/T/x`
    short.or_else(|| path.strip_prefix("/var/folders/")?.splitn(4, '/').nth(3))
}
