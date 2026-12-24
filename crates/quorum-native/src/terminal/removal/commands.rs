//! What each command of a simple text would delete or move. An option or a
//! program that is not listed here has no reading.
use super::{
    Removal, find,
    places::Places,
    text::{Command, Join, Word},
};
use std::path::{Path, PathBuf};

type Checked = Result<(), Removal>;

/// Where a command runs, and what the text has moved before it.
pub(super) struct Turn<'a> {
    pub(super) places: &'a Places,
    pub(super) folder: Option<&'a Path>,
    moved: &'a [PathBuf],
    /// An earlier command has deleted or moved something, so that what the
    /// disk shows now may be gone.
    changed: bool,
}

impl Turn<'_> {
    pub(super) fn folder(&self) -> Result<&Path, Removal> {
        self.folder.ok_or(Removal::Unclear)
    }

    /// A moved name can stand for a link by now, so nothing in it is certain.
    pub(super) fn is_known(&self, place: &Path) -> Checked {
        let small = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        let place = small(place);
        let known = !self
            .moved
            .iter()
            .any(|moved| place.starts_with(small(moved)));
        known.then_some(()).ok_or(Removal::Unclear)
    }

    /// One path or simple pattern that a command deletes or moves away.
    fn goes(&self, word: &Word) -> Checked {
        let folder = self.folder()?;
        if let Some(at) = word.pattern {
            return self.is_known(&self.places.of_pattern(folder, &word.text, at)?);
        }
        let place = self.places.find(folder, &word.text, false)?;
        self.is_known(&place)?;
        self.places.may_go(&place)
    }
}

pub(super) fn check(commands: &[Command], folder: Option<&Path>, places: &Places) -> Checked {
    let started = folder.and_then(|folder| folder.canonicalize().ok());
    let mut folders = vec![started.clone()];
    let mut commands = commands;
    if let Some((first, rest)) = commands.split_first() {
        if let ["cd", target] = texts(first).as_slice() {
            let joined = rest.first().is_none_or(|next| next.join == Join::IfDone);
            if !joined || first.words[1].pattern.is_some() {
                return Err(Removal::Unclear);
            }
            // The shell of the agent could look for the folder elsewhere.
            let looked_up = !target.starts_with(['/', '.']);
            if looked_up && std::env::var_os("CDPATH").is_some() || target.starts_with(['-', '+']) {
                return Err(Removal::Unclear);
            }
            let from = started.as_deref().ok_or(Removal::Unclear)?;
            folders = vec![Some(places.folder(from, target)?)];
            commands = rest;
        }
    }
    let mut moved = Vec::new();
    let mut changed = false;
    for (at, command) in commands.iter().enumerate() {
        // This one runs in the old folder if the first command has failed.
        if at > 0 && command.join == Join::Always && folders[0] != started {
            folders = vec![folders.remove(0), started.clone()];
        }
        let mut comes = Vec::new();
        for folder in &folders {
            let turn = Turn {
                places,
                folder: folder.as_deref(),
                moved: &moved,
                changed,
            };
            comes.extend(one(command, &turn)?);
        }
        moved.extend(comes);
        changed |= !is_harmless(command);
    }
    Ok(())
}

fn texts(command: &Command) -> Vec<&str> {
    command.words.iter().map(|w| w.text.as_str()).collect()
}

/// Check one command. Returns the names that it gives to what it moves.
fn one(command: &Command, turn: &Turn<'_>) -> Result<Vec<PathBuf>, Removal> {
    let (name, words) = command.words.split_first().ok_or(Removal::Unclear)?;
    if name.pattern.is_some() {
        return Err(Removal::Unclear);
    }
    let program = ["/bin/", "/usr/bin/"]
        .iter()
        .find_map(|folder| name.text.strip_prefix(folder))
        .unwrap_or(&name.text);
    let checked = match program {
        "rm" => rm(words, turn),
        "rmdir" => {
            let (_, paths) = options(words, |option| option == "-v")?;
            all(paths, turn)
        }
        "unlink" => match words {
            [path] if !path.text.starts_with('-') && path.pattern.is_none() => turn.goes(path),
            _ => Err(Removal::Unclear),
        },
        "mv" => return mv(words, turn),
        "find" => find::check(words, turn),
        "git" => git(words, turn),
        _ => harmless(program, words),
    };
    checked.map(|()| Vec::new())
}

/// The options in front, all of which are `known`, and what they are for.
fn options(words: &[Word], known: impl Fn(&str) -> bool) -> Result<(&[Word], &[Word]), Removal> {
    let is_option = |word: &Word| word.text.starts_with('-') && word.text.len() > 1;
    let count = words.iter().take_while(|word| is_option(word)).count();
    let (mut options, mut paths) = words.split_at(count);
    if let Some(end) = options.iter().position(|word| word.text == "--") {
        (options, paths) = (&words[..end], &words[end + 1..]);
    } else if paths.iter().any(is_option) {
        // Some programs take an option behind a path for another path.
        return Err(Removal::Unclear);
    }
    let known = options
        .iter()
        .all(|word| word.pattern.is_none() && known(&word.text));
    known.then_some((options, paths)).ok_or(Removal::Unclear)
}

/// Whether an option consists of these letters.
fn letters(option: &str, known: &str) -> bool {
    option
        .strip_prefix('-')
        .is_some_and(|given| !given.is_empty() && given.chars().all(|c| known.contains(c)))
}

