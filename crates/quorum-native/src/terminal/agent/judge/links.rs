//! Where the files really lie that a command deletes or moves. Its text names
//! a path, and a link on the way can lead out of the project.
use super::deletes::is_temporary;
use super::places::matches;
use super::shell::UNKNOWN;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// So many entries of a folder are compared with a pattern.
const MOST_ENTRIES: usize = 4000;

/// A path that a command deletes or moves
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) path: String,
    /// The command follows a link at the end of the path, too. Without this it
    /// takes away only the link.
    pub(super) follows: bool,
}

/// Whether this path leads out of the project to something that is not
/// `temporary`. `folder` is the one in which the command starts. A path that
/// nobody can follow counts as one that leads out.
pub(super) fn lead_out(
    target: &Target,
    folder: &Path,
    project: &Path,
    temporary: impl Fn(&Path) -> bool,
) -> bool {
    let path = target.path.as_str();
    let Ok(project) = project.canonicalize() else {
        return true;
    };
    let from = match path.starts_with('/') {
        true => Path::new("/"),
        false => folder,
    };
    let steps: Vec<_> = path.split('/').filter(|step| !step.is_empty()).collect();
    let follows = target.follows || path.ends_with(['/', '.']);
    let ends = steps.len() - usize::from(!follows && !steps.is_empty());
    let mut places = match from.canonicalize() {
        Ok(place) => vec![place],
        Err(_) => return true,
    };
    let (steps, last) = steps.split_at(ends);
    for step in steps {
        let mut next = Vec::new();
        for place in &places {
            match entries(place, step) {
                Some(found) => next.extend(found),
                None => return true,
            }
        }
        places = next;
    }
    for name in last {
        places.iter_mut().for_each(|place| place.push(name));
    }
    let stays = |place: &PathBuf| place.starts_with(&project) || temporary(place);
    !places.iter().all(stays)
}

/// Whether this place is below a folder for files that nobody keeps.
pub(super) fn is_kept_by_nobody(place: &Path) -> bool {
    let folder = std::env::temp_dir().canonicalize();
    folder.is_ok_and(|folder| place != folder && place.starts_with(folder))
        || place.to_str().is_some_and(is_temporary)
}

/// Where one step of a path leads from here. None if nobody can tell.
fn entries(place: &Path, step: &str) -> Option<Vec<PathBuf>> {
    let open = |c: char| matches!(c, '*' | '?' | '[' | UNKNOWN);
    if !step.contains(open) {
        return follow(&place.join(step));
    }
    let entries = match place.read_dir() {
        Ok(entries) => entries,
        Err(error) if is_nothing(error.kind()) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut found = Vec::new();
    for (count, entry) in entries.enumerate() {
        let entry = entry.ok()?;
        if count == MOST_ENTRIES {
            return None;
        }
        let name = entry.file_name();
        if matches(step, name.to_str()?) && !entry.file_type().ok()?.is_file() {
            found.extend(follow(&entry.path())?);
        }
    }
    Some(found)
}

fn follow(path: &Path) -> Option<Vec<PathBuf>> {
    match path.canonicalize() {
        Ok(place) => Some(vec![place]),
        // What is not there leads nowhere else.
        Err(error) if is_nothing(error.kind()) => Some(vec![path.to_owned()]),
        Err(_) => None,
    }
}

fn is_nothing(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::leads_out;
    use super::is_kept_by_nobody;
    use std::fs::{create_dir_all, write};
    use std::os::unix::fs::symlink;
    use std::path::Path;

    #[test]
    fn a_deletion_behind_a_link_waits_for_the_user() {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().canonicalize().unwrap();
        let (project, outside) = (root.join("project"), root.join("outside"));
        create_dir_all(project.join("src/inner")).unwrap();
        create_dir_all(project.join("dist")).unwrap();
        create_dir_all(outside.join("sub")).unwrap();
        write(outside.join("a.txt"), "x").unwrap();
        write(project.join("a.txt"), "x").unwrap();
        symlink(&outside, project.join("linked")).unwrap();
        symlink(outside.join("a.txt"), project.join("one.txt")).unwrap();
        symlink("src", project.join("inside")).unwrap();
        // Everything here lies in the folder for temporary files.
        let below = |place: &Path| place.starts_with(root.join("temporary"));
        let asks = |command: &str| leads_out(command, &project, &project, below);
        let absolute = project.display().to_string();
        let other = outside.display().to_string();
        for command in [
            "rm -rf linked/".to_owned(),
            "rm -rf linked/*".to_owned(),
            "rm -rf ./linked/.".to_owned(),
            "rm -rf 'linked/sub'".to_owned(),
            "rm linked/a.txt".to_owned(),
            "rm -rf l*/".to_owned(),
            "rm -rf */sub".to_owned(),
            "cd linked && rm -rf sub".to_owned(),
            "cd linked && rm a.txt".to_owned(),
            "find linked/ -delete".to_owned(),
            "find linked/ -name '*.txt' -delete".to_owned(),
            "find linked/ -type f -exec rm {} +".to_owned(),
            "find -L linked -name '*.txt' -delete".to_owned(),
            "find -L src -name '*.txt' -delete".to_owned(),
            "find linked/ -name '*.txt' | xargs rm".to_owned(),
            "ls linked/sub | xargs rm".to_owned(),
            "rm $(find linked/ -name '*.txt')".to_owned(),
            "mv linked/a.txt b.txt".to_owned(),
            "mv a.txt linked".to_owned(),
            "mv a.txt linked/b.txt".to_owned(),
            "mv -t linked a.txt".to_owned(),
            "mv --target-directory=linked a.txt".to_owned(),
            "rsync -a --delete src/ linked".to_owned(),
            "npm test; rmdir linked/sub".to_owned(),
            "ln -s ../outside new && rm -rf new/".to_owned(),
            format!("rm {other}/a.txt"),
            format!("rm {absolute}/linked/a.txt"),
            format!("mv {other}/a.txt b.txt"),
        ] {
            assert!(asks(&command), "{command}");
        }
        for command in [
            "rm -rf linked".to_owned(),
            "rm one.txt".to_owned(),
            "rm -rf dist".to_owned(),
            "rm -rf dist/ src/*".to_owned(),
            "rm -rf inside/inner".to_owned(),
            "rm -rf missing/ missing/*/a".to_owned(),
            "rm -f *.txt".to_owned(),
            "cd src && rm -rf inner/".to_owned(),
            "find linked -type l -name linked -delete".to_owned(),
            "find src -name '*.txt' -delete".to_owned(),
            "mv a.txt src/b.txt".to_owned(),
            "mv linked other".to_owned(),
            "ln -sfn ../outside new && rm -rf dist/".to_owned(),
            "ls linked/ && cat linked/a.txt".to_owned(),
            format!("rm -f {}/temporary/a.txt", root.display()),
            format!("rm {absolute}/a.txt"),
        ] {
            assert!(!asks(&command), "{command}");
        }
        // The command starts in another folder than the project.
        let inner = |command: &str| leads_out(command, &project.join("src"), &project, below);
        assert!(inner("rm -rf ../linked/") && !inner("rm -rf inner/"));
        symlink(&outside, project.join("src/away")).unwrap();
        assert!(inner("rm -rf away/"));
        // A folder that nobody can read could hold such a link.
        assert!(leads_out("rm a.txt", &root.join("none"), &project, below));
        assert!(is_kept_by_nobody(&root.join("a.txt")));
        assert!(!is_kept_by_nobody(Path::new("/private/tmp")));
    }
}
