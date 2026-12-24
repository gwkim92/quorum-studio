use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

struct Repo {
    _temp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
}
impl Repo {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("test repo");
        let data = tmp.path().join("private");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&data).unwrap();
        let git = Git::new(&root);
        git.run(&["init", "--quiet", "--initial-branch=main"])
            .await
            .unwrap();
        fs::write(root.join(".gitignore"), "ignored\n").unwrap();
        fs::write(root.join("shared"), "original\n").unwrap();
        git.run(&["add", "."]).await.unwrap();
        git.run(&["commit", "-qm", "start"]).await.unwrap();
        Self {
            _temp: tmp,
            root,
            data,
        }
    }
    async fn start(&self) -> (Value, PathBuf) {
        let record = prepare(&self.root, &self.data, &Uuid::new_v4().to_string())
            .await
            .unwrap();
        let path = resume(&self.root, &self.data, &record).await.unwrap();
        (record, path)
    }
    /// The user chose that results are committed.
    async fn committing(&self) -> (Value, PathBuf) {
        let (mut record, path) = self.start().await;
        record["commit"] = json!(true);
        (record, path)
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap()
    }
    async fn status(&self) -> String {
        Git::new(&self.root).status("all", false).await.unwrap()
    }
    async fn review(&self, r: &mut Value) {
        r["reviewTree"] = json!(seal(&self.root, &self.data, r).await.unwrap());
    }
    async fn publish(&self, r: &Value) -> Result<Value> {
        let landing = merge(&self.root, &self.data, r, json!({})).await?;
        Ok(landing.keep().await)
    }
    async fn deliver(&self, r: &mut Value) -> Value {
        self.review(r).await;
        let result = self.publish(r).await.unwrap();
        r["landed"] = r["reviewTree"].clone();
        result
    }
    /// The code of a refusal and the files it names.
    async fn refusal<T>(&self, work: impl Future<Output = Result<T>>) -> (&'static str, Value) {
        let Err((code, details)) = refusal::scope(work).await else {
            panic!("not refused");
        };
        let paths = details.iter().find(|(key, _)| *key == "paths");
        let rows = paths.and_then(|(_, rows)| rows.as_array()).cloned();
        let names = rows.into_iter().flatten().map(|row| row["path"].clone());
        (code, names.collect())
    }
}

#[tokio::test]
async fn baseline_uses_the_original_snapshot_and_retains_ignored_or_dirty_output() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("shared"), "before").unwrap();
    let (parent, live) = repo.start().await;
    fs::write(live.join("shared"), "after").unwrap();
    let key = Uuid::new_v4().to_string();
    let record = baseline(&repo.root, &repo.data, &parent, &key)
        .await
        .unwrap();
    let path = resume(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(fs::read_to_string(path.join("shared")).unwrap(), "before");
    assert_eq!(
        clean_baseline(&repo.root, &repo.data, &parent).await,
        Err(UNSAFE)
    );
    fs::write(path.join("ignored"), "unrelated").unwrap();
    assert_eq!(
        clean_baseline(&repo.root, &repo.data, &record).await,
        Err(DIRTY)
    );
    assert_eq!(
        fs::read_to_string(path.join("ignored")).unwrap(),
        "unrelated"
    );
    fs::remove_file(path.join("ignored")).unwrap();
    fs::write(path.join("shared"), "late edit").unwrap();
    assert_eq!(
        clean_baseline(&repo.root, &repo.data, &record).await,
        Err(DIRTY)
    );
    assert_eq!(
        fs::read_to_string(path.join("shared")).unwrap(),
        "late edit"
    );
    assert_eq!(fs::read_to_string(live.join("shared")).unwrap(), "after");
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "before"
    );
}

