//! What each command of a simple text would delete or move. An option or a
//! program that is not listed has no reading.
use super::{
    Removal, find, git, known,
    places::Places,
    signs,
    text::{Command, Join, Text, Word},
};
use std::path::{Path, PathBuf};

pub(super) type Checked = Result<(), Removal>;
/// Whether a program with these words only shows something.
pub(super) type Shows = fn(&str, &[Word]) -> bool;

/// With more than this in one text somebody else has to look at it. Nobody
/// waits for an answer that takes long to find.
const MOST_COMMANDS: usize = 300;
const MOST_PLACES: usize = 1000;
const MOST_PATTERNS: usize = 50;
const MOST_STARS: usize = 8;

/// Where a command runs, and what the text has moved before it.
pub(super) struct Turn<'a> {
    pub(super) places: &'a Places,
    folder: Option<&'a Path>,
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
    pub(super) fn goes(&self, word: &Word) -> Checked {
        let folder = self.folder()?;
        if let Some(at) = word.pattern {
            return self.is_known(&self.places.of_pattern(folder, &word.text, at)?);
        }
        let place = self.places.find(folder, &word.text, false)?;
        self.is_known(&place)?;
        self.places.may_go(&place)
    }

    /// The place of a name that a command does not take for itself, but for
    /// what it leads to.
    pub(super) fn target(&self, name: &str) -> Result<PathBuf, Removal> {
        let place = self.places.find(self.folder()?, name, true)?;
        self.is_known(&place)?;
        self.places.may_change(&place)?;
        Ok(place)
    }
}

/// What a command does, as far as the text tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It goes to another folder.
    Leaves,
    /// It deletes or moves files.
    Moves,
    /// It writes lines of the text to a file.
    Writes,
    /// It shows something, or makes a file or a folder.
    Reads,
    /// It starts what the project has set up, and gets only plain words.
    Runs,
    Other,
}

/// The name of a program without the folder of the system.
fn program(command: &Command) -> &str {
    let name = &command.words[0];
    // Some shells take a name with this sign for a value.
    if name.pattern.is_some() || name.open || name.text.contains('=') {
        return "";
    }
    ["/bin/", "/usr/bin/"]
        .iter()
        .find_map(|folder| name.text.strip_prefix(folder))
        .unwrap_or(&name.text)
}

fn kind(command: &Command, shows: Shows) -> Kind {
    let (name, words) = (program(command), &command.words[1..]);
    if command.set {
        let tests = !matches!(name, "git" | "gh") && known::runs(name, words);
        return if tests { Kind::Runs } else { Kind::Other };
    }
    if writes(command).is_some() {
        return Kind::Writes;
    }
    if command.file.is_some() || command.lines.is_some() {
        return Kind::Other;
    }
    match name {
        "rm" | "rmdir" | "unlink" | "mv" => Kind::Moves,
        "find" if words.iter().any(|word| word.text == "-delete") => Kind::Moves,
        "find" if find::shows(words) => Kind::Reads,
        "git" if git::moves(words) => Kind::Moves,
        "cd" if words.len() == 1 => Kind::Leaves,
        name if shows(name, words) => Kind::Reads,
        name if known::runs(name, words) => Kind::Runs,
        _ => Kind::Other,
    }
}

/// `cat > file` and `tee file` with the lines for it in the text itself
fn writes(command: &Command) -> Option<(&Word, &str)> {
    let words = &command.words[1..];
    let lines = command.lines.as_deref()?;
    let file = match (program(command), &command.file, words) {
        ("cat", Some(file), []) => file,
        ("tee", None, [file]) => file,
        ("tee", None, [option, file]) if option.text == "-a" => file,
        _ => return None,
    };
    Some((file, lines))
}

/// Words of a shell itself that can give another meaning to what stands behind
/// them. The empty one stands for a name that the text does not tell.
const OF_THE_SHELL: [&str; 73] = [
    "",
    "-",
    ".",
    "alias",
    "autoload",
    "bind",
    "bindkey",
    "builtin",
    "case",
    "command",
    "coproc",
    "declare",
    "disable",
    "do",
    "elif",
    "else",
    "emulate",
    "enable",
    "eval",
    "exec",
    "export",
    "fc",
    "float",
    "for",
    "foreach",
    "function",
    "functions",
    "getln",
    "getopts",
    "hash",
    "help",
    "history",
    "if",
    "integer",
    "let",
    "limit",
    "local",
    "mapfile",
    "nocorrect",
    "noglob",
    "popd",
    "print",
    "printf",
    "private",
    "pushd",
    "pushln",
    "read",
    "readarray",
    "readonly",
    "rehash",
    "repeat",
    "select",
    "set",
    "setopt",
    "shift",
    "shopt",
    "source",
    "then",
    "time",
    "trap",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unfunction",
    "unhash",
    "unset",
    "unsetopt",
    "until",
    "vared",
    "while",
    "zle",
    "zmodload",
];

