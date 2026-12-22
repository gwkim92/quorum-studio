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
    async fn shared(&self, room: &str) -> (Value, PathBuf) {
        let record = prepare_shared(&self.root, &self.data, &Uuid::new_v4().to_string(), room)
            .await
            .unwrap();
        let path = resume(&self.root, &self.data, &record).await.unwrap();
        (record, path)
    }
    async fn add_files(&self, names: &[&str]) {
        fs::write(self.root.join("private.txt"), "local user data").unwrap();
        let (mut record, path) = self.shared("owner").await;
        for name in names {
            let file = path.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "approved\n").unwrap();
        }
        self.review(&mut record).await;
        assert_eq!(self.publish(&record).await.unwrap()["patched"], true);
        assert_eq!(self.publish(&record).await.unwrap()["patched"], true);
        cleanup(&self.root, &self.data, &record).await.unwrap();
    }
    async fn review(&self, r: &mut Value) {
        r["reviewTree"] = json!(seal(&self.root, &self.data, r).await.unwrap());
    }
    async fn publish(&self, r: &Value) -> Result<Value> {
        merge(&self.root, &self.data, r).await
    }
}

#[tokio::test]
async fn baseline_uses_the_original_snapshot_and_retains_ignored_or_dirty_output() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("shared"), "before").unwrap();
    let (parent, live) = repo.shared("owner").await;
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
    let (mut a, p) = repo.start().await;
    let (mut b, q) = repo.start().await;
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
    assert!(Git::new(&repo.root).status(false).await.unwrap().is_empty());
    cleanup(&repo.root, &repo.data, &a).await.unwrap();
    cleanup(&repo.root, &repo.data, &b).await.unwrap();
    assert!(!p.exists() && !q.exists());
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
    assert_eq!(repo.publish(&b).await, Err(CONFLICT));
    assert!(Git::new(&repo.root).status(false).await.unwrap().is_empty());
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
async fn late_edit_and_changed_branch_block_publication() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    fs::write(p.join("shared"), "before").unwrap();
    assert_eq!(repo.publish(&r).await, Err(REVIEW));
    repo.review(&mut r).await;
    fs::write(p.join("shared"), "later").unwrap();
    assert_eq!(repo.publish(&r).await, Err(REVIEW));
    repo.review(&mut r).await;
    Git::new(&repo.root)
        .run(&["switch", "-c", "other"])
        .await
        .unwrap();
    assert_eq!(repo.publish(&r).await, Err(CHANGED));
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "original\n"
    );
    r["path"] = json!(repo.root);
    assert_eq!(resume(&repo.root, &repo.data, &r).await, Err(CHANGED));
}

#[tokio::test]
async fn dirty_source_ignored_artifacts_and_unsafe_files_are_preserved() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    fs::write(p.join(".env"), "example").unwrap();
    assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
    fs::remove_file(p.join(".env")).unwrap();
    symlink("shared", p.join("link")).unwrap();
    assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
    fs::remove_file(p.join("link")).unwrap();
    fs::write(p.join("ignored"), "keep").unwrap();
    fs::remove_file(p.join("shared")).unwrap();
    repo.review(&mut r).await;
    fs::write(repo.root.join("untracked"), "user").unwrap();
    assert_eq!(repo.publish(&r).await, Err(DIRTY));
    assert_eq!(
        prepare(&repo.root, &repo.data, &Uuid::new_v4().to_string()).await,
        Err(DIRTY)
    );
    fs::remove_file(repo.root.join("untracked")).unwrap();
    repo.publish(&r).await.unwrap();
    assert!(!repo.root.join("shared").exists());
    assert_eq!(cleanup(&repo.root, &repo.data, &r).await, Err(DIRTY));
    assert_eq!(fs::read_to_string(p.join("ignored")).unwrap(), "keep");
}

