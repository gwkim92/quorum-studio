//! Whether a command of an agent may delete or move files without a question.
//! It may if its whole text is of one simple form and every place in it lies
//! in the project or in a temporary folder. Nobody tries to understand any
//! other text with a sign of a deletion: the user decides about it, each time.
mod commands;
mod find;
mod git;
mod known;
mod places;
mod signs;
#[cfg(test)]
mod tests;
mod text;

use places::Places;
use std::path::Path;

/// Why the user has to decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Removal {
    /// The text does not tell for sure what it would touch.
    Unclear,
    /// Something outside the project and the temporary folders.
    Outside,
    /// The whole project, or its history.
    Whole,
}

impl Removal {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Unclear => "removal-unclear",
            Self::Outside => "removal-outside",
            Self::Whole => "removal-whole",
        }
    }
}

/// Whether a text says anything about deleting or moving files.
pub(crate) fn mentions_removal(text: &str) -> bool {
    signs::found(text)
}

/// Why the user has to decide about this command. None if it deletes and moves
/// nothing, or only what everybody can see. `folder` is the one in which the
/// request starts it, if that is certain.
pub(crate) fn removal(command: &str, folder: Option<&Path>, root: &Path) -> Option<Removal> {
    judge(command, folder, || Places::new(root))
}

/// Whether a command does no more than `rm`, `rmdir` and `mv` can do.
pub(crate) fn only_moves(command: &str) -> bool {
    commands::only_moves(&text::read(command))
}

fn judge(command: &str, folder: Option<&Path>, places: impl FnOnce() -> Places) -> Option<Removal> {
    if !signs::found(command) {
        return None;
    }
    commands::check(&text::read(command), folder, &places()).err()
}
