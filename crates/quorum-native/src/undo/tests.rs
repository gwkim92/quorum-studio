use super::*;
use std::{fs, path::PathBuf, process::Command};

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("shop");
        let data = root.with_file_name("data");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir(&root).unwrap();
        let repo = Self {
            _dir: dir,
            root,
            store: data.join("rooms.json"),
        };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn committed(files: &[(&str, &str)]) -> Self {
        let repo = Self::new();
        for (path, text) in files {
            repo.write(path, text);
        }
        repo.commit("start");
        repo
    }

    fn git(&self, args: &[&str]) {
        self.git_in("", args);
    }

    fn git_in(&self, folder: &str, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(self.root.join(folder))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-qm", message]);
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A repository of its own inside the project, with one commit.
    fn nest(&self, folder: &str) {
        self.write(&format!("{folder}/lib.js"), "lib\n");
        self.write(&format!("{folder}/.gitignore"), "*.log\n.env\n");
        self.git_in(folder, &["init", "-q", "-b", "main"]);
        self.git_in(folder, &["add", "-A"]);
        self.git_in(folder, &["commit", "-qm", "lib"]);
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root.join(path)).ok()
    }

    /// Every file with its content, as the folders spell its name.
    fn tree(&self) -> BTreeMap<String, String> {
        fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() && entry.file_name() != ".git" {
                    walk(root, &path, found);
                } else if path.is_file() {
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                    found.insert(name.to_owned(), fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut found = BTreeMap::new();
        walk(&self.root, &self.root, &mut found);
        found
    }

    /// One writing step. `named` are the files its tools reported.
    async fn step(&self, named: &[&str], work: impl FnOnce(&Self)) -> Value {
        let before = snapshot(&self.root).await;
        work(self);
        let touched = Touched::default();
        for path in named {
            touched.observe(
                "claude",
                None,
                &json!({"type":"assistant","message":{"content":[
                    {"type":"tool_use","name":"Edit","input":{"file_path":self.root.join(path)}}]}}),
            );
        }
        finish(before, &self.root, &self.root, &self.store, &touched)
            .await
            .unwrap()
            .0
            .row
    }

    async fn begin(&self, records: &[Value], redo: bool, paths: &[&str]) -> Result<Applied> {
        let mut plan = plan(&self.store, records, redo).await?;
        plan.retain(|file| paths.is_empty() || paths.contains(&file.path.as_str()));
        let data = self.store.parent().unwrap();
        apply(&self.root, data, true, plan, json!({"kind":"undo"})).await
    }

    /// Returns the folder with the replaced versions.
    async fn undo(&self, records: &[Value], redo: bool, paths: &[&str]) -> Result<PathBuf> {
        let done = self.begin(records, redo, paths).await?;
        let place = self
            .store
            .with_file_name(done.recovery().unwrap_or_default());
        done.close().await;
        Ok(place)
    }
}

fn change<'a>(record: &'a Value, path: &str) -> &'a Value {
    record["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == path)
        .unwrap_or(&Value::Null)
}

fn names(rows: &Value) -> Vec<&str> {
    let rows = rows.as_array().map_or(&[][..], Vec::as_slice);
    rows.iter().filter_map(|row| row["path"].as_str()).collect()
}

/// A folder made on macOS can hold names whose letters are written as parts.
/// Git joins them, so the edit of the agent did not count as its own and the
/// same file was listed a second time as one without a copy.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_name_written_in_parts_is_the_file_git_writes_as_one() {
    let parts = "docs/\u{1112}\u{116a}\u{11ab}\u{1107}\u{116e}\u{11af}.md";
    let added = "docs/cafe\u{301} [1].md";
    let repo = Repo::committed(&[(parts, "7\n"), (".gitignore", "*.log\n")]);
    let log = "\u{1112}\u{116a}\u{11ab}.log";
    let record = repo
        .step(&[parts, added, log], |repo| {
            repo.write(parts, "5\n");
            repo.write(added, "new\n");
            repo.write(log, "aside\n");
        })
        .await;
    assert_eq!(
        names(&record["changes"]),
        ["docs/caf\u{e9} [1].md", "docs/\u{d658}\u{bd88}.md"]
    );
    for row in record["changes"].as_array().unwrap() {
        assert_eq!(row["touched"], true, "{row}");
    }
    assert_eq!(names(&record["unrecorded"]).len(), 1, "{record}");
}

#[tokio::test]
async fn the_versions_of_a_step_wait_until_they_can_be_written() {
    let repo = Repo::committed(&[("a.js", "one\n")]);
    let data = repo.store.parent().unwrap();
    let allow = |mode| fs::set_permissions(data, fs::Permissions::from_mode(mode)).unwrap();
    let before = snapshot(&repo.root).await;
    repo.write("a.js", "two\n");
    allow(0o500);
    let touched = Touched::default();
    let ended = finish(before, &repo.root, &repo.root, &repo.store, &touched).await;
    let (record, _) = ended.unwrap();
    assert!(!record.complete());
    assert!(record.save(&repo.store).is_err());
    allow(0o700);
    // The rooms can still fail to be saved right after that.
    for _ in 0..2 {
        record.save(&repo.store).unwrap();
    }
    repo.undo(&[record.row], false, &[]).await.unwrap();
    assert_eq!(repo.read("a.js").as_deref(), Some("one\n"));
}

#[tokio::test]
async fn one_file_goes_back_to_the_moment_before_the_step_and_not_to_the_commit() {
    let repo = Repo::committed(&[("a.js", "committed\n"), ("b.js", "b\n")]);
    repo.write("a.js", "my unsaved work\n");
    let record = repo
        .step(&["a.js", "b.js"], |repo| {
            repo.write("a.js", "agent\n");
            repo.write("b.js", "agent\n");
        })
        .await;
    let records = [record];
    let recovery = repo.undo(&records, false, &["a.js"]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "my unsaved work\n");
    assert_eq!(repo.read("b.js").unwrap(), "agent\n");
    // What the restore replaced is still there.
    let copy = recovery.join("a.js");
    assert_eq!(fs::read_to_string(copy).unwrap(), "agent\n");
}

