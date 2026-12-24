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
    /// The text can put a link on the way before this command runs.
    pub(super) makes_more: bool,
}

impl Target {
    pub(super) fn new(path: &str, follows: bool) -> Self {
        Self {
            path: path.to_owned(),
            follows,
            makes_more: false,
        }
    }

    /// Something of which the text does not tell where it lies
    pub(super) fn unknown() -> Self {
        Self::new(&UNKNOWN.to_string(), true)
    }

    /// The steps that the command follows, and the one that it takes away.
    pub(super) fn steps(&self) -> (Vec<&str>, Option<&str>) {
        let steps = self.path.split('/').filter(|step| !step.is_empty());
        let mut steps: Vec<_> = steps.collect();
        let follows = self.follows || self.path.ends_with(['/', '.']);
        let last = if follows { None } else { steps.pop() };
        (steps, last)
    }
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
    let mut places = match from.canonicalize() {
        Ok(place) => vec![place],
        Err(_) => return true,
    };
    let (steps, last) = target.steps();
    // Two stars stand for any number of folders.
    let deep = steps.iter().position(|step| step.contains("**"));
    if deep.is_some_and(|at| at + 1 < steps.len()) {
        return true;
    }
    for step in steps {
        let there = |place: &PathBuf| place.join(step).symlink_metadata().is_ok();
        if target.makes_more && !places.iter().all(there) {
            return true;
        }
        let mut next = Vec::new();
        for place in &places {
            match entries(place, step) {
                Some(found) => next.extend(found),
                None => return true,
            }
        }
        if next.len() > MOST_ENTRIES {
            return true;
        }
        places = next;
    }
    if let Some(name) = last {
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
    // Behind quotes the signs of a pattern are only a part of the name.
    let mut found = follow(&place.join(step))?;
    let entries = match place.read_dir() {
        Ok(entries) => entries,
        Err(error) if is_nothing(error.kind()) => return Some(Vec::new()),
        Err(_) => return None,
    };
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
        let asks = |command: &str| leads_out(command, Some(&project), &project, below);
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
        let src = project.join("src");
        let inner = |command: &str| leads_out(command, Some(&src), &project, below);
        assert!(inner("rm -rf ../linked/") && !inner("rm -rf inner/"));
        symlink(&outside, project.join("src/away")).unwrap();
        assert!(inner("rm -rf away/"));
        // A folder that nobody can read could hold such a link.
        let none = root.join("none");
        assert!(leads_out("rm a.txt", Some(&none), &project, below));
        // So could one that the request does not name.
        for command in ["rm a.txt", "mv a.txt b.txt", "find src -name x -delete"] {
            assert!(leads_out(command, None, &project, below), "{command}");
        }
        assert!(!leads_out("npm test && ls linked/", None, &project, below));
        assert!(is_kept_by_nobody(&root.join("a.txt")));
        assert!(!is_kept_by_nobody(Path::new("/private/tmp")));
    }

    /// A project with a link that leads out, and what the judge says about the
    /// commands in it that should wait for the user, or should not.
    fn differs(asked: &[&str], usual: &[&str]) -> Vec<String> {
        let place = tempfile::tempdir().unwrap();
        let root = place.path().canonicalize().unwrap();
        let (project, outside) = (root.join("project"), root.join("outside"));
        for folder in ["src/inner", "dist/assets", "packages/a"] {
            create_dir_all(project.join(folder)).unwrap();
        }
        create_dir_all(outside.join("sub")).unwrap();
        write(project.join("a.txt"), "x").unwrap();
        symlink(&outside, project.join("linked")).unwrap();
        symlink(&outside, project.join("src/[id]")).unwrap();
        let below = |place: &Path| place.starts_with(root.join("temporary"));
        let asks = |command: &&&str| leads_out(command, Some(&project), &project, below);
        let missed = asked.iter().filter(|command| !asks(command));
        let missed = missed.map(|command| format!("passes: {command}"));
        let needless = usual.iter().filter(asks);
        missed
            .chain(needless.map(|command| format!("asks: {command}")))
            .collect()
    }