#[tokio::test]
async fn isolated_verification_installs_locked_workspaces_without_running_lifecycle_scripts() {
    let repo = Repo::new().await;
    let git = Git::new(&repo.root);
    fs::write(repo.root.join(".gitignore"), "node_modules/\n").unwrap();
    fs::create_dir_all(repo.root.join("packages/core")).unwrap();
    let package = json!({"name":"local-fixture","version":"1.0.0","workspaces":["packages/*"],
      "scripts":{"postinstall":"exit 17"}});
    let core = json!({"name":"workspace-core","version":"1.0.0"});
    let lock = json!({"name":"local-fixture","version":"1.0.0","lockfileVersion":3,"requires":true,
        "packages":{"":package,"node_modules/workspace-core":{"link":true,"resolved":"packages/core"},"packages/core":core}});
    for (name, doc) in [
        ("package.json", package),
        ("package-lock.json", lock),
        ("packages/core/package.json", core),
    ] {
        fs::write(repo.root.join(name), doc.to_string()).unwrap();
    }
    git.run(&["add", "."]).await.unwrap();
    git.run(&["commit", "-qm", "fixture"]).await.unwrap();
    let (_record, path) = repo.start().await;
    let (_tx, rx) = tokio::sync::watch::channel(false);
    let modules = path.join("node_modules");
    let lease = dependencies::prepare(&path, &rx).await.unwrap().unwrap();
    assert_eq!(
        modules.join("workspace-core").canonicalize().unwrap(),
        path.join("packages/core").canonicalize().unwrap()
    );
    assert!(!repo.root.join("node_modules").exists());
    assert!(dependencies::prepare(&path, &rx).await.unwrap().is_none());
    lease.release().await;
    assert!(!modules.exists());
    let lease = dependencies::prepare(&path, &rx).await.unwrap().unwrap();
    fs::write(modules.join("keep"), "user file").unwrap();
    lease.release().await;
    assert_eq!(
        fs::read_to_string(modules.join("keep")).unwrap(),
        "user file"
    );
    fs::rename(&modules, path.join("saved-modules")).unwrap();
    fs::write(path.join("package.json"), "{}").unwrap();
    assert!(dependencies::prepare(&path, &rx).await.is_err());
    assert!(!modules.exists());
    symlink(&repo.root, &modules).unwrap();
    assert!(dependencies::prepare(&path, &rx).await.is_err());
}
#[tokio::test]
async fn disjoint_changes_merge_on_current_head_and_retry_does_not_replay() {
    let repo = Repo::new().await;
    let hook = repo.root.join(".git/hooks/post-checkout");
    fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}/ran'\n", repo.root.display()),
    )
    .unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o700)).unwrap();
    let (mut a, p) = repo.committing().await;
    let (mut b, q) = repo.committing().await;
    fs::write(p.join("한글 file"), "new").unwrap();
    fs::write(q.join("shared"), "edited").unwrap();
    repo.review(&mut a).await;
    repo.review(&mut b).await;
    assert!(
        Git::new(&p)
            .run(&["diff", "--cached", "--name-only"])
            .await
            .unwrap()
            .is_empty()
    );
    let first = repo.publish(&a).await.unwrap();
    let second = repo.publish(&b).await.unwrap();
    assert_ne!(first["head"], second["head"]);
    assert_eq!(first["changed"], true);
    let replay = repo.publish(&a).await.unwrap();
    assert_eq!(replay["head"], second["head"]);
    assert_eq!(
        fs::read_to_string(repo.root.join("한글 file")).unwrap(),
        "new"
    );
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "edited"
    );
    assert!(!repo.root.join("ran").exists());
    assert!(repo.status().await.is_empty());
    // Only a saved publication releases a copy.
    assert_eq!(cleanup(&repo.root, &repo.data, &a).await, Err(UNIQUE));
    for (record, path) in [(&mut a, p), (&mut b, q)] {
        record["landed"] = record["reviewTree"].clone();
        cleanup(&repo.root, &repo.data, record).await.unwrap();
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn conflict_does_not_touch_source_index_or_discard_worktree() {
    let repo = Repo::new().await;
    let (mut a, p) = repo.start().await;
    let (mut b, q) = repo.start().await;
    fs::write(p.join("shared"), "first").unwrap();
    fs::write(q.join("shared"), "second").unwrap();
    repo.review(&mut a).await;
    repo.review(&mut b).await;
    repo.publish(&a).await.unwrap();
    let info = preview(&repo.root, &repo.data, &b).await.unwrap();
    assert_eq!(info["canMerge"], false);
    assert_eq!(info["conflicts"], json!(["shared"]));
    assert_eq!(
        info["files"],
        json!([{"path":"shared","kind":"changed","label":"양쪽에서 수정함","parts":[
            {"line":1,"current":"first","result":"second","truncated":false}]}])
    );
    assert_eq!(
        repo.refusal(repo.publish(&b)).await,
        (CONFLICT, json!(["shared"]))
    );
    assert_eq!(repo.status().await, " M shared\0");
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "first"
    );
    assert_eq!(fs::read_to_string(q.join("shared")).unwrap(), "second");
    assert!(!repo.root.join(".git/MERGE_HEAD").exists());
    assert!(cleanup(&repo.root, &repo.data, &b).await.is_err());
    assert!(q.is_dir());
}

