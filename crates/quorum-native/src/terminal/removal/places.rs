//! Where the files really lie that a command names. A link on the way can lead
//! out of the project, so a place behind one is no place that a text tells.
use super::Removal;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// So many entries of a folder are compared with a pattern.
const MOST_ENTRIES: usize = 4000;

/// Files that Git runs if a setting names their folder.
const HOOKS: [&str; 28] = [
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "post-index-change",
];

pub(super) struct Places {
    /// The project as the text can name it, and where it really is.
    named: PathBuf,
    project: Option<PathBuf>,
    /// Folders for files that nobody keeps.
    temporary: Vec<PathBuf>,
}

impl Places {
    pub(super) fn new(project: &Path) -> Self {
        let temporary = [
            std::env::temp_dir(),
            PathBuf::from("/tmp"),
            PathBuf::from("/var/tmp"),
        ];
        Self::with(project, &temporary)
    }

    pub(super) fn with(project: &Path, temporary: &[PathBuf]) -> Self {
        Self {
            named: project.to_owned(),
            project: project.canonicalize().ok(),
            temporary: temporary
                .iter()
                .filter_map(|path| path.canonicalize().ok())
                .filter(|path| path.parent().is_some())
                .collect(),
        }
    }

    pub(super) fn is_project(&self, place: &Path) -> bool {
        self.project.as_deref() == Some(place)
    }

    fn is_temporary(&self, place: &Path) -> bool {
        self.temporary.iter().any(|folder| folder == place)
    }

    /// Whether the whole of this place may go.
    pub(super) fn may_go(&self, place: &Path) -> Result<(), Removal> {
        self.may_change(place)?;
        let project = self.project.as_deref().ok_or(Removal::Unclear)?;
        if project.starts_with(place) {
            return Err(Removal::Whole);
        }
        if self.is_temporary(place) {
            return Err(Removal::Outside);
        }
        Ok(())
    }

    /// Whether something in this folder may go or come.
    pub(super) fn may_change(&self, place: &Path) -> Result<(), Removal> {
        let project = self.project.as_deref().ok_or(Removal::Unclear)?;
        let mut kept = self.temporary.iter().map(PathBuf::as_path);
        let inside = |folder: &Path| place.strip_prefix(folder).ok();
        if let Some(rest) = inside(project).or_else(|| kept.find_map(inside)) {
            if is_history(rest) {
                Err(Removal::Whole)
            } else {
                Ok(())
            }
        } else if project.starts_with(place) {
            Err(Removal::Whole)
        } else {
            Err(Removal::Outside)
        }
    }

    /// Whether a text at this place of the project stays a text. A shell, Git
    /// and other programs run some files by themselves, and most of those have
    /// a name of this kind on the way to them.
    pub(super) fn keeps_a_text(&self, place: &Path) -> bool {
        let project = self.project.as_deref();
        let Some(inside) = project.and_then(|project| place.strip_prefix(project).ok()) else {
            return false;
        };
        let hidden = |step: &str| step.starts_with('.') && step != ".github";
        let steps: Option<Vec<&str>> = inside.iter().map(|step| step.to_str()).collect();
        let Some((name, folders)) = steps.as_deref().and_then(<[&str]>::split_last) else {
            return false;
        };
        let file = match place.symlink_metadata() {
            Ok(found) => found.is_file(),
            Err(error) => is_nothing(error.kind()),
        };
        file && !hidden(name) && !folders.iter().any(|folder| hidden(folder)) && !is_a_hook(name)
    }

    /// The place of a path that a text names in this folder. A command takes a
    /// link at the end for itself, unless it `follows` it. What is not there
    /// yet leads nowhere else.
    pub(super) fn find(
        &self,
        folder: &Path,
        text: &str,
        follows: bool,
    ) -> Result<PathBuf, Removal> {
        if text.is_empty() {
            return Err(Removal::Unclear);
        }
        let path = Path::new(text);
        let (mut place, steps) = match (path.strip_prefix(&self.named), &self.project) {
            (Ok(rest), Some(project)) if path.is_absolute() => (project.clone(), rest),
            _ if path.is_absolute() => (PathBuf::from("/"), path),
            _ => (folder.to_owned(), path),
        };
        let steps = steps.to_str().ok_or(Removal::Unclear)?;
        // With a slash or a dot at the end the folder behind a link is meant.
        let follows = follows || matches!(text.rsplit('/').next(), Some("" | "." | ".."));
        let steps: Vec<&str> = steps
            .split('/')
            .filter(|step| !step.is_empty() && *step != ".")
            .collect();
        let mut missing = false;
        for (at, step) in steps.iter().enumerate() {
            if *step == ".." {
                if missing {
                    return Err(Removal::Unclear);
                }
                place.pop();
                continue;
            }
            place.push(step);
            if missing {
                continue;
            }
            match place.symlink_metadata() {
                Ok(found) if found.is_symlink() => {
                    if at + 1 < steps.len() || follows {
                        place = of_the_system(&place).ok_or(Removal::Unclear)?;
                    }
                }
                Ok(_) => (),
                Err(error) if is_nothing(error.kind()) => missing = true,
                Err(_) => return Err(Removal::Unclear),
            }
        }
        Ok(place)
    }