    const NONE: [String; 0] = [];

    #[test]
    fn a_deletion_in_a_folder_that_is_not_certain_waits_for_the_user() {
        let asked = [
            "cd src; rm -rf linked/",
            "cd src\nrm -rf linked/",
            "cd src & rm -rf linked/",
            "cd src || rm -rf linked/",
            "cd src | cat && rm -rf linked/",
            "cd src && ls; rm -rf linked/",
            "cd src && ls || rm -rf linked/",
            "true || cd src && rm -rf linked/",
            "(cd src && ls) && rm -rf linked/",
            "{ cd src; } && rm -rf linked/",
            "if true; then cd src; fi && rm -rf linked/",
            "cd src && cd - && rm -rf linked/",
            "pushd src && popd && rm -rf linked/",
            "pushd linked && rm -rf sub",
            "chdir linked && rm -rf sub",
            "builtin cd linked; rm -rf sub",
            "eval 'cd linked' && rm -rf sub",
            "for d in a b; do rm -rf sub; cd linked; done",
            "clean() { rm -rf sub; }; cd linked && clean",
            "D=src; D=linked; cd $D && rm -rf sub",
            "cd \"$PLACE\" && rm -rf sub",
            "cd \"$(git rev-parse --show-toplevel)\" && rm -rf dist",
            "cd l* && rm -rf sub",
            "CDPATH=..; cd src && rm -rf inner",
            "env -C linked rm -rf sub",
            "env --chdir=linked rm -rf sub",
            "ls linked/sub | xargs rm; cd src",
            "rm $(cd linked && find \"$PWD\" -type f)",
            "cd src; mv linked/a.txt b.txt",
            "cd src; find linked/ -name '*.txt' -delete",
        ];
        let usual = [
            "cd src && rm -rf inner/",
            "cd src && ls && rm -rf inner/",
            "cd src && ls | head -3 && rm -rf inner/",
            "cd src &&\n rm -rf inner/",
            "ls && cd src && rm -rf inner/",
            "ls; cd src && rm -rf inner/",
            "cd src && cd inner && rm -rf a",
            "rm -rf dist; cd src; ls",
            "rm -rf dist && (cd src && ls)",
            "HERE=$(cd src && pwd); rm -rf dist",
            "for d in a b; do rm -rf \"$d/dist\"; done",
            "find src -name '*.orig' | xargs rm -f; cd src",
        ];
        assert_eq!(differs(&asked, &usual), NONE);
    }

    #[test]
    fn a_deletion_through_something_new_waits_for_the_user() {
        let asked = [
            "mv linked new && rm -rf new/",
            "cp -R linked new && rm -rf new/",
            "cp -a linked src/new && rm -rf src/new/",
            "rsync -a linked src/ && rm -rf src/linked/",
            "install -l s ../outside new && rm -rf new/",
            "tar xf a.tar && rm -rf new/",
            "tar xf a.tar -C src && rm -rf src/new/sub",
            "unzip a.zip; rm -rf new/",
            "git checkout other && rm -rf new/sub",
            "git checkout other -- new && find new/ -name '*.txt' -delete",
            "node build.js && rm -rf new/sub",
            "node build.js && rm -rf packages/*/sub",
            "echo $(node build.js) && rm -rf new/sub",
            "mv src old && mv linked src && rm -rf src/sub",
            "ln -s ../outside new && cd new && rm -rf sub",
            "ln -s ../outside new/ && rm -rf new/sub",
            "for i in 1 2; do rm -rf new/; ln -s ../outside new; done",
            "for i in 1 2; do rm -rf new/; node build.js; done",
            "rm -rf dist && cp -R linked dist && rm -rf dist/sub",
            "mv -t src linked && rm -rf src/linked/",
        ];
        let usual = [
            "npm run build && rm -rf dist",
            "npm run build && rm -rf new",
            "npm run build && rm -rf dist/assets/*.map",
            "rm -rf new/sub && npm run build",
            "rm -rf dist new/sub",
            "mkdir -p new && rm -rf new/*",
            "cp a.txt dist/ && rm dist/a.txt",
            "cp -r src new && rm -rf new",
            "mv a.txt src/ && mv b.txt src/",
            "cp -r packages dist/ && rm -rf dist/assets/a",
            "for f in a b; do mv \"$f.js\" src/; done",
            "for f in a b; do cp -r x \"src/$f\"; rm -rf \"dist/$f\"; done",
            "git add src && git commit -m x && rm -rf src/inner/a",
        ];
        assert_eq!(differs(&asked, &usual), NONE);
    }