#[tokio::test]
async fn a_later_edit_stops_the_whole_restore_before_anything_is_written() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("b.js", "b\n")]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.write("a.js", "agent\n");
            repo.write("b.js", "agent\n");
        })
        .await;
    repo.write("b.js", "mine\n");
    assert_eq!(repo.undo(&[record], false, &[]).await.err(), Some(CONFLICT));
    assert_eq!(repo.read("a.js").unwrap(), "agent\n");
    assert_eq!(repo.read("b.js").unwrap(), "mine\n");
}

#[tokio::test]
async fn an_undo_that_cannot_write_one_file_changes_none() {
    let files = [("a.js", "a\n"), ("locked/b.js", "b\n"), ("z.js", "z\n")];
    let repo = Repo::committed(&files);
    let paths = files.map(|(path, _)| path);
    let record = repo
        .step(&paths, |repo| {
            for path in paths {
                repo.write(path, "agent\n");
            }
        })
        .await;
    let mode = |mode| {
        let locked = repo.root.join("locked");
        fs::set_permissions(locked, fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o555);
    let refused = repo.undo(std::slice::from_ref(&record), false, &[]).await;
    mode(0o755);
    assert_eq!(refused, Err("UNDO_WRITE"));
    for path in paths {
        assert_eq!(repo.read(path).unwrap(), "agent\n", "{path}");
    }
    repo.undo(&[record], false, &[]).await.unwrap();
    for (path, text) in files {
        assert_eq!(repo.read(path).unwrap(), text, "{path}");
    }
}

#[tokio::test]
async fn files_that_are_back_already_do_not_stop_the_others() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("b.js", "b\n")]);
    let record = repo
        .step(&["a.js", "b.js", "new.js"], |repo| {
            for path in ["a.js", "b.js", "new.js"] {
                repo.write(path, "agent\n");
            }
        })
        .await;
    repo.write("a.js", "a\n");
    fs::remove_file(repo.root.join("new.js")).unwrap();
    let records = [record];
    let files = plan(&repo.store, &records, false).await.unwrap();
    assert!(!files.iter().any(|file| file.changed_since(&repo.root)));
    let done = repo.begin(&records, false, &[]).await.unwrap();
    // All three count as undone, but only one was written.
    assert_eq!(done.files.len(), 3);
    done.close().await;
    assert_eq!(repo.read("a.js").unwrap(), "a\n");
    assert_eq!(repo.read("b.js").unwrap(), "b\n");
    assert_eq!(repo.read("new.js"), None);
}

#[tokio::test]
async fn unfinished_files_are_told_apart_from_later_work_of_the_user() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("b.js", "b\n"), ("gone.js", "g\n")]);
    repo.write("a.js", "my unsaved work\n");
    let paths = ["a.js", "b.js", "gone.js", "new.js"];
    let first = repo
        .step(&paths, |repo| {
            for path in ["a.js", "b.js", "new.js"] {
                repo.write(path, "half\n");
            }
        })
        .await;
    let second = repo
        .step(&paths, |repo| {
            repo.write("a.js", "half of it\n");
            fs::remove_file(repo.root.join("gone.js")).unwrap();
        })
        .await;
    // Since then the user went on with one of them.
    repo.write("b.js", "mine now\n");
    let records = [second, first];
    let found = earlier(&repo.root, &repo.store, &records).await.unwrap();
    assert_eq!(found.names, ["a.js", "gone.js", "new.js"]);
    let folder = found.folder.unwrap();
    let before = |path: &str| fs::read_to_string(folder.path().join(path)).ok();
    assert_eq!(before("a.js").unwrap(), "my unsaved work\n");
    assert_eq!(before("gone.js").unwrap(), "g\n");
    assert_eq!(before("new.js"), None);
    assert_eq!(repo.read("a.js").unwrap(), "half of it\n");
}

#[tokio::test]
async fn files_that_no_tool_touched_are_told_apart() {
    let repo = Repo::committed(&[
        ("a.js", "a\n"),
        ("notes.md", "n\n"),
        ("package.json", "{}\n"),
    ]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.write("a.js", "agent\nmore\n");
            repo.write("notes.md", "mine\n");
        })
        .await;
    assert_eq!(change(&record, "a.js")["touched"], true);
    assert_eq!(change(&record, "a.js")["added"], 2);
    assert_eq!(change(&record, "a.js")["removed"], 1);
    assert_eq!(change(&record, "notes.md")["touched"], false);
    assert_eq!(record["attributed"], true);

    // Without any reported tool call nothing is claimed.
    let record = repo.step(&[], |repo| repo.write("a.js", "x\n")).await;
    assert!(change(&record, "a.js")["touched"].is_null());
    assert_eq!(record["attributed"], false);
}

#[tokio::test]
async fn a_commit_during_the_step_hides_nothing_and_undo_still_works() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("b.js", "b\n")]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.write("a.js", "agent\n");
            repo.git(&["add", "a.js"]);
            repo.git(&["commit", "-qm", "Agent commit"]);
        })
        .await;
    assert_eq!(names(&record["changes"]), ["a.js"]);
    assert_eq!(change(&record, "a.js")["committed"], true);
    assert_eq!(record["commits"][0]["subject"], "Agent commit");
    repo.undo(std::slice::from_ref(&record), false, &[])
        .await
        .unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "a\n");
}

#[tokio::test]
async fn only_the_last_version_of_an_amended_commit_counts() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("b.js", "b\n")]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.write("a.js", "agent\n");
            repo.git(&["commit", "-qam", "First version"]);
            repo.git(&["commit", "-q", "--amend", "-m", "Agent commit"]);
        })
        .await;
    let commits = record["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0]["subject"], "Agent commit");
}

#[tokio::test]
async fn files_that_git_brought_along_are_not_the_step_s_work() {
    let repo = Repo::committed(&[("a.js", "a\n"), ("shared.js", "old\n")]);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("shared.js", "from the other branch\n");
    repo.commit("other work");
    repo.git(&["checkout", "-q", "main"]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.git(&["merge", "-q", "--ff-only", "other"]);
            repo.write("a.js", "agent\n");
        })
        .await;
    assert_eq!(names(&record["changes"]), ["a.js"]);
    assert!(record["commits"].is_null());
}