#[tokio::test]
async fn ignored_collisions_and_untrusted_filters_fail_closed() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    fs::write(p.join("new"), "agent").unwrap();
    repo.review(&mut r).await;
    fs::write(repo.root.join(".git/info/exclude"), "new\n").unwrap();
    fs::write(repo.root.join("new"), "user").unwrap();
    // The checkout's new file now also matches the changed ignore rules.
    assert_eq!(repo.publish(&r).await, Err(REVIEW));
    assert_eq!(fs::read_to_string(repo.root.join("new")).unwrap(), "user");
    Git::new(&repo.root)
        .run(&["config", "filter.example.clean", "touch ran"])
        .await
        .unwrap();
    assert_eq!(seal(&repo.root, &repo.data, &r).await, Err(UNSAFE));
    assert!(!p.join("ran").exists());
}

#[tokio::test]
async fn branch_locks_and_source_only_ignore_rules_guard_local_files() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    fs::write(p.join("new"), "edit").unwrap();
    repo.review(&mut r).await;
    let lock = repo.root.join(".git/refs/heads/main.lock");
    fs::write(&lock, "").unwrap();
    assert_eq!(repo.publish(&r).await, Err(DIRTY));
    assert!(!repo.root.join("new").exists());
    fs::remove_file(lock).unwrap();
    let source = Git::new(&repo.root);
    fs::write(repo.root.join(".gitignore"), "ignored\nnew\n").unwrap();
    source.run(&["add", ".gitignore"]).await.unwrap();
    source
        .run(&["commit", "-qm", "new local exclusion"])
        .await
        .unwrap();
    fs::write(repo.root.join("new"), "local ignored").unwrap();
    assert_eq!(repo.publish(&r).await, Err(DIRTY));
    assert_eq!(
        fs::read_to_string(repo.root.join("new")).unwrap(),
        "local ignored"
    );
    assert_eq!(fs::read_to_string(p.join("new")).unwrap(), "edit");
}

#[tokio::test]
async fn unchanged_review_makes_no_commit_and_preserves_late_extra_files() {
    let repo = Repo::new().await;
    let (mut r, p) = repo.start().await;
    repo.review(&mut r).await;
    let result = repo.publish(&r).await.unwrap();
    assert_eq!(result["changed"], false);
    assert_eq!(result["head"], r["base"]);
    fs::write(p.join("extra"), "manual change").unwrap();
    assert_eq!(cleanup(&repo.root, &repo.data, &r).await, Err(CHANGED));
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
    for child in &children {
        clean_fork(&repo.root, &repo.data, child).await.unwrap();
    }
    assert!(!p.exists() && !q.exists());
    cleanup(&repo.root, &repo.data, &parent).await.unwrap();
}
#[tokio::test]
async fn conflict_preserves_both_forks_and_never_partially_updates_review() {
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
        paths.push(dir);
    }
    assert_eq!(
        combine(&repo.root, &repo.data, &parent, &mut children).await,
        Err(CONFLICT)
    );
    assert_eq!(
        fs::read_to_string(path.join("shared")).unwrap(),
        "original\n"
    );
    assert_eq!(fs::read_to_string(paths[0].join("shared")).unwrap(), "0");
    assert_eq!(fs::read_to_string(paths[1].join("shared")).unwrap(), "1");
}
#[tokio::test]
async fn snapshot_and_review_keep_tracked_edits_under_an_ignored_parent() {
    let repo = Repo::new().await;
    let source = Git::new(&repo.root);
    let dir = repo.root.join("outputs");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("tracked file"), "original").unwrap();
    fs::write(dir.join("deleted"), "old").unwrap();
    source.run(&["add", "--", "outputs"]).await.unwrap();
    fs::write(repo.root.join(".gitignore"), "outputs/\n").unwrap();
    source.run(&["add", "--", ".gitignore"]).await.unwrap();
    source
        .run(&["commit", "-qm", "ignore new output only"])
        .await
        .unwrap();
    let head = source.oid("HEAD").await.unwrap();
    fs::write(repo.root.join("shared"), "already staged").unwrap();
    source.run(&["add", "shared"]).await.unwrap();
    let index = source.run(&["write-tree"]).await.unwrap();
    fs::write(dir.join("tracked file"), "local").unwrap();
    fs::remove_file(dir.join("deleted")).unwrap();
    fs::write(dir.join("local"), "private").unwrap();
    fs::write(repo.root.join("personal"), "not approved").unwrap();

    let (mut record, path) = repo.shared("owner").await;
    assert_eq!(
        fs::read_to_string(path.join("outputs/tracked file")).unwrap(),
        "local"
    );
    assert!(!path.join("outputs/deleted").exists());
    assert!(!path.join("outputs/local").exists());
    assert!(!path.join("personal").exists());
    fs::write(path.join("outputs/tracked file"), "reviewed").unwrap();
    fs::write(path.join("outputs/untracked"), "cache").unwrap();
    fs::write(path.join("new file"), "addition").unwrap();
    repo.review(&mut record).await;
    assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
    assert_eq!(source.oid("HEAD").await.unwrap(), head);
    assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
    assert_eq!(
        fs::read_to_string(dir.join("tracked file")).unwrap(),
        "reviewed"
    );
    assert_eq!(fs::read_to_string(dir.join("local")).unwrap(), "private");
    assert!(!dir.join("deleted").exists());
    assert!(!dir.join("untracked").exists());
    assert_eq!(
        fs::read_to_string(repo.root.join("new file")).unwrap(),
        "addition"
    );
}