/// One command, or several of which each one feeds the next.
struct Stage<'a> {
    commands: &'a [Command],
    kind: Kind,
    /// So many commands at its end only show something.
    shown: usize,
    /// It writes lines with a sign to a file.
    keeps_a_sign: bool,
    /// It has a sign in the message of a commit or in the text of a request.
    says_a_sign: bool,
}

fn stages(commands: &[Command], shows: Shows) -> Vec<Stage<'_>> {
    commands
        .chunk_by(|_, next| next.join == Join::Fed)
        .map(|commands| {
            let kinds: Vec<Kind> = commands.iter().map(|one| kind(one, shows)).collect();
            let count = kinds.iter().rev().take_while(|kind| **kind == Kind::Reads);
            let count = count.count();
            let shown = count + 1 >= kinds.len();
            let kind = match kinds[0] {
                kind if kinds.len() == 1 => kind,
                kind @ (Kind::Reads | Kind::Runs) if shown => kind,
                _ => Kind::Other,
            };
            let lines = writes(&commands[0]).map(|(_, lines)| lines);
            Stage {
                commands,
                kind,
                shown: count,
                keeps_a_sign: kind == Kind::Writes && lines.is_some_and(signs::found),
                says_a_sign: is_a_message(kind, &commands[0]) && signs::found(&commands[0].raw),
            }
        })
        .collect()
}

/// Whether this hands a sentence to Git or to GitHub.
fn is_a_message(kind: Kind, command: &Command) -> bool {
    kind == Kind::Runs && matches!(program(command), "git" | "gh")
}

impl Stage<'_> {
    fn join(&self) -> Join {
        self.commands[0].join
    }

    /// The commands of which nobody here can tell what they do with their
    /// words, or with those of the commands before them.
    fn unknown(&self) -> &[Command] {
        if self.kind != Kind::Other {
            return &[];
        }
        &self.commands[..self.commands.len() - self.shown]
    }

    /// Nothing that starts here can be what the lines of a file are for, and
    /// they do not get to another file, either.
    fn is_quiet(&self) -> bool {
        let command = &self.commands[0];
        let of_git = command.words.get(1).map(|word| word.text.as_str());
        matches!(self.kind, Kind::Reads | Kind::Moves | Kind::Writes)
            && match program(command) {
                "cp" | "mv" => false,
                "git" => of_git != Some("mv"),
                _ => true,
            }
    }

    /// The same for a message, which Git has kept by then.
    fn leaves_a_message(&self) -> bool {
        let command = &self.commands[0];
        self.is_quiet()
            || self.kind == Kind::Leaves
            || is_a_message(self.kind, command)
            || self.shown + 1 == self.commands.len() && is_a_push(command)
    }
}

fn is_a_push(command: &Command) -> bool {
    let plain = command.file.is_none() && command.lines.is_none() && !command.set;
    plain && program(command) == "git" && known::pushes(&command.words[1..])
}

/// Everything that has to be free of a sign, as the shell would read it. The
/// blank before each new line is for a word that ends with a backslash.
fn unknown(text: &Text<'_>, stages: &[Stage<'_>]) -> Option<String> {
    let mut found = String::new();
    let mut add = |command: &Command| {
        let words = command.words.iter().map(|word| word.text.as_str());
        let words: Vec<&str> = words.collect();
        found.push_str(&format!(" \n{} \n{}", command.raw, words.join(" ")));
    };
    stages.iter().flat_map(Stage::unknown).for_each(&mut add);
    let rest = text.rest.map_or("", |(_, rest)| rest);
    if found.is_empty() && text.rest.is_none() {
        return None;
    }
    let mut found = format!("{}{found} \n{rest}", text.values);
    // Where something runs texts, a sentence can be a command as well.
    if signs::runs_texts(&found) {
        for command in text.commands.iter() {
            found.push_str(&format!(" \n{}", command.raw));
        }
    }
    Some(found)
}

/// Whether a text deletes or moves so many things that it takes long to look
/// at all of them.
fn is_too_much(text: &Text<'_>, stages: &[Stage<'_>]) -> bool {
    let moves = stages.iter().filter(|stage| stage.kind == Kind::Moves);
    let places = moves.flat_map(|stage| &stage.commands[0].words[1..]);
    let patterns = places.clone().filter(|word| word.pattern.is_some());
    let mut stars = places.clone().map(|word| word.text.matches('*').count());
    text.commands.len() > MOST_COMMANDS
        || patterns.count() > MOST_PATTERNS
        || stars.any(|count| count > MOST_STARS)
        || places.count() > MOST_PLACES
}