#[tokio::test]
async fn unsaved_work_that_a_reset_removed_can_be_restored() {
    let repo = Repo::committed(&[("a.js", "a\n")]);
    repo.write("a.js", "my unsaved work\n");
    let record = repo
        .step(&[], |repo| repo.git(&["reset", "-q", "--hard"]))
        .await;
    repo.undo(&[record], false, &[]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "my unsaved work\n");
}

#[tokio::test]
async fn dotfiles_are_recorded_and_only_secrets_stay_out_by_name() {
    let repo = Repo::committed(&[
        (".gitignore", "dist/\nlocal.env\n"),
        (".github/workflows/ci.yml", "on: push\n"),
        (".env", "KEY=old\n"),
    ]);
    repo.write("local.env", "TOKEN=old\n");
    let record = repo
        .step(&[], |repo| {
            repo.write(".gitignore", "dist/\nlocal.env\n*.log\n");
            repo.write(".github/workflows/ci.yml", "on: pull_request\n");
            repo.write(".env", "KEY=changed\n");
            repo.write("local.env", "TOKEN=changed\n");
        })
        .await;
    assert_eq!(
        names(&record["changes"]),
        [".github/workflows/ci.yml", ".gitignore"]
    );
    assert_eq!(
        change(&record, ".github/workflows/ci.yml")["sensitive"],
        true
    );
    assert_eq!(names(&record["unrecorded"]), [".env", "local.env"]);
    assert_eq!(record["skipped"], 2);
    assert_eq!(record["groups"][0]["label"], "비밀 파일");
    let stored = fs::read_to_string(
        repo.store
            .with_file_name(format!("undo-{}.json", record["id"].as_str().unwrap())),
    )
    .unwrap();
    assert!(!stored.contains(".env"));
    repo.undo(&[record], false, &[]).await.unwrap();
    assert_eq!(repo.read(".gitignore").unwrap(), "dist/\nlocal.env\n");
}

fn stored(repo: &Repo, record: &Value) -> PathBuf {
    let name = format!("undo-{}.json", record["id"].as_str().unwrap());
    repo.store.with_file_name(name)
}

#[tokio::test]
async fn a_file_that_is_only_in_the_index_counts_as_new() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let repo = Repo::committed(&[("site/.npmrc", "registry=one\n"), ("a.js", "a\n")]);
    let staged = [".npmrc", "prod.tfvars", ".tool/state.json", "b.js"];
    for name in staged {
        repo.write(name, "token-one\n");
    }
    repo.git(&["add", ".npmrc", ".tool/state.json", "b.js"]);
    repo.git(&["add", "--intent-to-add", "prod.tfvars"]);
    let record = repo
        .step(&staged, |repo| {
            for name in staged {
                repo.write(name, "token-two\n");
            }
            repo.write("site/.npmrc", "registry=two\n");
        })
        .await;
    assert_eq!(names(&record["unrecorded"]), [".npmrc", "prod.tfvars"]);
    let hidden = record["unrecorded"].as_array().unwrap();
    assert!(hidden.iter().all(|row| row["hidden"] == true));
    let recorded = [".tool/state.json", "b.js", "site/.npmrc"];
    assert_eq!(names(&record["changes"]), recorded);
    // The answer stays with the change, for whoever shows it later.
    let answers = recorded.map(|name| change(&record, name)["known"].clone());
    assert_eq!(answers, [json!(false), Value::Null, json!(true)]);
    let new = &change(&record, ".tool/state.json")["reason"];
    assert_eq!(new, "unfamiliar");
    let text = fs::read_to_string(stored(&repo, &record)).unwrap();
    assert!(!text.contains("\".npmrc\"") && !text.contains("tfvars"));
    // Only the two files that anybody may see.
    assert_eq!(text.matches(&STANDARD.encode("token-two\n")).count(), 2);

    // What the history has can be compared, given to a reviewer and undone.
    let plan = plan(&repo.store, std::slice::from_ref(&record), false);
    let plan = plan.await.unwrap();
    assert!(plan.iter().all(Restore::readable));
    let files = review_files(&repo.store, &record, &[0, 1, 2]).unwrap();
    let files: Vec<_> = files.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(files, recorded);
    repo.undo(&[record], false, &["site/.npmrc"]).await.unwrap();
    assert_eq!(repo.read("site/.npmrc").unwrap(), "registry=one\n");
}

#[tokio::test]
async fn a_record_that_does_not_tell_keeps_a_possible_secret_to_itself() {
    let repo = Repo::committed(&[("a.js", "a\n"), (".npmrc", "one\n"), (".tool/x", "x\n")]);
    let work = |repo: &Repo| {
        for name in ["a.js", ".npmrc", ".tool/x"] {
            repo.write(name, "two\n");
        }
    };
    let mut record = repo.step(&[], work).await;
    // Written before the app asked the history.
    for row in record["changes"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("known");
    }
    let records = [record];
    let told = plan(&repo.store, &records, false).await.unwrap();
    let told: Vec<_> = told
        .iter()
        .map(|f| (f.path.as_str(), f.readable()))
        .collect();
    assert_eq!(told, [(".npmrc", false), (".tool/x", true), ("a.js", true)]);
    let shown = |index: usize| preview(&repo.store, &records[0], index, false);
    assert_eq!(shown(0), Err("SOURCE_UNAVAILABLE"));
    assert!(shown(1).is_ok());
    let files = review_files(&repo.store, &records[0], &[0, 1, 2]).unwrap();
    assert_eq!(files.len(), 2);
    // Nobody sees the bytes on their way back to their own place.
    repo.undo(&records, false, &[]).await.unwrap();
    assert_eq!(repo.read(".npmrc").unwrap(), "one\n");
}

