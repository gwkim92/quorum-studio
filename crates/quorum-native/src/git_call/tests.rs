//! A repository inside a project whose settings name programs of their own.
//! Every one of them leaves a mark, so a test can tell that none was started.
use super::*;
use crate::{studio::classic::devtools, undo};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
};

pub(crate) struct Trap {
    marks: tempfile::TempDir,
}

pub(crate) fn run(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    assert!(done.unwrap().success(), "{args:?}");
}

pub(crate) fn repository(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("lib.txt"), "one\n").unwrap();
    run(dir, &["init", "-q", "-b", "main"]);
    save(dir);
}

pub(crate) fn save(dir: &Path) {
    run(dir, &["add", "-A"]);
    run(dir, &["commit", "-qm", "save"]);
}

impl Trap {
    pub(crate) fn new() -> Self {
        let marks = tempfile::tempdir().unwrap();
        for (name, rest) in [("filter", "exec cat"), ("other", "exit 1")] {
            let program = marks.path().join(name);
            let mark = marks.path().join("started");
            let text = format!("#!/bin/sh\necho {name} >> '{}'\n{rest}\n", mark.display());
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self { marks }
    }

    /// From now on every program that a setting of this repository can name
    /// leaves a mark.
    pub(crate) fn arm(&self, dir: &Path) {
        let program = |name: &str| self.marks.path().join(name).display().to_string();
        let (filter, other) = (program("filter"), program("other"));
        for (key, value) in [
            ("filter.x.clean", &filter),
            ("filter.x.smudge", &filter),
            ("filter.y.process", &other),
            ("core.fsmonitor", &other),
            ("diff.external", &other),
            ("diff.x.command", &other),
            ("diff.x.textconv", &filter),
            ("gpg.program", &other),
            ("log.showSignature", &"true".to_owned()),
            ("diff.submodule", &"diff".to_owned()),
            ("status.submoduleSummary", &"true".to_owned()),
        ] {
            run(dir, &["config", key, value]);
        }
    }

    /// Settings only count for files with these attributes.
    pub(crate) fn mark_files(dir: &Path) {
        let text = "*.txt filter=x diff=x\n*.bin filter=y\n";
        fs::write(dir.join(".gitattributes"), text).unwrap();
    }

    pub(crate) fn sprung(&self) -> Option<String> {
        fs::read_to_string(self.marks.path().join("started")).ok()
    }
}

/// A project with one repository inside it, and another one in that.
fn project(base: &Path, trap: &Trap) -> PathBuf {
    let root = base.join("shop");
    for dir in ["vendor/deep", "vendor", ""] {
        let dir = root.join(dir);
        fs::create_dir_all(&dir).unwrap();
        Trap::mark_files(&dir);
        repository(&dir);
    }
    for dir in ["vendor/deep", "vendor"] {
        trap.arm(&root.join(dir));
    }
    root
}

/// The same size: Git has to read such a file to tell.
fn edit(root: &Path) {
    for dir in ["vendor/deep", "vendor"] {
        fs::write(root.join(dir).join("lib.txt"), "two\n").unwrap();
    }
}

#[tokio::test]
async fn looking_at_a_project_starts_no_program_of_a_repository_inside_it() {
    let (temp, trap) = (tempfile::tempdir().unwrap(), Trap::new());
    let root = project(&temp.path().canonicalize().unwrap(), &trap);
    edit(&root);
    fs::write(root.join("own.txt"), "new\n").unwrap();
    // The edits in there still have a name.
    let status = tools::git(&root, false).await.unwrap()["text"].to_string();
    assert!(status.contains(" M vendor/\\n"), "{status}");
    assert!(status.contains("?? own.txt"), "{status}");
    let diff = tools::git(&root, true).await.unwrap()["text"].to_string();
    assert!(diff.contains("vendor/ 안에 있는"), "{diff}");
    assert_eq!(devtools::changed_inside(&root).await.unwrap(), ["vendor"]);
    assert_eq!(undo::unsaved(&root).await.unwrap(), 2);
    let before = devtools::fingerprint(&root).await.unwrap();
    fs::write(root.join("vendor/other.js"), "x\n").unwrap();
    // A folder of its own counts once, whatever changes in it.
    assert_eq!(devtools::fingerprint(&root).await.unwrap(), before);

    // Even a program of the project itself is only named in its settings.
    trap.arm(&root);
    fs::write(root.join("lib.txt"), "two\n").unwrap();
    let diff = tools::git(&root, true).await.unwrap()["text"].to_string();
    assert!(diff.contains("+two"), "{diff}");
    assert!(tools::git(&root, false).await.is_ok());
    assert_eq!(undo::unsaved(&root).await.unwrap(), 3);
    assert_eq!(trap.sprung(), None);

    // The project refers to another commit of it now.
    let clean = ["-c", "filter.x.clean=", "-c", "core.fsmonitor=false"];
    let sign = ["-c", "core.hooksPath=/dev/null"];
    for args in [&["add", "-A"][..], &["commit", "-qm", "two"]] {
        run(
            &root.join("vendor"),
            &[&clean[..], &sign[..], args].concat(),
        );
    }
    let diff = tools::git(&root, true).await.unwrap()["text"].to_string();
    assert!(diff.contains("+Subproject commit"), "{diff}");
    let log = ["log", "-p", "--", "."];
    assert!(tools::git_bytes(&root, &log, 1 << 20).await.is_ok());
    assert_eq!(trap.sprung(), None);
}

#[tokio::test]
async fn a_step_beside_such_a_repository_can_be_undone() {
    let (temp, trap) = (tempfile::tempdir().unwrap(), Trap::new());
    let base = temp.path().canonicalize().unwrap();
    let root = project(&base, &trap);
    let store = base.join("data/rooms.json");
    fs::create_dir(base.join("data")).unwrap();
    let before = undo::snapshot(&root).await;
    edit(&root);
    fs::write(root.join("lib.txt"), "two\n").unwrap();
    let touched = undo::Touched::default();
    let (record, _) = undo::finish(before, &root, &root, &store, &touched)
        .await
        .unwrap();
    let plan = undo::plan(&store, &[record.row], false).await.unwrap();
    let names: Vec<_> = plan.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(names, ["lib.txt", "vendor/deep/lib.txt", "vendor/lib.txt"]);
    let data = store.parent().unwrap();
    let done = undo::apply(&root, data, true, plan, json!({"kind":"undo"})).await;
    done.unwrap().close().await;
    for dir in ["", "vendor", "vendor/deep"] {
        let text = fs::read_to_string(root.join(dir).join("lib.txt")).unwrap();
        assert_eq!(text, "one\n", "{dir}");
    }
    assert_eq!(trap.sprung(), None);
}

#[test]
fn a_caller_can_be_stricter_but_never_more_generous() {
    let made = |args: &[&str]| complete(args)[SETTINGS.len()..].join(" ");
    let plain = "--ignore-submodules=dirty --submodule=short --no-ext-diff --no-textconv";
    assert_eq!(
        made(&["-c", "a.b=c", "diff", "--ignore-submodules=all", "HEAD"]),
        format!("-c a.b=c diff {plain} --ignore-submodules=all HEAD")
    );
    assert_eq!(
        made(&[
            "diff",
            "--ext-diff",
            "--submodule=diff",
            "--ignore-submodules=none",
            "HEAD",
            "--",
            "--textconv"
        ]),
        format!("diff {plain} HEAD -- --textconv")
    );
    assert_eq!(
        made(&["status", "-z"]),
        "status --ignore-submodules=dirty -z"
    );
    // The name of a file is not a command.
    assert_eq!(made(&["ls-files", "--", "diff"]), "ls-files -- diff");
    assert_eq!(made(&["--literal-pathspecs"]), "--literal-pathspecs");
}

/// The sources of the app without their tests.
fn sources(dir: &Path, all: &mut BTreeMap<String, String>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.strip_prefix(&root).unwrap().display().to_string();
        if path.is_dir() {
            sources(&path, all);
        } else if name.ends_with(".rs") && !name.contains("tests") && !name.contains("agent_checks")
        {
            let text = fs::read_to_string(&path).unwrap();
            let tests = text.match_indices("\n#[cfg(test)]\n").find(|(at, mark)| {
                let next = text[at + mark.len()..].lines().next().unwrap_or_default();
                next.contains("mod ") && next.ends_with('{')
            });
            let end = tests.map_or(text.len(), |(at, _)| at);
            all.insert(name, text[..end].to_owned());
        }
    }
}