/// Whether a command of the text deletes or moves files itself.
pub(super) fn moves(text: &Text<'_>) -> bool {
    let first = |rest: &str| {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("/bin/").unwrap_or(rest);
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
        matches!(
            &rest[..end.unwrap_or(rest.len())],
            "rm" | "rmdir" | "unlink" | "mv"
        )
    };
    text.rest.is_some_and(|(_, rest)| first(rest))
        || text
            .commands
            .iter()
            .any(|command| kind(command, known::reads) == Kind::Moves)
}

pub(super) fn check(
    text: &Text<'_>,
    folder: Option<&Path>,
    places: &Places,
    shows: Shows,
) -> Checked {
    let unclear = Err(Removal::Unclear);
    if text.commands.is_empty() || text.rest.is_some_and(|(_, rest)| rest.trim().is_empty()) {
        return unclear;
    }
    // Nobody has filled in the values there.
    let has_values = !text.values.is_empty();
    if text
        .rest
        .is_some_and(|(_, rest)| has_values && rest.contains('$'))
    {
        return unclear;
    }
    let stages = stages(&text.commands, shows);
    if is_too_much(text, &stages) {
        return unclear;
    }
    if unknown(text, &stages).is_some_and(|unknown| signs::found(&unknown)) {
        return unclear;
    }
    let is_known = |stage: &Stage<'_>| stage.kind != Kind::Other;
    let last_known = stages.iter().rposition(is_known).unwrap_or(0);
    let changes_names = |stage: &Stage<'_>| {
        !is_known(stage)
            && stage
                .commands
                .iter()
                .any(|command| OF_THE_SHELL.contains(&program(command)))
    };
    if stages[..last_known].iter().any(changes_names) {
        return unclear;
    }
    // What stands behind such lines or such a message must not run it.
    let ends = |keeps: fn(&Stage<'_>) -> bool, quiet: fn(&Stage<'_>) -> bool| {
        let at = stages.iter().position(keeps);
        at.is_none_or(|at| text.rest.is_none() && stages[at..].iter().all(quiet))
    };
    if !ends(|stage| stage.keeps_a_sign, |stage| stage.is_quiet())
        || !ends(|stage| stage.says_a_sign, |stage| stage.leaves_a_message())
    {
        return unclear;
    }
    let counts = |stage: &Stage<'_>| stage.kind == Kind::Moves || stage.keeps_a_sign;
    let Some(last) = stages.iter().rposition(counts) else {
        return Ok(());
    };
    let (front, tail) = stages.split_at(last + 1);
    // What comes behind the last one starts when it is done.
    let next = tail.first().map(Stage::join);
    let next = next.or(text.rest.map(|(join, _)| join));
    let goes_on = !matches!(next, Some(Join::IfFailed));
    let at_once = text
        .rest
        .is_some_and(|(join, rest)| join != Join::Always && has_a_background(rest));
    let in_line = front.iter().all(|stage| stage.join() != Join::IfFailed);
    if !goes_on || at_once || !in_line {
        return unclear;
    }
    one_by_one(front, folder, places)
}

/// Whether a part of a text can run beside what stands in front of it.
fn has_a_background(rest: &str) -> bool {
    let rest = rest.replace("&&", "").replace(">&", "").replace("&>", "");
    rest.contains('&')
}

/// Programs that may stand beside `rm`, `rmdir` and `mv` where only these are
/// allowed. None of them shows what a file holds.
const BESIDE: [&str; 9] = [
    "mkdir", "touch", "ls", "echo", "pwd", "true", ":", "test", "[",
];

/// Whether every word names something in or below the folder.
fn stays(command: &Command) -> bool {
    command.words[1..]
        .iter()
        .all(|word| !word.open && !word.text.starts_with(['/', '~']) && !word.text.contains(".."))
}

/// Whether a text deletes and moves with `rm`, `rmdir` and `mv` alone, one
/// after the other, and stays in the folder in which it starts to.
pub(super) fn only_moves(text: &Text<'_>) -> bool {
    let stages = stages(&text.commands, known::reads);
    text.rest.is_none()
        && stages.iter().enumerate().all(|(at, stage)| {
            let name = program(&stage.commands[0]);
            stage.commands.len() == 1
                && match stage.kind {
                    Kind::Leaves => at == 0,
                    Kind::Moves => matches!(name, "rm" | "rmdir" | "mv"),
                    Kind::Reads => BESIDE.contains(&name) && stays(&stage.commands[0]),
                    Kind::Writes | Kind::Runs | Kind::Other => false,
                }
        })
}