#[tokio::test]
async fn a_restore_is_partial_only_when_this_step_changed_something_it_cannot_restore() {
    let repo = Repo::committed(&[("a.js", "a\n"), (".env", "KEY=1\n")]);
    let record = repo.step(&["a.js"], |repo| repo.write("a.js", "b\n")).await;
    assert_eq!(record["skipped"], 0);
    assert!(record["unrecorded"].is_null() && record["groups"].is_null());
}

#[tokio::test]
async fn steps_of_one_run_unwind_together_and_come_back_together() {
    let repo = Repo::committed(&[("a.js", "one\n"), ("old/b.js", "b\n")]);
    let first = repo
        .step(&["a.js"], |repo| repo.write("a.js", "two\n"))
        .await;
    let second = repo
        .step(&["a.js", "old"], |repo| {
            repo.write("a.js", "three\n");
            repo.write("new.js", "new\n");
            fs::remove_dir_all(repo.root.join("old")).unwrap();
        })
        .await;
    let mut records = [second, first];
    repo.undo(&records, false, &[]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "one\n");
    assert_eq!(repo.read("old/b.js").unwrap(), "b\n");
    assert_eq!(repo.read("new.js"), None);
    for row in records
        .iter_mut()
        .flat_map(|r| r["changes"].as_array_mut().unwrap())
    {
        row["undone"] = json!(true);
    }
    repo.undo(&records, true, &[]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "three\n");
    assert_eq!(repo.read("old/b.js"), None);
    assert_eq!(repo.read("new.js").unwrap(), "new\n");
}

/// The usual macOS volume finds a file under every spelling of its name.
#[tokio::test]
async fn a_name_that_only_changed_its_spelling_goes_back_and_forth() {
    type Work = fn(&Repo);
    let layouts: [(&str, Work); 6] = [
        ("renamed where Git minds the case", |repo| {
            repo.git(&["config", "core.ignorecase", "false"]);
            let place = |name: &str| repo.root.join(name);
            fs::rename(place("src/button.js"), place("src/Button.js")).unwrap();
        }),
        ("renamed", |repo| {
            repo.git(&["mv", "src/button.js", "src/Button.js"]);
        }),
        ("renamed and edited", |repo| {
            repo.git(&["mv", "src/button.js", "src/Button.js"]);
            repo.write("src/Button.js", "agent\n");
        }),
        ("renamed for Git alone", |repo| {
            repo.git(&["rm", "-q", "--cached", "src/button.js"]);
            let id = "5626abf0f72e58d7a153368ba57db4c673c0e171";
            let entry = format!("100644,{id},Src/button.js");
            repo.git(&["update-index", "--add", "--cacheinfo", &entry]);
            repo.write("Src/button.js", "agent\n");
        }),
        ("never committed", |repo| {
            let place = |name: &str| repo.root.join(name);
            fs::rename(place("draft.md"), place("Draft.md")).unwrap();
        }),
        ("the folder", |repo| {
            repo.git(&["mv", "src", "between"]);
            repo.git(&["mv", "between", "Src"]);
            repo.write("Src/deep/page.js", "agent\n");
            repo.write("Src/new.js", "agent\n");
        }),
    ];
    for (layout, work) in layouts {
        let repo = Repo::committed(&[
            ("src/button.js", "one\n"),
            ("src/deep/page.js", "page\n"),
            (".gitignore", "own.txt\n"),
        ]);
        repo.write("draft.md", "my unsaved work\n");
        repo.write("src/own.txt", "mine\n");
        let before = repo.tree();
        let mut record = repo.step(&[], work).await;
        let after = repo.tree();
        let unmarked = |plan: Vec<Restore>| {
            let mut plan = plan.into_iter();
            plan.all(|file| !file.changed_since(&repo.root))
        };
        for redo in [false, true] {
            let records = std::slice::from_ref(&record);
            let plan = plan(&repo.store, records, redo).await.unwrap();
            assert!(unmarked(plan), "{layout}, {redo}");
            let done = repo.undo(records, redo, &[]).await;
            assert!(done.is_ok(), "{layout}, {redo}: {done:?}");
            if redo && layout == "renamed for Git alone" {
                // No record says that the folder kept its old name.
                assert_eq!(repo.read("Src/button.js").unwrap(), "agent\n");
            } else {
                let expected = if redo { &after } else { &before };
                assert_eq!(&repo.tree(), expected, "{layout}, {redo}");
            }
            for change in record["changes"].as_array_mut().unwrap() {
                change["undone"] = json!(!redo);
            }
        }
    }
}

#[tokio::test]
async fn one_file_with_two_rows_is_never_split_or_taken_from_the_user() {
    let repo = Repo::committed(&[("src/button.js", "one\n")]);
    let work = |repo: &Repo| {
        repo.git(&["mv", "src/button.js", "src/Button.js"]);
        repo.write("src/Button.js", "agent\n");
    };
    let records = [repo.step(&[], work).await];
    let both = ["src/Button.js", "src/button.js"];
    let one = repo.read("SRC/button.js").is_some();
    for path in &both {
        let plan = plan(&repo.store, &records, false).await.unwrap();
        let picked = pick(plan, &repo.root, |file| file.path == *path);
        let picked: Vec<_> = picked.iter().map(|file| file.path.as_str()).collect();
        let alone = std::slice::from_ref(path);
        assert_eq!(picked, if one { &both[..] } else { alone });
    }
    // The user went on with the file since then.
    repo.write("src/Button.js", "mine\n");
    assert_eq!(repo.undo(&records, false, &[]).await, Err(CONFLICT));
    assert_eq!(repo.read("src/Button.js").unwrap(), "mine\n");
    // Or brought the earlier one back without the app.
    fs::remove_file(repo.root.join("src/Button.js")).unwrap();
    repo.write("src/button.js", "one\n");
    let before = repo.tree();
    let plan = plan(&repo.store, &records, false).await.unwrap();
    assert!(!plan.iter().any(|file| file.changed_since(&repo.root)));
    repo.undo(&records, false, &[]).await.unwrap();
    assert_eq!(repo.tree(), before);
}