#[tokio::test]
async fn dirty_snapshot_preserves_existing_index_and_untracked_data() {
    let repo = Repo::new().await;
    let source = Git::new(&repo.root);
    let head = source.oid("HEAD").await.unwrap();
    fs::write(repo.root.join("shared"), "staged\n").unwrap();
    source.run(&["add", "shared"]).await.unwrap();
    let index = source.run(&["write-tree"]).await.unwrap();
    fs::write(repo.root.join("shared"), "my unstaged edit\n").unwrap();
    fs::write(repo.root.join("local"), "private").unwrap();
    let mut record = prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "room")
        .await
        .unwrap();
    let path = resume(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(
        fs::read_to_string(path.join("shared")).unwrap(),
        "my unstaged edit\n"
    );
    assert!(!path.join("local").exists());
    fs::write(path.join("shared"), "my unstaged edit\nagent edit\n").unwrap();
    repo.review(&mut record).await;
    assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
    assert_eq!(repo.publish(&record).await.unwrap()["head"], head);
    assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "my unstaged edit\nagent edit\n"
    );
    assert_eq!(
        fs::read_to_string(repo.root.join("local")).unwrap(),
        "private"
    );
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
}
#[tokio::test]
async fn approved_additions_follow_only_their_room_across_dirty_reviews() {
    let repo = Repo::new().await;
    let git = Git::new(&repo.root);
    let head = git.oid("HEAD").await.unwrap();
    let index = git.run(&["write-tree"]).await.unwrap();
    fs::write(repo.root.join(".env"), "private").unwrap();
    symlink("shared", repo.root.join("link")).unwrap();
    let name = "src/한글 file";
    repo.add_files(&[name, "untouched"]).await;

    let (mut other, path) = repo.shared("other").await;
    assert!(!path.join(name).exists());
    // An identical add must not acquire ownership via reverse patch detection.
    fs::write(path.join("untouched"), "approved\n").unwrap();
    repo.review(&mut other).await;
    assert_eq!(repo.publish(&other).await, Err(approved::CHANGED));

    let (mut second, path) = repo.shared("owner").await;
    for unrelated in ["private.txt", ".env", "link"] {
        assert!(!path.join(unrelated).exists());
    }
    assert_eq!(fs::read_to_string(path.join(name)).unwrap(), "approved\n");
    assert_eq!(Git::new(&path).status(false).await.unwrap(), "");
    fs::write(path.join(name), "edited\n").unwrap();
    fs::write(path.join("next"), "more\n").unwrap();
    repo.review(&mut second).await;
    let delta = changes(&repo.root, &second).await.unwrap();
    assert_eq!(delta["files"].as_array().unwrap().len(), 2);
    assert!(
        delta["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["path"] == name && v["after"] == " M")
    );
    repo.publish(&second).await.unwrap();
    cleanup(&repo.root, &repo.data, &second).await.unwrap();

    let (mut third, path) = repo.shared("owner").await;
    assert_eq!(fs::read_to_string(path.join(name)).unwrap(), "edited\n");
    assert_eq!(fs::read_to_string(path.join("next")).unwrap(), "more\n");
    assert!(path.join("untouched").is_file());
    fs::remove_file(path.join(name)).unwrap();
    repo.review(&mut third).await;
    repo.publish(&third).await.unwrap();
    repo.publish(&third).await.unwrap();
    cleanup(&repo.root, &repo.data, &third).await.unwrap();
    let (fourth, path) = repo.shared("owner").await;
    assert!(fourth["excludedApproved"].is_null());
    assert!(!path.join(name).exists());
    assert!(path.join("untouched").is_file() && path.join("next").is_file());
    assert_eq!(git.oid("HEAD").await.unwrap(), head);
    assert_eq!(git.run(&["write-tree"]).await.unwrap(), index);
}

#[tokio::test]
async fn approved_files_changed_or_linked_by_user_are_excluded_and_protected() {
    let repo = Repo::new().await;
    let omitted = [
        "dir/child",
        "edited",
        "gone",
        "hard",
        "hidden",
        "link",
        "mode",
    ];
    repo.add_files(&[omitted.as_slice(), &["ok"]].concat())
        .await;
    fs::rename(repo.root.join("dir"), repo.data.join("moved")).unwrap();
    symlink(repo.data.join("moved"), repo.root.join("dir")).unwrap();
    fs::write(repo.root.join("edited"), "private text").unwrap();
    fs::remove_file(repo.root.join("gone")).unwrap();
    fs::hard_link(repo.root.join("hard"), repo.root.join("copy")).unwrap();
    fs::write(repo.root.join(".git/info/exclude"), "hidden\n").unwrap();
    fs::remove_file(repo.root.join("link")).unwrap();
    symlink("ok", repo.root.join("link")).unwrap();
    fs::set_permissions(repo.root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    let (mut next, path) = repo.shared("owner").await;
    assert_eq!(next["excludedApproved"], json!(omitted));
    assert!(path.join("ok").is_file());
    for name in omitted {
        assert!(!path.join(name).exists());
    }
    fs::write(path.join("another"), "unrelated").unwrap();
    repo.review(&mut next).await;
    repo.publish(&next).await.unwrap();
    let (mut later, path) = repo.shared("owner").await;
    assert_eq!(later["excludedApproved"], json!(omitted));
    assert!(path.join("another").is_file());
    fs::write(path.join("gone"), "resurrected").unwrap();
    fs::write(path.join("shared"), "should not be published").unwrap();
    repo.review(&mut later).await;
    assert_eq!(repo.publish(&later).await, Err(approved::CHANGED));
    assert!(!repo.root.join("gone").exists());
    assert_eq!(
        fs::read_to_string(repo.root.join("edited")).unwrap(),
        "private text"
    );
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "original\n"
    );
}

#[tokio::test]
async fn approved_late_source_edits_block_the_entire_patch_and_deletion_is_not_a_clean_checkout() {
    let repo = Repo::new().await;
    repo.add_files(&["feature"]).await;
    let (mut record, path) = repo.shared("owner").await;
    fs::write(path.join("shared"), "agent").unwrap();
    repo.review(&mut record).await;
    fs::write(repo.root.join("feature"), "user").unwrap();
    assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
    fs::remove_file(repo.root.join("feature")).unwrap();
    fs::remove_file(repo.root.join("private.txt")).unwrap();
    assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "original\n"
    );
    let (mut next, path) = repo.shared("owner").await;
    assert_eq!(next["excludedApproved"], json!(["feature"]));
    fs::write(path.join("feature"), "new").unwrap();
    repo.review(&mut next).await;
    assert_eq!(repo.publish(&next).await, Err(approved::CHANGED));
    assert!(!repo.root.join("feature").exists());
}