fn all(paths: &[Word], turn: &Turn<'_>) -> Checked {
    if paths.is_empty() {
        return Err(Removal::Unclear);
    }
    paths.iter().try_for_each(|path| turn.goes(path))
}

fn rm(words: &[Word], turn: &Turn<'_>) -> Checked {
    let (_, paths) = options(words, |option| {
        letters(option, "rRfvdiI")
            || matches!(option, "--recursive" | "--force" | "--verbose" | "--dir")
    })?;
    all(paths, turn)
}

fn mv(words: &[Word], turn: &Turn<'_>) -> Result<Vec<PathBuf>, Removal> {
    let (_, paths) = options(words, |option| letters(option, "finv"))?;
    let (target, sources) = paths.split_last().ok_or(Removal::Unclear)?;
    all(sources, turn)?;
    if target.pattern.is_some() {
        return Err(Removal::Unclear);
    }
    let place = turn.places.find(turn.folder()?, &target.text, true)?;
    turn.is_known(&place)?;
    turn.places.may_change(&place)?;
    if !place.is_dir() {
        // An earlier command of the text can make the folder.
        turn.places.may_go(&place)?;
        return Ok(vec![place]);
    }
    let name = |word: &Word| match word.pattern {
        // Any name can come with a pattern.
        Some(_) => Some(place.clone()),
        None => {
            let source = word.text.trim_end_matches('/');
            let name = Path::new(source).file_name()?;
            Some(place.join(name))
        }
    };
    let names: Option<Vec<PathBuf>> = sources.iter().map(name).collect();
    let mut names = names.ok_or(Removal::Unclear)?;
    // Without the folder the first one takes its name.
    names.extend(turn.changed.then_some(place));
    Ok(names)
}

fn git(words: &[Word], turn: &Turn<'_>) -> Checked {
    let Some((first, rest)) = words.split_first() else {
        return Err(Removal::Unclear);
    };
    match first.text.as_str() {
        "clean" => git_clean(rest, turn),
        "status" | "diff" | "log" | "show" | "rev-parse" | "ls-files" | "add" => {
            let starts = |word: &Word| {
                ["--ext", "--textconv", "--output"]
                    .iter()
                    .any(|option| word.text.starts_with(option))
            };
            (!rest.iter().any(starts))
                .then_some(())
                .ok_or(Removal::Unclear)
        }
        _ => Err(Removal::Unclear),
    }
}

fn git_clean(words: &[Word], turn: &Turn<'_>) -> Checked {
    let mut forced = 0;
    let (given, paths) = options(words, |option| {
        letters(option, "fdxXnq") || matches!(option, "--force" | "--dry-run" | "--quiet")
    })?;
    for option in given {
        forced += match option.text.as_str() {
            "--force" => 1,
            text if text.starts_with("--") => 0,
            text => text.matches('f').count(),
        };
    }
    // Forced twice it deletes other repositories as well.
    if forced > 1 || !own_tree(turn.folder()?) {
        return Err(Removal::Unclear);
    }
    turn.places.may_change(turn.folder()?)?;
    turn.is_known(turn.folder()?)?;
    paths.iter().try_for_each(|path| {
        // Git has patterns of its own.
        let plain = path.pattern.is_none() && !path.text.contains([':', '*', '?', '[', '\\']);
        if !plain {
            return Err(Removal::Unclear);
        }
        let place = turn.places.find(turn.folder()?, &path.text, true)?;
        turn.is_known(&place)?;
        turn.places.may_change(&place)
    })
}

/// Whether Git works in the files around this folder and nowhere else.
fn own_tree(folder: &Path) -> bool {
    let elsewhere = ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"];
    if elsewhere
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return false;
    }
    let Some(git) = folder
        .ancestors()
        .map(|folder| folder.join(".git"))
        .find(|git| git.symlink_metadata().is_ok())
    else {
        return true;
    };
    if git.is_file() {
        return true;
    }
    std::fs::read_to_string(git.join("config"))
        .is_ok_and(|config| !config.to_ascii_lowercase().contains("worktree"))
}

fn is_harmless(command: &Command) -> bool {
    let Some((name, words)) = command.words.split_first() else {
        return true;
    };
    harmless(&name.text, words).is_ok()
}

/// Programs that neither make a link nor start anything of the project.
fn harmless(program: &str, words: &[Word]) -> Checked {
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    let option = |start: &str| texts.iter().any(|text| text.starts_with(start));
    let harmless = match program {
        "mkdir" | "touch" | "ls" | "echo" | "cat" | "pwd" | "true" | ":" | "test" | "head"
        | "tail" | "wc" | "grep" | "diff" | "cmp" | "du" | "df" | "stat" | "file" | "date"
        | "basename" | "dirname" | "sleep" | "chmod" => true,
        "[" => texts.last() == Some(&"]"),
        // It can set a variable.
        "printf" => !texts.first().is_some_and(|text| text.starts_with('-')),
        "rg" => !option("--pre") && !option("--hostname-bin"),
        // Copies of whole folders bring their links along.
        "cp" => words
            .iter()
            .all(|word| !word.text.starts_with('-') || letters(&word.text, "finvp")),
        "set" => matches!(
            texts.as_slice(),
            ["-e" | "-u" | "-x" | "-eu" | "-ex" | "-eux"]
                | ["-euo" | "-eo" | "-euxo" | "-o", "pipefail"]
        ),
        _ => false,
    };
    harmless.then_some(()).ok_or(Removal::Unclear)
}