    #[test]
    fn a_deletion_with_an_unknown_name_waits_for_the_user() {
        let asked = [
            "find -E linked/ -regex '.*txt' -delete",
            "find -x linked/ -name '*.txt' -delete",
            "find -dsx linked/ -name '*.txt' -delete",
            "find -f linked/ -- -name '*.txt' -delete",
            "find -D tree linked/ -name '*.txt' -delete",
            "find -O1 linked/ -name '*.txt' -delete",
            "find -- linked/ -name '*.txt' -delete",
            "find -P linked/ -name '*.txt' -delete",
            "find -X linked/ -name '*.txt' | xargs rm",
            "find -s src -name '*.txt' -exec rm {} +",
            "rm -rf [[:alpha:]]*/",
            "rm -rf link[]e]d/",
            "rm -rf [[.l.]]inked/",
            "rm -rf [!]a]inked/",
            "rm -rf 'src/[id]/sub'",
            "rm -rf @(linked|other)/sub",
            "rm -rf **/linked/sub",
            "rm \"$FILE\"",
            "rm -f \"dist/$NAME\"",
            "mv \"$FILE\" dist",
            "mv a.txt \"$PLACE\"",
            "rm $(node list.js)",
            "node list.js | xargs rm",
            "head -3 list | xargs rm",
            "xargs rm < list",
            "fd txt linked/ -x rm {}",
            "ls linked/ | parallel rm {}",
            "ls linked/ | parallel rm linked/{}",
            "ls linked/sub | xargs -I{} rm linked/{}",
            "echo linked/a.txt | xargs -I{} rm {}",
            "ls | xargs -I{} rm {}/a.txt",
            "find linked/ -name '*.txt' -exec mv {} dist/ \\;",
            "find . -type l -exec rm -rf {}/sub \\;",
            "find linked/ -name '*.txt' | xargs -I{} mv {} dist/",
            "find src -name '*.txt' | cut -d/ -f2- | xargs rm",
            "(echo linked/a.txt; echo b.txt) | xargs rm",
            "echo 'b.txt linked/a.txt' | xargs rm",
            "find src | xargs -a list rm",
            "ls linked/sub | xargs sh -c 'rm \"$@\"' x",
            "git ls-files | while read -r f; do rm \"$f\"; done",
            "bash -c 'cd linked && rm -rf sub'",
            "node -e \"fs.unlinkSync('linked/a.txt')\"",
            "python3 -c \"import os; os.remove('linked/a.txt')\"",
            "python3 -c \"import os; os.rename('linked/a.txt','b.txt')\"",
            "python3 -c \"from pathlib import Path; Path('linked/a.txt').unlink()\"",
            "cd src; node -e \"fs.unlinkSync('a.txt')\"",
        ];
        let usual = [
            "find -P src -name '*.txt' -delete",
            "find -name '*.orig' -delete",
            "find . -name '*.orig' -exec rm {} +",
            "find src -name '*.orig' | head -3 | xargs rm",
            "grep -rl x src | xargs rm",
            "rm -rf [ab]/sub",
            "rm -rf packages/*/dist",
            "cd packages && rm -rf **/node_modules",
            "find src -name '*.txt' -exec mv {} dist/ \\;",
            "node -e \"fs.unlinkSync('src/a.txt')\"",
            "python3 -c \"import os; os.rename('a.txt','src/b.txt')\"",
            "python3 -c \"print(open('linked/a.txt').read())\"",
            "F=a.txt; rm \"$F\"",
        ];
        assert_eq!(differs(&asked, &usual), NONE);
    }
}