#[tokio::test]
async fn failed_patch_preflight_cannot_approve_identical_files_on_retry() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("private.txt"), "local").unwrap();
    let (mut record, path) = repo.shared("owner").await;
    fs::write(path.join("feature"), "new\n").unwrap();
    fs::write(path.join("shared"), "agent\n").unwrap();
    repo.review(&mut record).await;
    fs::write(repo.root.join("shared"), "conflicting\n").unwrap();
    assert_eq!(repo.publish(&record).await, Err(CONFLICT));
    assert!(!repo.root.join("feature").exists());
    fs::write(repo.root.join("feature"), "new\n").unwrap();
    fs::write(repo.root.join("shared"), "agent\n").unwrap();
    assert_eq!(repo.publish(&record).await, Err(approved::CHANGED));
    let (_, next) = repo.shared("owner").await;
    assert!(!next.join("feature").exists());
}

#[tokio::test]
async fn approved_ledger_rejects_foreign_owners_and_sensitive_paths() {
    let repo = Repo::new().await;
    repo.add_files(&["feature"]).await;
    let path = fs::read_dir(repo.data.join("approved"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    for field in [
        "project",
        "branch",
        "room",
        ".env",
        "../outside",
        "src/token.json",
    ] {
        let mut invalid = original.clone();
        if matches!(field, "project" | "branch" | "room") {
            invalid[field] = json!("foreign");
        } else {
            invalid["files"][field] = original["files"]["feature"].clone();
        }
        quorum_files::write(&path, &invalid.to_string()).unwrap();
        assert_eq!(
            prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "owner").await,
            Err(approved::CHANGED)
        );
    }
}

#[tokio::test]
async fn approved_literal_pathspec_names_and_ignored_staged_files() {
    let repo = Repo::new().await;
    let git = Git::new(&repo.root);
    repo.add_files(&[":!ignored", ":(literal)foo", "staged", "other"])
        .await;
    git.run(&["add", "--", "staged"]).await.unwrap();
    let staged = git.run(&["write-tree"]).await.unwrap();
    fs::write(repo.root.join(".git/info/exclude"), "staged\n").unwrap();
    let (mut record, path) = repo.shared("owner").await;
    assert_eq!(record["excludedApproved"], json!(["staged"]));
    assert!(!path.join("staged").exists());
    for name in [":!ignored", ":(literal)foo", "other"] {
        assert!(path.join(name).is_file());
    }
    fs::write(path.join(":!ignored"), "edited\n").unwrap();
    repo.review(&mut record).await;
    repo.publish(&record).await.unwrap();
    assert_eq!(git.run(&["write-tree"]).await.unwrap(), staged);
    assert_eq!(
        fs::read_to_string(repo.root.join("staged")).unwrap(),
        "approved\n"
    );
}

#[tokio::test]
async fn approved_line_endings_preserve_canonical_and_working_bytes() {
    for autocrlf in [false, true] {
        let repo = Repo::new().await;
        if autocrlf {
            Git::new(&repo.root)
                .run(&["config", "core.autocrlf", "true"])
                .await
                .unwrap();
        } else {
            fs::write(
                repo.root.join(".git/info/attributes"),
                "*.txt text eol=crlf\n",
            )
            .unwrap();
        }
        repo.add_files(&["feature.txt"]).await;
        assert_eq!(
            fs::read(repo.root.join("feature.txt")).unwrap(),
            b"approved\r\n"
        );
        let (mut record, path) = repo.shared("owner").await;
        assert!(record["excludedApproved"].is_null());
        assert_eq!(fs::read(path.join("feature.txt")).unwrap(), b"approved\r\n");
        fs::write(path.join("feature.txt"), "second\r\n").unwrap();
        repo.review(&mut record).await;
        repo.publish(&record).await.unwrap();
        assert_eq!(
            fs::read(repo.root.join("feature.txt")).unwrap(),
            b"second\r\n"
        );
        fs::write(repo.root.join("feature.txt"), "second\n").unwrap();
        let (record, _) = repo.shared("owner").await;
        assert_eq!(record["excludedApproved"], json!(["feature.txt"]));
    }
}

#[tokio::test]
async fn unsupported_checkout_conversion_fails_before_any_source_write() {
    let repo = Repo::new().await;
    fs::write(repo.root.join("local"), "private").unwrap();
    fs::write(repo.root.join(".git/info/attributes"), "*.txt ident\n").unwrap();
    let (mut record, path) = repo.shared("owner").await;
    fs::write(path.join("new.txt"), "$Id$\n").unwrap();
    fs::write(path.join("shared"), "agent").unwrap();
    repo.review(&mut record).await;
    assert_eq!(repo.publish(&record).await, Err(UNSAFE));
    assert!(!repo.root.join("new.txt").exists());
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "original\n"
    );
}