fn one_by_one(stages: &[Stage<'_>], folder: Option<&Path>, places: &Places) -> Checked {
    let started = folder.and_then(|folder| folder.canonicalize().ok());
    let mut folders = vec![started.clone()];
    let mut stages = stages;
    if let Some((first, rest)) = stages.split_first() {
        if first.kind == Kind::Leaves {
            let joined = rest.first().is_none_or(|next| next.join() == Join::IfDone);
            let target = &first.commands[0].words[1];
            if !joined || target.pattern.is_some() || target.open || target.escaped {
                return Err(Removal::Unclear);
            }
            let target = &target.text;
            // The shell of the agent could look for the folder elsewhere.
            let looked_up = !target.starts_with(['/', '.']);
            if looked_up && std::env::var_os("CDPATH").is_some() || target.starts_with(['-', '+']) {
                return Err(Removal::Unclear);
            }
            let from = started.as_deref().ok_or(Removal::Unclear)?;
            folders = vec![Some(places.folder(from, target)?)];
            stages = rest;
        }
    }
    let mut moved = Vec::new();
    let mut changed = false;
    for (at, stage) in stages.iter().enumerate() {
        // This one runs in the old folder if the first command has failed.
        if at > 0 && stage.join() == Join::Always && folders[0] != started {
            folders = vec![folders.remove(0), started.clone()];
        }
        if stage.kind == Kind::Reads {
            continue;
        }
        let mut comes = Vec::new();
        for folder in &folders {
            let turn = Turn {
                places,
                folder: folder.as_deref(),
                moved: &moved,
                changed,
            };
            comes.extend(one(stage, &turn)?);
        }
        moved.extend(comes);
        changed |= stage.kind == Kind::Moves;
    }
    Ok(())
}

/// Check one command. Returns the names that it gives to what it moves.
fn one(stage: &Stage<'_>, turn: &Turn<'_>) -> Result<Vec<PathBuf>, Removal> {
    let command = &stage.commands[0];
    // A place has to stand there as it is.
    let uncertain = |word: &Word| word.open || word.escaped;
    if command.words.iter().chain(&command.file).any(uncertain) {
        return Err(Removal::Unclear);
    }
    let words = &command.words[1..];
    let checked = match (stage.kind, program(command)) {
        (Kind::Writes, _) => write(command, turn),
        (Kind::Moves, "rm") => rm(words, turn),
        (Kind::Moves, "rmdir") => {
            let (_, paths) = options(words, |option| option == "-v")?;
            all(paths, turn)
        }
        (Kind::Moves, "unlink") => match words {
            [path] if !path.text.starts_with('-') && path.pattern.is_none() => turn.goes(path),
            _ => Err(Removal::Unclear),
        },
        (Kind::Moves, "mv") => {
            let (_, paths) = options(words, |option| letters(option, "finv"))?;
            return mv(paths, turn);
        }
        (Kind::Moves, "find") => find::check(words, turn),
        (Kind::Moves, "git") => return git::check(words, turn),
        _ => Err(Removal::Unclear),
    };
    checked.map(|()| Vec::new())
}

/// The options in front, all of which are `known`, and what they are for.
pub(super) fn options(
    words: &[Word],
    known: impl Fn(&str) -> bool,
) -> Result<(&[Word], &[Word]), Removal> {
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
pub(super) fn letters(option: &str, known: &str) -> bool {
    option
        .strip_prefix('-')
        .is_some_and(|given| !given.is_empty() && given.chars().all(|c| known.contains(c)))
}

pub(super) fn all(paths: &[Word], turn: &Turn<'_>) -> Checked {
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

/// The paths of a move, the last of which is where the others go.
pub(super) fn mv(paths: &[Word], turn: &Turn<'_>) -> Result<Vec<PathBuf>, Removal> {
    let (target, sources) = paths.split_last().ok_or(Removal::Unclear)?;
    all(sources, turn)?;
    if target.pattern.is_some() {
        return Err(Removal::Unclear);
    }
    let place = turn.target(&target.text)?;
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

/// The lines are no command as long as nothing runs the file by itself.
fn write(command: &Command, turn: &Turn<'_>) -> Checked {
    let (file, _) = writes(command).ok_or(Removal::Unclear)?;
    if file.pattern.is_some() || file.text.starts_with('-') {
        return Err(Removal::Unclear);
    }
    let place = turn.places.find(turn.folder()?, &file.text, true)?;
    turn.is_known(&place)?;
    let kept = turn.places.keeps_a_text(&place);
    kept.then_some(()).ok_or(Removal::Unclear)
}