#[tokio::test]
async fn unchanged_review_makes_no_commit_and_preserves_late_extra_files() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    repo.review(&mut r).await;
    let result = repo.publish(&r).await.unwrap();
    assert_eq!(result["changed"], false);
    assert_eq!(result["head"], r["base"]);
    r["landed"] = r["reviewTree"].clone();
    fs::write(p.join("extra"), "manual change").unwrap();
    assert_eq!(cleanup(&repo.root, &repo.data, &r).await, Err(UNIQUE));
    assert_eq!(
        fs::read_to_string(p.join("extra")).unwrap(),
        "manual change"
    );
}
#[tokio::test]
async fn wave_combines_two_tasks_before_review_then_cleans_each_copy() {
    let repo = Repo::new().await;
    let (mut parent, path) = repo.start().await;
    fs::write(path.join("prior"), "earlier wave").unwrap();
    let (left, right) = tokio::join!(
        fork(&repo.root, &repo.data, &parent),
        fork(&repo.root, &repo.data, &parent)
    );
    let mut children = [left.unwrap(), right.unwrap()];
    let p = resume(&repo.root, &repo.data, &children[0]).await.unwrap();
    let q = resume(&repo.root, &repo.data, &children[1]).await.unwrap();
    assert_ne!(p, q);
    assert_eq!(fs::read_to_string(q.join("prior")).unwrap(), "earlier wave");
    fs::write(p.join("left"), "left\n").unwrap();
    fs::write(q.join("right"), "right\n").unwrap();
    combine(&repo.root, &repo.data, &parent, &mut children)
        .await
        .unwrap();
    combine(&repo.root, &repo.data, &parent, &mut children)
        .await
        .unwrap();
    assert!(path.join("left").is_file() && path.join("right").is_file());
    assert!(!repo.root.join("left").exists());
    repo.review(&mut parent).await;
    assert_eq!(
        changes(&repo.root, &parent).await.unwrap()["files"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    repo.publish(&parent).await.unwrap();
    parent["landed"] = parent["reviewTree"].clone();
    for child in &children {
        clean_fork(&repo.root, &repo.data, child).await.unwrap();
    }
    assert!(!p.exists() && !q.exists());
    cleanup(&repo.root, &repo.data, &parent).await.unwrap();
}
#[tokio::test]
async fn what_a_parallel_copy_may_not_pass_on_stays_there_by_name() {
    let repo = Repo::new().await;
    let (parent, path) = repo.start().await;
    let mut children = [fork(&repo.root, &repo.data, &parent).await.unwrap()];
    let copy = resume(&repo.root, &repo.data, &children[0]).await.unwrap();
    fs::write(copy.join("shared"), "agent\n").unwrap();
    fs::write(copy.join(".env"), "TOKEN=1").unwrap();
    combine(&repo.root, &repo.data, &parent, &mut children)
        .await
        .unwrap();
    assert!(path.join("shared").is_file() && !path.join(".env").exists());
    assert_eq!(children[0]["stayed"][0]["path"], ".env");
    let kept = repo.refusal(clean_fork(&repo.root, &repo.data, &children[0]));
    assert_eq!(kept.await, (UNIQUE, json!([".env"])));
}
#[tokio::test]
async fn an_ignored_file_of_a_parallel_copy_is_named_as_well() {
    let repo = Repo::new().await;
    let (parent, _) = repo.start().await;
    let mut children = [fork(&repo.root, &repo.data, &parent).await.unwrap()];
    let copy = resume(&repo.root, &repo.data, &children[0]).await.unwrap();
    fs::write(copy.join("shared"), "agent\n").unwrap();
    fs::write(copy.join("ignored"), "agent\n").unwrap();
    combine(&repo.root, &repo.data, &parent, &mut children)
        .await
        .unwrap();
    let stayed = json!([{"path":"ignored","ignored":true}]);
    assert_eq!(children[0]["stayed"], stayed);
    let kept = repo.refusal(clean_fork(&repo.root, &repo.data, &children[0]));
    assert_eq!(kept.await, (UNIQUE, json!(["ignored"])));
}
#[tokio::test]
async fn a_part_that_does_not_fit_stays_out_as_a_whole_and_is_kept() {
    let repo = Repo::new().await;
    let (parent, path) = repo.start().await;
    let mut children = [
        fork(&repo.root, &repo.data, &parent).await.unwrap(),
        fork(&repo.root, &repo.data, &parent).await.unwrap(),
    ];
    let mut paths = Vec::new();
    for (n, child) in children.iter().enumerate() {
        let dir = resume(&repo.root, &repo.data, child).await.unwrap();
        fs::write(dir.join("shared"), n.to_string()).unwrap();
        fs::write(dir.join(format!("only-{n}")), "new\n").unwrap();
        assert!(separate(child));
        paths.push(dir);
    }
    // A host that stopped before it could note the outcome asks again.
    let noted = children.clone();
    for _ in 0..2 {
        children = noted.clone();
        combine(&repo.root, &repo.data, &parent, &mut children)
            .await
            .unwrap();
    }
    assert!(!separate(&children[0]) && !separate(&children[1]));
    assert_eq!(children[0]["integrated"], true);
    assert_eq!(children[1]["overlaps"][0]["path"], "shared");
    assert!(children[1]["integrated"].is_null());
    assert_eq!(fs::read_to_string(path.join("shared")).unwrap(), "0");
    assert!(path.join("only-0").exists() && !path.join("only-1").exists());
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "original\n"
    );
    assert_eq!(fs::read_to_string(paths[0].join("shared")).unwrap(), "0");
    assert_eq!(fs::read_to_string(paths[1].join("shared")).unwrap(), "1");

    for (child, path) in children.iter().zip(&paths) {
        clean_fork(&repo.root, &repo.data, child).await.unwrap();
        assert!(!path.exists());
    }
    let mut sets = fs::read_dir(repo.data.join("recovery")).unwrap();
    let set = sets.next().unwrap().unwrap().path();
    let patch = fs::read_to_string(set.join("part.patch")).unwrap();
    assert!(patch.contains("+1") && patch.contains("only-1"));
    assert!(sets.next().is_none());
}
#[tokio::test]
async fn selected_registered_branch_has_preview_and_never_removes_existing_copy() {
    let repo = Repo::new().await;
    let sibling = repo
        .root
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join("other");
    let path = sibling.to_str().unwrap();
    Git::new(&repo.root)
        .run(&["worktree", "add", "-b", "topic", "--", path])
        .await
        .unwrap();
    assert_eq!(
        registered(&repo.root, &repo.data, path).await.unwrap(),
        sibling
    );
    assert!(
        registered(&repo.root, &repo.data, repo.data.to_str().unwrap())
            .await
            .is_err()
    );
    let git = Git::new(&sibling);
    fs::write(sibling.join("feature"), "new").unwrap();
    assert_eq!(
        sibling_merge(&repo.root, &repo.data, &sibling, None)
            .await
            .unwrap()["dirtyWorktree"],
        true
    );
    git.run(&["add", "feature"]).await.unwrap();
    git.run(&["commit", "-qm", "feature"]).await.unwrap();
    let alias = repo.data.join("project-alias");
    symlink(&repo.root, &alias).unwrap();
    let preview = sibling_merge(&alias, &repo.data, &sibling, None)
        .await
        .unwrap();
    assert_eq!(preview["aheadCount"], 1);
    assert_eq!(preview["canMerge"], true);
    assert_eq!(
        sibling_merge(&alias, &repo.data, &sibling, Some(&Value::Null))
            .await
            .unwrap()["cleaned"],
        false
    );
    assert!(sibling.is_dir() && repo.root.join("feature").exists());
    // The commit is the record. Nothing else is kept of it.
    let mut names = fs::read_dir(&repo.data).unwrap().flatten();
    assert!(names.all(|entry| entry.file_name() == "project-alias"));
}
#[tokio::test]
async fn seal_detects_edits_even_when_assume_unchanged_is_set_in_worktree() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    let wt_git = Git::new(&p);
    wt_git
        .run(&["update-index", "--assume-unchanged", "shared"])
        .await
        .unwrap();
    fs::write(p.join("shared"), "sneaky edit\n").unwrap();
    repo.review(&mut r).await;
    repo.publish(&r).await.unwrap();
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "sneaky edit\n"
    );
}

