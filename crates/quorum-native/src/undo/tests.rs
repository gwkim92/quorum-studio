use super::*;
use std::{fs, path::PathBuf, process::Command, sync::Arc};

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
        let status = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(args)
            .current_dir(&self.root)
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

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.root.join(path)).ok()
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
        finish(before, &self.root, &self.store, &touched)
            .await
            .unwrap()
            .0
    }

    async fn undo(&self, records: &[Value], redo: bool, paths: &[&str]) -> Result<Arc<Keeper>> {
        let keeper = Arc::new(Keeper::new(&self.store));
        let mut plan = plan(&self.store, records, redo).await?;
        plan.retain(|file| paths.is_empty() || paths.contains(&file.path.as_str()));
        apply(&self.root, plan, Some(keeper.clone())).await?;
        Ok(keeper)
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
    let keeper = repo.undo(&records, false, &["a.js"]).await.unwrap();
    assert_eq!(repo.read("a.js").unwrap(), "my unsaved work\n");
    assert_eq!(repo.read("b.js").unwrap(), "agent\n");
    // What the restore replaced is still there.
    let copy = repo.store.with_file_name(keeper.label()).join("a.js");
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
        plan[0].diff().unwrap(),
        "--- a/a.js\n+++ b/a.js\n@@ -1,1 +1,1 @@\n-mine\n+agent\n"
    );
    assert!(!plan[0].changed_since(&repo.root));
    repo.write("a.js", "later\n");
    assert!(plan[0].changed_since(&repo.root));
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
    let path = root.path().join("file");
    std::fs::write(&path, [0, 1, 255]).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (dir, name) = parent(root.path(), "file").unwrap();
    let image = read(&dir, name).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(replace(&dir, name, image.as_ref(), None), Err(CONFLICT));
    let current = read(&dir, name).unwrap();
    let target = Image {
        mode: 0o755,
        bytes: vec![0, 30, 255],
    };
    replace(&dir, name, current.as_ref(), Some(&target)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [0, 30, 255]);
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o755);
}