#[tokio::test]
async fn the_commit_of_a_run_holds_what_the_run_left() {
    let repo = Repo::committed(&[("src/button.js", "one\n"), ("old/a.js", "a\n")]);
    repo.git(&["config", "core.ignorecase", "false"]);
    let work = |repo: &Repo| {
        let place = |name: &str| repo.root.join(name);
        fs::rename(place("src/button.js"), place("src/Button.js")).unwrap();
        fs::remove_dir_all(place("old")).unwrap();
    };
    let record = repo.step(&[], work).await;
    assert_eq!(
        names(&record["changes"]),
        ["old/a.js", "src/Button.js", "src/button.js"]
    );
    let mut identity = String::new();
    for args in [
        &["rev-parse", "HEAD"][..],
        &["rev-parse", "--abbrev-ref", "HEAD"],
        &["ls-files", "--stage", "-z"],
    ] {
        let part = listing::git(&repo.root, args).await.unwrap();
        identity += &String::from_utf8(part).unwrap();
    }
    let verify = || verify_parent(&repo.root, &repo.store, &record, &identity);
    assert_eq!(verify(), Ok(()));
    repo.write("src/Button.js", "mine\n");
    assert_eq!(verify(), Err(CONFLICT));
}

#[tokio::test]
async fn an_edit_between_two_steps_is_never_skipped_over() {
    let repo = Repo::committed(&[("a.js", "one\n")]);
    let first = repo.step(&[], |repo| repo.write("a.js", "two\n")).await;
    repo.write("a.js", "mine\n");
    let second = repo.step(&[], |repo| repo.write("a.js", "three\n")).await;
    let records = [second, first];
    assert_eq!(repo.undo(&records, false, &[]).await.err(), Some(CONFLICT));
    assert_eq!(repo.read("a.js").unwrap(), "three\n");
    // The newest step alone is safe.
    repo.undo(&records[..1], false, &[]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "mine\n");
}

#[tokio::test]
async fn a_project_without_a_commit_and_unusual_names_work() {
    let repo = Repo::new();
    repo.write("한글 파일.md", "처음\n");
    let record = repo
        .step(&[], |repo| {
            repo.write("한글 파일.md", "바뀜\n");
            repo.write("새 폴더/a b.txt", "x\n");
        })
        .await;
    assert_eq!(record["changes"].as_array().unwrap().len(), 2);
    repo.undo(&[record], false, &[]).await.unwrap();
    assert_eq!(repo.read("한글 파일.md").unwrap(), "처음\n");
    assert_eq!(repo.read("새 폴더/a b.txt"), None);
}

#[tokio::test]
async fn the_shown_diff_is_what_the_restore_takes_back() {
    let repo = Repo::committed(&[("a.js", "committed\n")]);
    repo.write("a.js", "mine\n");
    let record = repo.step(&[], |repo| repo.write("a.js", "agent\n")).await;
    repo.commit("later");
    let plan = plan(&repo.store, &[record], false).await.unwrap();
    assert_eq!(
        plan[0].diff_from(&plan[0]).unwrap(),
        "--- a/a.js\n+++ b/a.js\n@@ -1,1 +1,1 @@\n-mine\n+agent\n"
    );
    assert!(!plan[0].changed_since(&repo.root));
    repo.write("a.js", "later\n");
    assert!(plan[0].changed_since(&repo.root));
}

#[tokio::test]
async fn the_shown_diff_says_when_only_the_mode_changed() {
    let repo = Repo::committed(&[("run.sh", "echo\n")]);
    let program = fs::Permissions::from_mode(0o755);
    let work = |repo: &Repo| fs::set_permissions(repo.root.join("run.sh"), program).unwrap();
    let record = repo.step(&[], work).await;
    let plan = plan(&repo.store, &[record], false).await.unwrap();
    assert_eq!(
        plan[0].diff_from(&plan[0]).unwrap(),
        "old mode 100644\nnew mode 100755\n--- a/run.sh\n+++ b/run.sh\n"
    );
}

#[tokio::test]
async fn too_many_changes_keep_the_agent_s_files_and_name_the_rest() {
    let repo = Repo::committed(&[("a.js", "a\n")]);
    let record = repo
        .step(&["zz.bin"], |repo| {
            for n in 0..260 {
                repo.write(&format!("gen/{n:03}.txt"), "x\n");
            }
            repo.write("zz.bin", "agent\n");
        })
        .await;
    assert_eq!(record["changes"].as_array().unwrap().len(), 250);
    assert_eq!(change(&record, "zz.bin")["touched"], true);
    assert_eq!(record["skipped"], 11);
    assert_eq!(record["unrecorded"][0]["reason"], "limit");
}

type Arrange = fn(&Repo);

#[tokio::test]
async fn edits_in_a_repository_inside_the_project_are_recorded_and_undone() {
    let layouts: [(&str, &str, Arrange); 5] = [
        ("untracked", "vendor", |repo| repo.nest("vendor")),
        ("two levels deep", "vendor/deep", |repo| {
            repo.nest("vendor");
            repo.nest("vendor/deep");
        }),
        ("known by its commit", "vendor", |repo| {
            repo.nest("vendor");
            repo.commit("add vendor");
        }),
        ("submodule", "libs/common", |repo| {
            repo.nest("../common");
            repo.git(&["submodule", "add", "-q", "../common", "libs/common"]);
            repo.commit("add libs/common");
        }),
        ("worktree of another repository", "vendor", |repo| {
            repo.nest("../common");
            let folder = repo.root.join("vendor");
            repo.git_in(
                "../common",
                &["worktree", "add", "-q", folder.to_str().unwrap(), "-b", "x"],
            );
        }),
    ];
    for (layout, folder, arrange) in layouts {
        let repo = Repo::committed(&[("a.js", "a\n")]);
        arrange(&repo);
        let [lib, new, env] = ["lib.js", "new.js", ".env"].map(|name| format!("{folder}/{name}"));
        repo.write(&lib, "my unsaved work\n");
        repo.write(&env, "KEY=1\n");
        let record = repo.step(&[&lib], |repo| repo.write("a.js", "b\n")).await;
        assert_eq!(names(&record["changes"]), ["a.js"], "{layout}");
        assert!(record["unrecorded"].is_null(), "{layout}: {record}");

        let record = repo
            .step(&[&lib], |repo| {
                repo.write(&lib, "agent\n");
                repo.write(&new, "agent\n");
                repo.write(&env, "KEY=2\n");
                repo.git_in(folder, &["add", "lib.js"]);
                repo.git_in(folder, &["commit", "-qm", "agent"]);
            })
            .await;
        assert_eq!(names(&record["changes"]), [&lib, &new], "{layout}");
        assert_eq!(change(&record, &lib)["touched"], true, "{layout}");
        assert_eq!(names(&record["unrecorded"]), [&env], "{layout}");
        repo.undo(&[record], false, &[]).await.unwrap();
        assert_eq!(repo.read(&lib).unwrap(), "my unsaved work\n", "{layout}");
        assert_eq!(repo.read(&new), None, "{layout}");
    }
}