// The registration that Git keeps next to the source checkout.
fn admin(repo: &Repo, record: &Value) -> PathBuf {
    repo.root
        .join(".git/worktrees")
        .join(record["id"].as_str().unwrap())
}

#[tokio::test]
async fn an_interrupted_creation_never_blocks_the_next_attempt() {
    let repo = Repo::new().await;
    for state in [
        "complete",
        "unfinished",
        "unregistered",
        "folder missing",
        "unlisted",
    ] {
        let (record, path) = repo.start().await;
        let id = record["id"].as_str().unwrap();
        // Every state is one in which no record of the copy was saved.
        match state {
            "unfinished" => {
                fs::write(admin(&repo, &record).join("locked"), "initializing").unwrap();
                fs::write(path.join("shared"), "orig").unwrap();
                fs::remove_file(path.join(".gitignore")).unwrap();
            }
            "unregistered" => fs::remove_dir_all(admin(&repo, &record)).unwrap(),
            "folder missing" => fs::remove_dir_all(&path).unwrap(),
            "unlisted" => {
                fs::remove_dir_all(&path).unwrap();
                fs::remove_file(admin(&repo, &record).join("gitdir")).unwrap();
            }
            _ => {}
        }
        let again = prepare(&repo.root, &repo.data, id).await;
        let again = again.unwrap_or_else(|e| panic!("{state}: {e}"));
        assert_eq!(again["path"], record["path"]);
        let path = resume(&repo.root, &repo.data, &again).await.unwrap();
        assert_eq!(
            fs::read_to_string(path.join("shared")).unwrap(),
            "original\n",
            "{state}"
        );
        assert!(path.join(".gitignore").exists());
    }
}