/// Whether the word is an argument of Git: an option, a list of paths or a
/// variable of that kind follows, or it goes into a list of arguments.
fn argument(before: &str, after: &str) -> bool {
    let after = after.trim_start_matches([',', ' ', ']', ')']);
    let other = after.starts_with("\"--json\"") || before.ends_with("\"worktree\", ");
    let first = before.ends_with("args.push(") || before.ends_with("safecrlf=false\", ");
    !other && (first || after.starts_with("\"-") || after.starts_with("&list"))
}

// Whoever adds a place here has to send its arguments through `complete`, and
// has to know what a command that writes does with a repository inside the
// project: `add` with a path that covers one starts a status in there, and so
// does every `stash`. No option prevents that.
#[test]
fn every_start_of_git_and_every_look_at_the_files_is_known() {
    let mut all = BTreeMap::new();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    sources(&src, &mut all);
    let (mut starts, mut looks) = (Vec::new(), Vec::new());
    for (name, code) in &all {
        let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let start = [
            "locate(\"git\")",
            "command(\"git\")",
            "account, \"git\")",
            "new(\"git\")",
            "vec![\"git\",",
        ];
        if start.iter().any(|start| code.contains(start)) {
            starts.push(name.as_str());
        }
        let mut found: Vec<_> = [
            "add",
            "checkout",
            "diff",
            "diff-files",
            "diff-index",
            "merge",
            "stash",
            "status",
        ]
        .into_iter()
        .filter(|word| {
            let word = format!("\"{word}\"");
            let mut places = code.match_indices(&word);
            places.any(|(at, _)| argument(&code[..at], &code[at + word.len()..]))
        })
        .collect();
        if !found.is_empty() {
            found.insert(0, name);
            looks.push(found.join(" "));
        }
    }
    let expected = [
        "isolation.rs",
        // Only asks where Git is.
        "studio/classic/devtools.rs",
        // These end in `publish::exec`.
        "studio/classic/devtools/github_read.rs",
        "studio/classic/devtools/publish.rs",
        "studio/classic/devtools/publish/agent.rs",
        // The commands of a reviewer: a list of allowed options, all of them
        // without a look at the repositories inside.
        "studio/classic/workflow/lab.rs",
        "terminal/agent/verification.rs",
        "tools.rs",
        // Only asks where Git is.
        "undo/verification.rs",
    ];
    assert_eq!(starts, expected, "a new place starts Git");
    let expected = [
        "file_rule/known.rs diff",
        "isolation.rs status",
        // Only names that the app chose, never a repository.
        "isolation/arrival.rs checkout",
        "isolation/capture.rs add diff-files",
        "isolation/dependencies.rs diff",
        "isolation/removal.rs diff",
        "review_cli.rs diff",
        "studio/classic/devtools/git.rs diff status",
        // Only names that the user chose for a commit.
        "studio/classic/devtools/publish/intent.rs add status",
        "studio/classic/devtools/revision.rs diff status",
        "studio/classic/projects/files.rs status",
        "studio/classic/workflow/checks/review/impact.rs diff",
        "studio/classic/workflow/lab.rs add",
        "studio/dispatch/facts.rs diff status",
        // What a reviewer may ask for, not a call.
        "terminal/agent/options.rs diff",
        "tools.rs diff status",
        "undo/listing.rs status",
        "undo/snapshot.rs diff",
        "undo/verification/history.rs diff status",
        // Builds a project for tests.
        "undo/verification/inner.rs add",
    ];
    assert_eq!(looks, expected, "a new place looks at the files");
}