#[tokio::test]
async fn another_worktree_of_the_project_is_not_part_of_a_step() {
    let repo = Repo::committed(&[("a.js", "a\n")]);
    repo.git(&["worktree", "add", "-q", ".claude/worktrees/x", "-b", "x"]);
    let record = repo
        .step(&["a.js"], |repo| {
            repo.write("a.js", "agent\n");
            repo.write(".claude/worktrees/x/a.js", "somebody else\n");
        })
        .await;
    assert_eq!(names(&record["changes"]), ["a.js"]);
    assert!(record["unrecorded"].is_null());

    // Unless the agent itself went there.
    let record = repo
        .step(&[".claude/worktrees/x/a.js"], |repo| {
            repo.write(".claude/worktrees/x/a.js", "agent\n");
        })
        .await;
    assert!(names(&record["changes"]).is_empty());
    assert_eq!(names(&record["unrecorded"]), [".claude/worktrees/x/a.js"]);
    assert_eq!(record["unrecorded"][0]["reason"], "repository");
}

#[tokio::test]
async fn a_repository_that_git_cannot_list_is_named_when_something_in_it_changed() {
    let layouts: [(&str, Arrange); 4] = [
        ("damaged", |repo| {
            repo.commit("add vendor");
            fs::remove_file(repo.root.join("vendor/.git/HEAD")).unwrap();
        }),
        ("a link to the project itself", |repo| {
            fs::remove_dir_all(repo.root.join("vendor/.git")).unwrap();
            let link = format!("gitdir: {}\n", repo.root.join(".git").display());
            repo.write("vendor/.git", &link);
        }),
        ("the registration of another worktree", |repo| {
            fs::remove_dir_all(repo.root.join("vendor/.git")).unwrap();
            repo.git(&["worktree", "add", "-q", "../other", "-b", "other"]);
            let link = fs::read_to_string(repo.root.join("../other/.git")).unwrap();
            repo.write("vendor/.git", &link);
        }),
        ("a repository elsewhere that ignores everything", |repo| {
            fs::remove_dir_all(repo.root.join("vendor/.git")).unwrap();
            repo.nest("../elsewhere");
            repo.write("../elsewhere/.git/info/exclude", "*\n");
            let place = repo.root.with_file_name("elsewhere").join(".git");
            repo.write("vendor/.git", &format!("gitdir: {}\n", place.display()));
        }),
    ];
    for (layout, arrange) in layouts {
        let repo = Repo::committed(&[("a.js", "a\n")]);
        repo.nest("vendor");
        repo.write("vendor/dist/kept.js", "built\n");
        arrange(&repo);
        let record = repo.step(&[], |repo| repo.write("a.js", "b\n")).await;
        assert_eq!(names(&record["changes"]), ["a.js"], "{layout}");
        assert!(record["unrecorded"].is_null(), "{layout}: {record}");

        // Such a repository may track what looks like a build result.
        let record = repo
            .step(&[], |repo| repo.write("vendor/dist/kept.js", "agent\n"))
            .await;
        assert_eq!(names(&record["unrecorded"]), ["vendor"], "{layout}");
        assert_eq!(record["groups"][0]["label"], "안에 있는 다른 Git 저장소");
    }
}