#[tokio::test]
async fn an_unrecorded_copy_with_other_content_is_never_removed() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    fs::write(path.join("notes"), "somebody wrote this").unwrap();
    let id = record["id"].as_str().unwrap();
    assert_eq!(prepare(&repo.root, &repo.data, id).await, Err(UNSAFE));
    assert_eq!(
        fs::read_to_string(path.join("notes")).unwrap(),
        "somebody wrote this"
    );
}

#[tokio::test]
async fn a_creation_that_is_cut_off_leaves_no_folder_and_no_registration() {
    let repo = Repo::new().await;
    let start = snapshot(&repo.root).await.unwrap();
    let id = Uuid::new_v4().to_string();
    for limit in [0, 5, 10, 20, 40] {
        let limit = Duration::from_millis(limit);
        let made = create(&repo.root, &repo.data, &id, &start, limit).await;
        if made.is_err() {
            assert!(absent(&repo.data.join("worktrees").join(&id)), "{limit:?}");
            assert!(absent(&repo.root.join(".git/worktrees").join(&id)));
        }
    }
    prepare(&repo.root, &repo.data, &id).await.unwrap();
}

#[tokio::test]
async fn only_a_quick_general_failure_is_repeated_once() {
    let attempts = std::cell::Cell::new(0);
    let step = |outcomes: &'static [Result<u8>]| {
        attempts.set(0);
        once_more(|| {
            let outcome = outcomes[attempts.get()];
            attempts.set(attempts.get() + 1);
            std::future::ready(outcome)
        })
    };
    assert_eq!(step(&[Err(FAILED), Ok(1)]).await, Ok(1));
    assert_eq!(attempts.get(), 2);
    assert_eq!(step(&[Err(FAILED), Err(FAILED), Ok(1)]).await, Err(FAILED));
    assert_eq!(attempts.get(), 2);
    assert_eq!(step(&[Err(CONFLICT), Ok(1)]).await, Err(CONFLICT));
    assert_eq!(attempts.get(), 1);
}

