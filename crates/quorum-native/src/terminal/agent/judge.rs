//! What a command would do, told by its programs, their subcommands and the
//! files that they name. A word such as `password` in a search says nothing.
//!
//! Every rule below knows what is harmless. What it does not know counts as a
//! file, and when nobody can tell what a part stands for, the user is asked.
//! In the end the whole text is searched once more for closed places, apart
//! from the parts that are certainly only text.
//!
//! This is neither a sandbox nor a permission. It keeps an agent away from
//! secrets and from steps that nobody can undo, as far as the text shows
//! them. What a script file holds is not known here.
mod code;
mod deletes;
mod effects;
mod environment;
mod find;
mod git;
mod links;
mod others;
mod output;
mod places;
mod programs;
mod roles;
mod shell;
mod steps;
mod values;
mod written;

#[cfg(test)]
mod tests;

use super::refusal::{Refusal, Rule};
use super::{checked_command, reserved};
use links::Target;
use output::Output;
use programs::Judge;
use shell::UNKNOWN;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
};

const LONGEST: usize = 2000;
const DEEPEST: usize = 8;
/// A command can contain others, and these others again. More are not read.
const MOST: usize = 300;
/// A variable with more values than this, or with a longer one than a command
/// can be, counts as built.
const MOST_VALUES: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Care {
    /// The permissions of the room decide.
    #[default]
    Usual,
    /// Nobody can tell what a part of it does, so the user decides every time,
    /// also with full access.
    Unclear,
    /// The user decides every time about this step.
    Ask,
}

type Judged = std::result::Result<Care, Refusal>;
type Checked = std::result::Result<(), Refusal>;

/// Why this command never runs, whatever the user allows.
pub(super) fn refusal(command: &str, daemon: bool) -> Option<Refusal> {
    // A server gets its port in many ways, so there every number counts.
    let port = daemon.then(|| {
        let mut numbers = command.split(|c: char| !c.is_ascii_digit());
        numbers.find(|number| number.parse().is_ok_and(reserved))
    });
    match port.flatten() {
        Some(port) => Some(Rule::QuorumPort.on(port)),
        None => judge(command).err(),
    }
}

/// A step that others see, such as a push, or a command that nobody can read
/// for sure. No permission of the room stands for the answer of the user.
pub(crate) fn asks_every_time(command: &str) -> bool {
    judge(command) != Ok(Care::Usual)
}

/// The same where the folder is known in which the command starts. What it
/// deletes or moves can lie behind a link that leads out of the project.
///
/// Without a folder nobody knows where that is.
pub(crate) fn asks_every_time_in(command: &str, folder: Option<&Path>, project: &Path) -> bool {
    leads_out(command, folder, project, links::is_kept_by_nobody)
}

fn leads_out(
    command: &str,
    folder: Option<&Path>,
    project: &Path,
    temporary: impl Fn(&Path) -> bool,
) -> bool {
    let scene = Scene::of(command);
    if judge_in(command, &scene) != Ok(Care::Usual) {
        return true;
    }
    let targets = scene.targets.take();
    let Some(folder) = folder else {
        return !targets.is_empty();
    };
    targets
        .iter()
        .any(|target| links::lead_out(target, folder, project, &temporary))
}

fn judge(text: &str) -> Judged {
    judge_in(text, &Scene::of(text))
}

fn judge_in(text: &str, scene: &Scene) -> Judged {
    if checked_command(text, LONGEST).is_err() {
        return Err(Rule::Unreadable.on(""));
    }
    if values::holds_secret(text) {
        return Err(Rule::SecretValue.on(""));
    }
    script(text, scene)
}

/// What is known where a text runs.
#[derive(Clone, Default)]
struct Scene {
    depth: usize,
    /// How many texts were read so far, over all depths.
    read: Rc<Cell<usize>>,
    /// Where the output of the whole text goes.
    output: Output,
    /// The folder to which the text has changed.
    folder: String,
    /// Nobody can tell from the text whether it is this one.
    lost: bool,
    /// How often the text has changed it, over all depths.
    moves: Rc<Cell<usize>>,
    /// Every value that the text gives to a variable. Nobody knows which of its
    /// parts run, and in which order.
    values: HashMap<String, Vec<String>>,
    /// Variables that keep the value from outside, as in `A=${A:-b}`.
    kept: HashSet<String>,
    /// Files that the text itself has written, by name.
    written: HashMap<String, String>,
    /// The names of files that it has loaded from somewhere else.
    loaded: HashSet<String>,
    /// It could start a file, or a text around it could.
    starts_files: bool,
    /// The text at the very beginning names a login somewhere.
    about_logins: bool,
    /// What the text deletes or moves, over all depths.
    targets: Rc<RefCell<Vec<Target>>>,
    /// The names under which it puts something that can be a link.
    linked: Vec<String>,
    /// A command before this one could have made more in the project than the
    /// text tells.
    makes_more: bool,
    /// `xargs` gets the names from a command that is judged with them.
    handed: bool,
}

impl Scene {
    fn of(text: &str) -> Self {
        Self {
            about_logins: environment::is_about_logins(text),
            ..Self::default()
        }
    }

