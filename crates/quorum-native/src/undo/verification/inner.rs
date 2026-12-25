//! A project for tests with a repository inside, and one more inside of that.
//! The settings of both name programs, and each of them leaves a mark when Git
//! starts it.
use super::tests::run;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

const PROGRAMS: [(&str, &str); 4] = [
    ("filter.x.clean", "cat"),
    ("core.fsmonitor", "exit 1"),
    ("diff.external", "exit 0"),
    ("diff.x.textconv", "cat \"$1\""),
];

// From the innermost one, because the next one holds its commit.
const PLACES: [&str; 2] = ["sub/deep", "sub"];

pub(crate) struct Inner {
    tmp: tempfile::TempDir,
    pub(crate) root: PathBuf,
}

impl Inner {
    pub(crate) fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("project");
        fs::create_dir_all(root.join(PLACES[0])).unwrap();
        fs::create_dir(tmp.path().join("marks")).unwrap();
        fs::write(root.join("cart.js"), "one\n").unwrap();
        let project = Self { tmp, root };
        project.edit(100);
        for folder in project.folders() {
            fs::write(folder.join(".gitattributes"), "*.txt filter=x diff=x\n").unwrap();
            run(&folder, &["init", "-q"]);
        }
        project.save();
        for (key, script) in PROGRAMS {
            let program = project.tmp.path().join(key);
            let mark = project.tmp.path().join("marks").join(key);
            let text = format!("#!/bin/sh\necho x >> '{}'\n{script}\n", mark.display());
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            for place in PLACES {
                let folder = project.root.join(place);
                run(&folder, &["config", key, program.to_str().unwrap()]);
            }
        }
        project
    }

    fn folders(&self) -> impl Iterator<Item = PathBuf> {
        let folders = PLACES.into_iter().chain(["."]);
        folders.map(|place| self.root.join(place))
    }

    /// Commit everything, first in the innermost repository.
    pub(crate) fn save(&self) {
        for folder in self.folders() {
            run(&folder, &["add", "-A"]);
            run(&folder, &["commit", "-qm", "save"]);
        }
        self.started();
    }

    /// Change a file of each inner repository. Git only reads it again when its
    /// length is the same as before.
    pub(crate) fn edit(&self, number: u16) {
        for place in PLACES {
            let text = format!("{number:03}\n");
            fs::write(self.root.join(place).join("part.txt"), text).unwrap();
        }
    }

    /// The settings whose programs ran since the last question.
    pub(crate) fn started(&self) -> Vec<String> {
        let folder = self.tmp.path().join("marks");
        let marks = fs::read_dir(folder).unwrap().map(|mark| mark.unwrap());
        let name = |mark: fs::DirEntry| {
            fs::remove_file(mark.path()).unwrap();
            mark.file_name().into_string().unwrap()
        };
        let mut names: Vec<_> = marks.map(name).collect();
        names.sort();
        names
    }

    pub(crate) fn git(&self, args: &[&str]) {
        run(&self.root, args);
    }
}

#[test]
fn an_ordinary_comparison_starts_a_program_of_the_inner_repository() {
    let project = Inner::new();
    let starts = |args: &[&str], program: &str| {
        project.git(args);
        assert!(project.started().iter().any(|name| name == program));
    };
    project.edit(200);
    starts(&["diff", "HEAD"], "filter.x.clean");
    project.git(&["config", "diff.submodule", "diff"]);
    project.save();
    starts(&["diff", "HEAD~1", "HEAD"], "diff.external");
}