mod arrival;
mod landing;
mod removal;

#[tokio::test]
async fn a_copy_without_a_record_goes_and_leaves_what_only_it_had() {
    let repo = Repo::new().await;
    let kept = repo.data.join("kept");
    fs::create_dir(&kept).unwrap();
    let (record, path) = repo.start().await;
    fs::write(path.join("shared"), "changed\n").unwrap();
    fs::write(path.join("ignored"), "local\n").unwrap();
    // An agent that committed its work must not hide it from the patch.
    let git = Git::new(&path);
    git.run(&["add", "shared"]).await.unwrap();
    git.run(&["commit", "-qm", "own"]).await.unwrap();
    let id = record["id"].as_str().unwrap();
    let known = identify(&repo.root, &repo.data, id).await.unwrap();
    assert_eq!(known["base"], record["base"]);
    discard(&repo.root, &repo.data, &known, &kept, "result")
        .await
        .unwrap();
    assert!(absent(&path) && absent(&admin(&repo, &record)));
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+changed"));
    assert_eq!(
        fs::read_to_string(kept.join("result/ignored")).unwrap(),
        "local\n"
    );
}

#[tokio::test]
async fn only_what_came_after_the_merge_is_kept_of_a_merged_copy() {
    let repo = Repo::new().await;
    let kept = repo.data.join("kept");
    fs::create_dir(&kept).unwrap();
    let (mut record, path) = repo.start().await;
    fs::write(path.join("new"), "result\n").unwrap();
    repo.deliver(&mut record).await;
    fs::write(path.join("late"), "later\n").unwrap();
    discard(&repo.root, &repo.data, &record, &kept, "result")
        .await
        .unwrap();
    assert!(absent(&path));
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+later") && !patch.contains("+result"));
}

#[tokio::test]
async fn a_folder_that_git_no_longer_knows_is_moved_as_it_is() {
    let repo = Repo::new().await;
    let kept = repo.data.join("kept");
    fs::create_dir(&kept).unwrap();
    let (record, path) = repo.start().await;
    fs::write(path.join("new"), "result\n").unwrap();
    fs::remove_dir_all(admin(&repo, &record)).unwrap();
    let id = record["id"].as_str().unwrap();
    assert!(identify(&repo.root, &repo.data, id).await.is_err());
    let known = json!({"id":id,"path":path});
    discard(&repo.root, &repo.data, &known, &kept, "result")
        .await
        .unwrap();
    assert!(absent(&path));
    assert_eq!(
        fs::read_to_string(kept.join("result-folder/new")).unwrap(),
        "result\n"
    );
    assert_eq!(repo.read("shared"), "original\n");
}