#[tokio::test]
async fn approved_staged_addition_preserves_index_until_the_user_commits() {
    let repo = Repo::new().await;
    repo.add_files(&["feature"]).await;
    let git = Git::new(&repo.root);
    git.run(&["add", "--", "feature"]).await.unwrap();
    let staged = git.run(&["write-tree"]).await.unwrap();
    let (mut record, path) = repo.shared("owner").await;
    assert_eq!(
        fs::read_to_string(path.join("feature")).unwrap(),
        "approved\n"
    );
    fs::write(path.join("feature"), "next\n").unwrap();
    repo.review(&mut record).await;
    repo.publish(&record).await.unwrap();
    assert_eq!(git.run(&["write-tree"]).await.unwrap(), staged);
    let (record, path) = repo.shared("owner").await;
    assert!(record["excludedApproved"].is_null());
    assert_eq!(fs::read_to_string(path.join("feature")).unwrap(), "next\n");
    git.run(&["commit", "-qm", "user commit"]).await.unwrap();
    fs::write(repo.root.join("feature"), "tracked user change\n").unwrap();
    let (record, path) = repo.shared("owner").await;
    assert!(record["excludedApproved"].is_null());
    assert_eq!(
        fs::read_to_string(path.join("feature")).unwrap(),
        "tracked user change\n"
    );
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
        sibling_merge(&repo.root, &sibling, false).await.unwrap()["dirtyWorktree"],
        true
    );
    git.run(&["add", "feature"]).await.unwrap();
    git.run(&["commit", "-qm", "feature"]).await.unwrap();
    let alias = repo.data.join("project-alias");
    symlink(&repo.root, &alias).unwrap();
    let preview = sibling_merge(&alias, &sibling, false).await.unwrap();
    assert_eq!(preview["aheadCount"], 1);
    assert_eq!(preview["canMerge"], true);
    assert_eq!(
        sibling_merge(&alias, &sibling, true).await.unwrap()["cleaned"],
        false
    );
    assert!(sibling.is_dir() && repo.root.join("feature").exists());
}
#[tokio::test]
async fn dirty_snapshot_ignores_large_untracked_tree_and_preserves_index() {
    let repo = Repo::new().await;
    let source = Git::new(&repo.root);
    let head = source.oid("HEAD").await.unwrap();
    let dir = repo.root.join("untracked_bulk_directory_with_long_name");
    fs::create_dir(&dir).unwrap();
    for i in 0..1_500 {
        let name = format!("large_untracked_asset_filename_entry_padding_{i:04}.dat");
        fs::write(dir.join(name), "").unwrap();
    }
    assert!(source.status(false).await.unwrap().len() > 100_000);
    fs::write(repo.root.join("shared"), "staged\n").unwrap();
    source.run(&["add", "shared"]).await.unwrap();
    let index = source.run(&["write-tree"]).await.unwrap();
    fs::write(repo.root.join("shared"), "local edit\n").unwrap();

    let mut record = prepare_shared(&repo.root, &repo.data, &Uuid::new_v4().to_string(), "room")
        .await
        .unwrap();
    let path = resume(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(
        fs::read_to_string(path.join("shared")).unwrap(),
        "local edit\n"
    );
    assert!(
        !path
            .join("untracked_bulk_directory_with_long_name")
            .exists()
    );

    fs::write(path.join("shared"), "local edit\nagent edit\n").unwrap();
    repo.review(&mut record).await;
    assert_eq!(repo.publish(&record).await.unwrap()["patched"], true);
    assert_eq!(repo.publish(&record).await.unwrap()["head"], head);
    assert_eq!(source.run(&["write-tree"]).await.unwrap(), index);
    assert_eq!(
        fs::read_to_string(repo.root.join("shared")).unwrap(),
        "local edit\nagent edit\n"
    );
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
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
    for state in ["complete", "unfinished", "unregistered", "folder missing"] {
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
            _ => {}
        }
        let again = prepare_shared(&repo.root, &repo.data, id, "room").await;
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
    let base = Git::new(&repo.root).oid("HEAD").await.unwrap();
    let id = Uuid::new_v4().to_string();
    for limit in [0, 5, 10, 20, 40] {
        let limit = Duration::from_millis(limit);
        let made = create_with_timeout(&repo.root, &repo.data, &id, "main", &base, limit).await;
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