    /// A folder that is there.
    pub(super) fn folder(&self, from: &Path, text: &str) -> Result<PathBuf, Removal> {
        let place = self.find(from, text, true)?;
        if !place.is_dir() {
            return Err(Removal::Unclear);
        }
        self.may_change(&place)?;
        Ok(place)
    }

    /// The folder of a pattern, which stands in the last step of a path.
    pub(super) fn of_pattern(
        &self,
        folder: &Path,
        text: &str,
        at: usize,
    ) -> Result<PathBuf, Removal> {
        let (parent, name) = match text.rfind('/') {
            Some(slash) if slash > at => return Err(Removal::Unclear),
            Some(slash) => (&text[..=slash], &text[slash + 1..]),
            None => ("", text),
        };
        let place = match parent {
            "" => folder.to_owned(),
            parent => self.find(folder, parent, true)?,
        };
        self.may_change(&place)?;
        let all = name.chars().all(|c| matches!(c, '*' | '?' | '.'));
        let history = fits(name, ".git") && place.join(".git").symlink_metadata().is_ok();
        if all && self.is_project(&place) || history {
            return Err(Removal::Whole);
        }
        if all && self.is_temporary(&place) {
            return Err(Removal::Outside);
        }
        // The shell hands over each name that fits, also one like an option.
        if parent.is_empty() && name.starts_with(['*', '?']) && has_an_option(&place) {
            return Err(Removal::Unclear);
        }
        Ok(place)
    }
}

/// Also with an ending, because a hook can be a link to such a file.
fn is_a_hook(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name.split('.').next().unwrap_or(&name);
    HOOKS.contains(&name.as_str()) || stem.contains('-') && HOOKS.contains(&stem)
}

/// Nobody can restore what Git keeps for itself. A lock that it has left
/// behind is no part of that.
fn is_history(place: &Path) -> bool {
    let mut steps = place.iter();
    steps.any(|step| step.eq_ignore_ascii_case(".git"))
        && !steps.next_back().is_some_and(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|kind| kind == "lock")
        })
}

/// Whether a pattern of a shell stands for this name, which starts with a dot.
fn fits(pattern: &str, name: &str) -> bool {
    pattern.starts_with('.') && matches(pattern, name)
}

fn matches(pattern: &str, name: &str) -> bool {
    let mut rest = pattern.chars();
    match rest.next() {
        None => name.is_empty(),
        Some('*') => {
            let mut ends = name.char_indices().map(|(at, _)| at).chain([name.len()]);
            ends.any(|at| matches(rest.as_str(), &name[at..]))
        }
        Some(c) => {
            let mut left = name.chars();
            let same = |found: char| c == '?' || found.eq_ignore_ascii_case(&c);
            left.next().is_some_and(same) && matches(rest.as_str(), left.as_str())
        }
    }
}

/// `/tmp` and its like are links that the system itself has made.
fn of_the_system(place: &Path) -> Option<PathBuf> {
    let name = place.file_name()?;
    let real = Path::new("/private").join(name);
    let known = matches!(name.to_str()?, "tmp" | "var" | "etc");
    (known && place.parent() == Some(Path::new("/")) && place.canonicalize().ok()? == real)
        .then_some(real)
}

fn has_an_option(folder: &Path) -> bool {
    let Ok(entries) = folder.read_dir() else {
        return folder.symlink_metadata().is_ok();
    };
    entries.enumerate().any(|(count, entry)| {
        count >= MOST_ENTRIES
            || entry.map_or(true, |entry| {
                entry.file_name().as_encoded_bytes().starts_with(b"-")
            })
    })
}

fn is_nothing(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory)
}