#[tokio::test]
async fn a_folder_that_cannot_be_opened_never_counts_as_unchanged() {
    let repo = Repo::committed(&[("a.js", "a\n")]);
    repo.nest("vendor");
    repo.commit("add vendor");
    fs::remove_file(repo.root.join("vendor/.git/HEAD")).unwrap();
    repo.write("vendor/dist/kept.js", "built\n");
    let dist = repo.root.join("vendor/dist");
    let allow = |mode| fs::set_permissions(&dist, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    let record = repo.step(&[], |repo| repo.write("a.js", "b\n")).await;
    allow(0o755);
    assert_eq!(names(&record["unrecorded"]), ["vendor"]);
}

#[tokio::test]
async fn a_repository_inside_the_project_starts_no_program_of_its_own() {
    let repo = Repo::committed(&[("a.js", "a\n")]);
    repo.nest("vendor");
    let mark = repo.root.with_file_name("started");
    let program = repo.root.with_file_name("program");
    fs::write(&program, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.to_str().unwrap();
    for key in [
        "core.fsmonitor",
        "core.sshCommand",
        "core.gitProxy",
        "core.alternateRefsCommand",
        "core.pager",
        "diff.external",
        "filter.x.clean",
        "filter.x.process",
        "remote.origin.uploadpack",
    ] {
        repo.git_in("vendor", &["config", key, program]);
    }
    for (key, value) in [
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ssh://example.invalid/x"),
    ] {
        repo.git_in("vendor", &["config", key, value]);
    }
    repo.write("vendor/.gitattributes", "* filter=x\n");
    let _ = fs::remove_file(&mark);
    let record = repo
        .step(&[], |repo| repo.write("vendor/lib.js", "agent\n"))
        .await;
    assert_eq!(names(&record["changes"]), ["vendor/lib.js"]);
    assert!(!mark.exists());
}

#[tokio::test]
async fn a_filter_program_of_the_project_costs_no_record_and_is_never_started() {
    // As `git lfs install --local` leaves it, on a machine without the program.
    let settings = [
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("filter.lfs.required", "true"),
    ];
    // An option cannot carry the second name.
    for (driver, own) in [("filter.x.y", Some(2)), ("filter.x=y", None)] {
        let repo = Repo::committed(&[
            (".gitattributes", "*.bin filter=lfs\n*.js filter=x.y\n"),
            ("a.bin", "pointer\n"),
            ("b.js", "b\n"),
        ]);
        let mark = repo.root.with_file_name("started");
        for (key, value) in settings {
            repo.git(&["config", key, value]);
        }
        let program = format!("touch '{}'; cat", mark.display());
        repo.git(&["config", &format!("{driver}.clean"), &program]);
        repo.write("a.bin", "my unsaved asset\n");
        repo.write("new.js", "mine\n");
        assert_eq!(unsaved(&repo.root).await.ok(), own);
        let record = repo
            .step(&["a.bin", "b.js"], |repo| {
                repo.write("a.bin", "agent\n");
                repo.write("b.js", "agent\n");
                repo.git(&["commit", "-q", "--allow-empty", "-m", "a commit in between"]);
            })
            .await;
        assert_eq!(names(&record["changes"]), ["a.bin", "b.js"], "{driver}");
        repo.undo(&[record], false, &[]).await.unwrap();
        assert_eq!(repo.read("a.bin").unwrap(), "my unsaved asset\n");
        assert_eq!(repo.read("b.js").unwrap(), "b\n");
        assert!(!mark.exists(), "{driver}");
    }
}

#[tokio::test]
async fn an_ignored_file_that_a_tool_changed_is_named() {
    let repo = Repo::committed(&[("a.js", "a\n"), (".gitignore", "local.json\ncache/\n")]);
    repo.write("local.json", "{}\n");
    repo.write("cache/state.json", "{}\n");
    repo.write("cache/other.json", "{}\n");
    let named = [
        "Local.json",
        "cache/state.json",
        "cache/other.json",
        "cache/gone.json",
    ];
    std::thread::sleep(std::time::Duration::from_millis(20));
    let record = repo
        .step(&named, |repo| {
            repo.write("local.json", "{\"a\":1}\n");
            repo.write("cache/state.json", "{\"a\":1}\n");
        })
        .await;
    assert!(names(&record["changes"]).is_empty());
    assert_eq!(
        names(&record["unrecorded"]),
        ["cache/state.json", "local.json"]
    );
    assert_eq!(record["groups"][0]["label"], "Git이 무시하는 파일");
}

/// A command changes files that no tool names, and Git does not show these.
#[tokio::test]
async fn ignored_files_that_a_command_changed_are_named() {
    let repo = Repo::committed(&[
        ("a.js", "a\n"),
        (
            ".gitignore",
            "local/\n*.local.json\nnotes.txt\nstate.db\n*.log\ntmp/\nnode_modules/\n",
        ),
    ]);
    for path in [
        "local/deep/old.json",
        "local/gone.json",
        "local/same.json",
        "local/secrets/key",
        "local/node_modules/a.js",
        "local/copy/a.js",
        "gone.local.json",
        "same.local.json",
        "notes.txt",
        "state.db",
        "server.log",
        "tmp/page.html",
        "node_modules/a.js",
        "kept/changed.txt",
        "kept/same.txt",
    ] {
        repo.write(path, "mine\n");
    }
    // Whoever works in there has a history to look at.
    repo.git_in("local/copy", &["init", "-q"]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let work = |repo: &Repo| {
        for path in [
            "a.js",
            "local/deep/old.json",
            "local/new/x.txt",
            "local/secrets/key",
            "local/node_modules/a.js",
            "local/copy/a.js",
            "new.local.json",
            "notes.txt",
            "state.db",
            "server.log",
            "tmp/page.html",
            "node_modules/a.js",
            "kept/changed.txt",
        ] {
            repo.write(path, "agent\n");
        }
        for path in ["local/gone.json", "gone.local.json"] {
            fs::remove_file(repo.root.join(path)).unwrap();
        }
        // From now on Git ignores a folder of which nothing was known.
        repo.write(".git/info/exclude", "kept/\n");
    };
    let record = repo.step(&["a.js"], work).await;
    assert_eq!(names(&record["changes"]), ["a.js"]);
    let reasons: Vec<_> = record["unrecorded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["reason"].as_str().unwrap(),
                row["path"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("secret", "local/secrets/key"),
            ("data", "state.db"),
            ("ignored", "gone.local.json"),
            ("ignored", "kept/changed.txt"),
            ("ignored", "local/deep/old.json"),
            ("ignored", "local/gone.json"),
            ("ignored", "local/new/x.txt"),
            ("ignored", "new.local.json"),
            ("ignored", "notes.txt"),
        ]
    );
    assert_eq!(record["skipped"], 9);
    // Nothing else happened to them, so the next step says nothing.
    assert_eq!(repo.step(&["a.js"], |_| {}).await["skipped"], 0);
}

#[tokio::test]
async fn installed_packages_do_not_push_out_the_name_of_a_lost_file() {
    let repo = Repo::committed(&[(".gitignore", "*.local.json\n")]);
    repo.write("config.local.json", "mine\n");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let work = |repo: &Repo| {
        for n in 0..60 {
            repo.write(&format!("node_modules/{n}/index.js"), "x\n");
        }
        repo.write("config.local.json", "agent\n");
        repo.write(".env", "KEY=1\n");
    };
    let record = repo.step(&[], work).await;
    assert_eq!(
        (&record["skipped"], &record["lost"]),
        (&json!(62), &json!(2))
    );
    let named = names(&record["unrecorded"]);
    assert_eq!(named.len(), 50);
    assert_eq!(named[..2], [".env", "config.local.json"]);
}

/// Nobody can tell whether something in a closed folder changed, unless all of
/// it is gone.
#[tokio::test]
async fn a_folder_that_cannot_be_compared_is_no_certain_change() {
    let repo = Repo::committed(&[(".gitignore", "data/\n")]);
    repo.write("data/closed/a.csv", "mine\n");
    let closed = repo.root.join("data/closed");
    let allow = |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    let record = repo.step(&[], |repo| repo.write("a.js", "new\n")).await;
    let row = &record["unrecorded"][0];
    assert_eq!(
        (&row["path"], &row["unsure"]),
        (&json!("data"), &json!(true))
    );
    assert_eq!(
        (&record["skipped"], &record["lost"]),
        (&json!(1), &json!(0))
    );
    let work = |repo: &Repo| {
        allow(0o755);
        fs::remove_dir_all(repo.root.join("data")).unwrap();
    };
    let record = repo.step(&[], work).await;
    let row = &record["unrecorded"][0];
    assert_eq!(
        (&row["path"], &row["unsure"]),
        (&json!("data"), &Value::Null)
    );
    assert_eq!(record["lost"], 1);
    // The same for a project that is in an ignored folder itself.
    repo.write("data/closed/a.csv", "mine\n");
    allow(0o000);
    let inside = Repo {
        root: repo.root.join("data"),
        store: repo.store.clone(),
        _dir: tempfile::tempdir().unwrap(),
    };
    let record = inside.step(&[], |_| {}).await;
    allow(0o755);
    assert_eq!(
        (&record["skipped"], &record["lost"]),
        (&json!(1), &json!(0))
    );
}

#[tokio::test]
async fn new_files_that_rules_from_elsewhere_hide_are_named() {
    let repo = Repo::committed(&[("src/a.js", "a\n")]);
    repo.nest("vendor/lib");
    repo.write("vendor/lib/.git/info/exclude", "new.js\n");
    let rules = repo.root.with_file_name("rules");
    fs::write(&rules, "*.gen.js\n").unwrap();
    repo.git(&["config", "core.excludesFile", rules.to_str().unwrap()]);
    let work = |repo: &Repo| {
        for path in ["src/new.js", "src/b.gen.js", "vendor/lib/new.js"] {
            repo.write(path, "agent\n");
        }
    };
    let record = repo.step(&[], work).await;
    assert_eq!(names(&record["changes"]), ["src/new.js"]);
    assert_eq!(
        names(&record["unrecorded"]),
        ["src/b.gen.js", "vendor/lib/new.js"]
    );
}

#[tokio::test]
async fn a_project_in_an_ignored_folder_names_what_changed() {
    let mut repo = Repo::committed(&[(".gitignore", "play/\n")]);
    repo.write("play/deep/old.js", "mine\n");
    repo.write("play/same.js", "mine\n");
    repo.root.push("play");
    let work = |repo: &Repo| repo.write("deep/old.js", "agent\n");
    let record = repo.step(&[], work).await;
    assert_eq!(names(&record["unrecorded"]), ["deep/old.js"]);
}

/// Somebody who works on this app can keep its folder in the project.
#[tokio::test]
async fn the_folder_of_the_app_itself_is_not_a_change_of_the_step() {
    let mut repo = Repo::committed(&[(".gitignore", ".data/\n.data-old/\n")]);
    let key = crate::projects::folder_key(&repo.root);
    for folder in [".data".to_owned(), format!(".data/projects/{key}")] {
        repo.store = repo.root.join(folder).join("rooms.json");
        repo.write(".data/quorum.sqlite", "one\n");
        repo.write(".data/projects/other/rooms.json", "one\n");
        fs::create_dir_all(repo.store.parent().unwrap()).unwrap();
        let work = |repo: &Repo| {
            repo.write(".data/quorum.sqlite", "two or three\n");
            repo.write(".data/projects/other/rooms.json", "two or three\n");
            repo.write(".data-old/notes.txt", "agent\n");
        };
        let record = repo.step(&[], work).await;
        assert_eq!(names(&record["unrecorded"]), [".data-old/notes.txt"]);
        fs::remove_dir_all(repo.root.join(".data-old")).unwrap();
    }
}

#[test]
fn a_folder_with_too_many_files_is_not_half_known() {
    let repo = Repo::new();
    for path in ["a/1", "a/b/2", "a/tmp/3", "a/tmp/4"] {
        repo.write(path, "x");
    }
    let look = |mut budget: usize| {
        let files = marks::Stat::inside(&repo.root, "a", &mut budget, |path| path == "a/tmp/");
        files.map(|files| files.into_iter().map(|(name, _)| name).collect::<Vec<_>>())
    };
    assert_eq!(look(4).unwrap(), ["a/1", "a/b/2"]);
    assert_eq!(look(3), None);
}

#[test]
fn paths_outside_the_project_are_never_opened_and_reads_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["../outside", "/tmp/file", "sub/.git/config"] {
        assert!(parent(dir.path(), name).is_err());
    }
    // A check must not read a script from a hidden folder.
    assert!(plain("src/a.js") && !plain(".husky/pre-commit"));
    std::fs::write(dir.path().join("sample"), b"data").unwrap();
    let (parent, name) = parent(dir.path(), "sample").unwrap();
    assert!(read_limited(&parent, name, 3).is_err());
    assert!(read_limited(&parent, name, 4).is_ok());
}

#[test]
fn rollback_checks_binary_bytes_and_permissions() {
    let root = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let path = root.path().join("file");
    std::fs::write(&path, [0, 1, 255]).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (dir, name) = parent(root.path(), "file").unwrap();
    let image = read(&dir, name).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let replace = |old: Option<&Image>, new: Option<&Image>| {
        let mut exchange = Exchange::begin(root.path(), data.path(), true)?;
        exchange.swap("file", old, new)?;
        exchange.ready(json!({}))?;
        exchange.go()?;
        exchange.close(|_| true);
        Ok(())
    };
    let changed = Trouble::Changed(vec!["file".into()]);
    assert_eq!(replace(image.as_ref(), None), Err(changed));
    let current = read(&dir, name).unwrap();
    let target = Image {
        mode: 0o755,
        bytes: vec![0, 30, 255],
    };
    replace(current.as_ref(), Some(&target)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [0, 30, 255]);
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o755);
    // Nothing of the exchange is left behind.
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
}
