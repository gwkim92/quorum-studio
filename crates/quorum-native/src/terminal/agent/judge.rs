//! What a command would do, told by its programs, their subcommands and the
//! files that they name. A word such as `password` in a search says nothing.
//!
//! This is neither a sandbox nor a permission. It keeps an agent away from
//! secrets and from steps that nobody can undo, as far as the text shows
//! them. What a script file or a variable holds is not known here.
mod effects;
mod programs;
mod words;

#[cfg(test)]
mod tests;

use super::refusal::{Refusal, Rule};
use super::{checked_command, reserved};
use crate::terminal::gh_guard::{Segment, Word, tokenize};
use words::Use;

const LONGEST: usize = 2000;
const DEEPEST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Care {
    /// The permissions of the room decide.
    Usual,
    /// The user decides every time, also with full access.
    Ask,
}

type Judged = std::result::Result<Care, Refusal>;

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

/// A push or a changed setting of Git. No permission of the room stands for
/// the answer of the user.
pub(crate) fn asks_every_time(command: &str) -> bool {
    judge(command) != Ok(Care::Usual)
}

fn judge(text: &str) -> Judged {
    if checked_command(text, LONGEST).is_err() {
        return Err(Rule::Unreadable.on(""));
    }
    if crate::source::contains_credential(text) {
        return Err(Rule::SecretValue.on(""));
    }
    script(text, 0)
}

/// Every command of a shell text, also those that it builds for others.
fn script(text: &str, depth: usize) -> Judged {
    let commands = match tokenize(text) {
        Ok(commands) if depth < DEEPEST => commands,
        _ => roughly(text),
    };
    if let Some(shell) = programs::run_a_download(&commands) {
        return Err(Rule::Downloaded.on(&shell));
    }
    let mut care = Care::Usual;
    for command in &commands {
        for word in command.words.iter().chain(&command.redirs) {
            for inner in &word.substitutions {
                care = care.max(script(inner, depth + 1)?);
            }
        }
        for target in &command.redirs {
            words::file(&target.unquoted, Use::Any)?;
            words::port(&target.unquoted)?;
        }
        care = care.max(programs::command(&command.words, depth)?);
    }
    Ok(care)
}

/// The commands of a text with open quotes, such as one that hands a small
/// program to an interpreter. Every sign and every line starts a new one.
fn roughly(text: &str) -> Vec<Segment> {
    let word = |raw: &str| Word {
        unquoted: raw.replace(['\'', '"', '\\'], ""),
        substitutions: Vec::new(),
        assignment: false,
    };
    text.split(|c: char| ";&|()<>{}`\n".contains(c))
        .map(|part| Segment {
            words: part.split_whitespace().map(word).collect(),
            redirs: Vec::new(),
        })
        .collect()
}