    /// All that the shell can put in the place of `$name`.
    fn values(&self, name: &str) -> Vec<String> {
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        let (variable, change) = name.split_at(end.unwrap_or(name.len()));
        let mut known = self.values.get(variable).cloned().unwrap_or_default();
        known.extend(match variable {
            "HOME" => Some("~".to_owned()),
            "PWD" => Some(".".to_owned()),
            "TMPDIR" => Some("/tmp".to_owned()),
            _ => known.is_empty().then(|| UNKNOWN.to_string()),
        });
        // `${A:-b}`
        let other = change.trim_start_matches(':').strip_prefix(['-', '=', '+']);
        match other {
            Some(other) if !other.contains('$') => known.push(other.to_owned()),
            None if change.is_empty() => {}
            // `${A[0]}`, `${#A}` and `$@`
            _ if change.starts_with('[') || variable.is_empty() => known = vec![UNKNOWN.into()],
            // `${A%b}` makes a new text. Two signs in a row stand for that.
            _ => known = vec![UNKNOWN.to_string().repeat(2)],
        }
        known
    }

    /// Remember one more value of a variable. `added` goes behind the values
    /// that it already has.
    fn assign(&mut self, name: &str, value: &str, added: bool) {
        let before = self.values(name);
        let values = self.values.entry(name.to_owned()).or_default();
        let new = match added {
            true => before
                .iter()
                .map(|before| format!("{before}{value}"))
                .collect(),
            false => vec![value.to_owned()],
        };
        for value in new {
            if !values.contains(&value) {
                values.push(value);
            }
        }
        // `A=$A$A` doubles its length each time.
        if values.len() > MOST_VALUES || values.iter().any(|value| value.len() > LONGEST) {
            *values = vec![UNKNOWN.to_string().repeat(2)];
        }
    }

    /// Whether the shell splits values at other signs than blanks.
    fn splits_oddly(&self) -> bool {
        let values = self.values.get("IFS").into_iter().flatten();
        values
            .flat_map(|value| value.chars())
            .any(|sign| !sign.is_whitespace())
    }

    /// Whether the text has deleted or moved something with this name.
    fn took_away(&self, name: &str) -> bool {
        let all = self.targets.borrow();
        let mut last = all.iter().filter_map(|target| target.steps().1);
        last.any(|step| places::matches(&step.to_ascii_lowercase(), name))
    }

    /// Whether the way to this place can go over a link that the text makes.
    fn links_to(&self, target: &Target) -> bool {
        let fits = |step: &&str| {
            let step = step.to_ascii_lowercase();
            let mut names = self.linked.iter();
            names.any(|name| name.contains(UNKNOWN) || places::matches(&step, name))
        };
        target.steps().0.iter().any(fits)
    }

    /// The path from the folder in which the text started.
    fn path(&self, text: &str) -> String {
        match self.folder.is_empty() || text.starts_with(['/', '~']) {
            true => text.to_owned(),
            false => format!("{}/{text}", self.folder),
        }
    }
}

/// Every command of a shell text, also those that it builds for others.
fn script(text: &str, scene: &Scene) -> Judged {
    scene.read.set(scene.read.get() + 1);
    if scene.depth > DEEPEST || scene.read.get() > MOST {
        return places::named_in(text).map_or(Ok(Care::Ask), Err);
    }
    let Some(read) = shell::read(text) else {
        return unread(text, scene);
    };
    if let Some(shell) = written::run_a_download(&read.commands) {
        return Err(Rule::Downloaded.on(&shell));
    }
    let mut judge = Judge::new(scene, &read.commands);
    judge.ask_if(deletes::takes_a_whole_list(&read.commands));
    let known = (scene.moves.get(), scene.targets.borrow().len());
    let outputs = output::of_all(&read.commands, scene.output);
    for (at, (command, output)) in read.commands.iter().zip(outputs).enumerate() {
        judge.goes_on(&read, at);
        judge.command(command, output)?;
        judge.takes(deletes::handed_over(&read.commands, at));
        judge.scene.makes_more |= written::could_link(command);
    }
    if read.repeats {
        // The next round begins where this one has ended.
        let (moves, targets) = known;
        judge.runs_again(targets, scene.moves.get() > moves);
    }
    let mut left: Vec<char> = text.chars().collect();
    for place in judge.settled.iter().chain(&read.comments) {
        left[place.clone()].fill(' ');
    }
    if let Some(refused) = places::named_in(&left.iter().collect::<String>()) {
        return Err(refused);
    }
    judge.written(&read.commands);
    Ok(judge.care)
}

/// A text of which nobody knows what a shell makes. It never passes without
/// a question, and each part can still be refused.
fn unread(text: &str, scene: &Scene) -> Judged {
    if let Some(refused) = places::named_in(text) {
        return Err(refused);
    }
    let plain = text.replace(['\'', '"', '\\', '$'], "");
    let parts = plain.split(|c: char| ";&|(){}<>`\n".contains(c));
    let mut care = Care::Unclear;
    for part in parts.take(MOST) {
        let commands = shell::read(part).unwrap_or_default().commands;
        let mut judge = Judge::new(scene, &commands);
        for command in &commands {
            judge.command(command, Output::Named)?;
        }
        care = care.max(judge.care);
    }
    Ok(care)
}

/// The name of a program without its folder.
fn name(head: &str) -> String {
    let path = head.to_ascii_lowercase();
    path.rsplit('/').next().unwrap_or_default().to_owned()
}
