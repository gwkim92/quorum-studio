//! A result reaches the project completely and on record, or not at all.
use super::{
    landing::{commit_all, put},
    *,
};
use crate::undo::Exchange;

type State = (String, String, String, Vec<String>);

impl Repo {
    /// Commit, staging area, unsaved files and the names of everything.
    async fn state(&self) -> State {
        let git = Git::new(&self.root);
        let mut names: Vec<_> = walkdir(&self.root).collect();
        names.sort();
        (
            git.oid("HEAD").await.unwrap(),
            git.run(&["diff", "--cached"]).await.unwrap(),
            git.run(&["diff"]).await.unwrap(),
            names,
        )
    }

    async fn landing(&self, record: &Value) -> Landing {
        let about = json!({"kind":"result","room":"r"});
        merge(&self.root, &self.data, record, about).await.unwrap()
    }

    /// The files that nobody finished are found again after a restart.
    async fn settle(&self) -> Vec<String> {
        let mut left = Vec::new();
        for note in Exchange::leftovers(&self.data) {
            let exchange = Exchange::reopen(&note, &self.root).unwrap();
            left.extend(if unwind(&self.root, exchange.about()).await.unwrap() {
                exchange.undo()
            } else {
                exchange.leave()
            });
        }
        assert!(Exchange::leftovers(&self.data).is_empty());
        left
    }

    fn recovered(&self) -> Vec<String> {
        let sets = fs::read_dir(self.data.join("recovery"));
        let sets = sets.into_iter().flatten().flatten();
        let files = sets.flat_map(|set| walkdir(&set.path()).collect::<Vec<_>>());
        files.collect()
    }
}

fn walkdir(root: &Path) -> impl Iterator<Item = String> {
    let mut open = vec![root.to_owned()];
    let mut names = Vec::new();
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                if entry.file_name() != ".git" {
                    open.push(path);
                }
            } else {
                let name = path.strip_prefix(root).unwrap();
                names.push(name.to_str().unwrap().to_owned());
            }
        }
    }
    names.into_iter()
}

/// The user has something staged and something unsaved beside the result.
async fn busy() -> (Repo, Value) {
    let repo = Repo::new().await;
    let git = Git::new(&repo.root);
    for name in ["removed/deep.txt", "staged", "unsaved"] {
        put(&repo.root, name, "old\n");
    }
    commit_all(&repo.root).await;
    let (record, path) = repo.committing().await;
    put(&path, "shared", "agent\n");
    put(&path, "added/new.txt", "agent\n");
    fs::remove_file(path.join("removed/deep.txt")).unwrap();
    put(&repo.root, "staged", "user\n");
    git.run(&["add", "staged"]).await.unwrap();
    put(&repo.root, "unsaved", "user\n");
    (repo, record)
}

#[tokio::test]
async fn a_result_goes_back_with_its_commit_when_nobody_recorded_it() {
    for commit in [true, false] {
        let (repo, mut record) = busy().await;
        record["commit"] = json!(commit);
        repo.review(&mut record).await;
        let before = repo.state().await;
        let landing = repo.landing(&record).await;
        assert_eq!(landing.merged["commit"].is_object(), commit);
        assert_eq!(repo.read("shared"), "agent\n");
        assert_ne!(repo.state().await, before);
        landing.take_back().await.unwrap();
        assert_eq!(repo.state().await, before, "{commit}");
        // The same result can still arrive.
        repo.publish(&record).await.unwrap();
        assert_eq!(repo.read("added/new.txt"), "agent\n");
        assert_eq!(repo.read("unsaved"), "user\n");
        let staged = Git::new(&repo.root).run(&["diff", "--cached", "--name-only"]);
        assert_eq!(staged.await.unwrap(), "staged");
        assert!(repo.recovered().is_empty());
    }
}

#[tokio::test]
async fn a_result_that_was_cut_off_goes_back_at_the_next_start() {
    for commit in [true, false] {
        let (repo, mut record) = busy().await;
        record["commit"] = json!(commit);
        repo.review(&mut record).await;
        let before = repo.state().await;
        drop(repo.landing(&record).await);
        assert_eq!(repo.read("shared"), "agent\n");
        assert_eq!(repo.settle().await, [""; 0]);
        assert_eq!(repo.state().await, before, "{commit}");
        assert!(repo.recovered().is_empty());
    }
}

#[tokio::test]
async fn a_commit_that_was_cut_off_before_its_index_goes_back_as_well() {
    let (repo, mut record) = busy().await;
    repo.review(&mut record).await;
    let before = repo.state().await;
    let git = Git::new(&repo.root);
    let index = fs::read(repo.root.join(".git/index")).unwrap();
    drop(repo.landing(&record).await);
    // The branch had moved, the index not yet.
    fs::write(repo.root.join(".git/index"), index).unwrap();
    assert_eq!(repo.settle().await, [""; 0]);
    git.run(&["update-index", "-q", "--refresh"]).await.ok();
    assert_eq!(repo.state().await, before);
}

#[tokio::test]
async fn nothing_moves_while_git_cannot_tell_where_the_project_stands() {
    for commit in [true, false] {
        let (repo, mut record) = busy().await;
        record["commit"] = json!(commit);
        repo.review(&mut record).await;
        let before = repo.state().await;
        drop(repo.landing(&record).await);
        let landed = repo.state().await;
        let head = repo.root.join(".git/HEAD");
        let away = repo.root.join(".git/away");
        fs::rename(&head, &away).unwrap();
        let notes = Exchange::leftovers(&repo.data);
        let exchange = Exchange::reopen(&notes[0], &repo.root).unwrap();
        assert_eq!(unwind(&repo.root, exchange.about()).await, None);
        drop(exchange);
        fs::rename(&away, &head).unwrap();
        // The files and the branch still belong together, and the note is
        // there for the next look.
        assert_eq!(repo.state().await, landed, "{commit}");
        assert_eq!(repo.settle().await, [""; 0]);
        assert_eq!(repo.state().await, before, "{commit}");
    }
}

#[tokio::test]
async fn a_project_without_git_has_nothing_to_wait_for() {
    let folder = tempfile::tempdir().unwrap();
    let known = json!({"head":"a".repeat(40)});
    for about in [json!({"head":null}), json!({}), known] {
        assert_eq!(unwind(folder.path(), &about).await, Some(true), "{about}");
    }
}

#[tokio::test]
async fn files_stay_when_the_user_committed_after_the_crash() {
    let (repo, mut record) = busy().await;
    repo.review(&mut record).await;
    drop(repo.landing(&record).await);
    let head = commit_all(&repo.root).await;
    let changed = repo.settle().await;
    assert_eq!(changed, ["removed/deep.txt", "added/new.txt", "shared"]);
    assert_eq!(repo.read("shared"), "agent\n");
    assert_eq!(Git::new(&repo.root).oid("HEAD").await.unwrap(), head);
    // What was there before is still somewhere.
    let mut kept = repo.recovered();
    kept.sort();
    assert_eq!(kept, ["removed/deep.txt", "shared"]);
}

#[tokio::test]
async fn a_folder_that_takes_no_files_costs_the_project_nothing() {
    for commit in [true, false] {
        let repo = Repo::new().await;
        put(&repo.root, "locked/file", "old\n");
        commit_all(&repo.root).await;
        let (mut record, path) = repo.committing().await;
        record["commit"] = json!(commit);
        put(&path, "a-first", "agent\n");
        put(&path, "locked/file", "agent\n");
        put(&path, "shared", "agent\n");
        repo.review(&mut record).await;
        let before = repo.state().await;
        let folder = repo.root.join("locked");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
        let refused = repo.refusal(repo.publish(&record)).await;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(refused.0, FAILED);
        assert_eq!(repo.state().await, before, "{commit}");
        repo.publish(&record).await.unwrap();
        assert_eq!(repo.read("locked/file"), "agent\n");
    }
}

#[tokio::test]
async fn what_no_record_can_hold_is_kept_in_the_recovery_folder() {
    let repo = Repo::new().await;
    let large = "x".repeat(9 * 1024 * 1024);
    put(&repo.root, "large.txt", format!("{large}\nunsaved\n"));
    for at in 0..260 {
        put(&repo.root, &format!("many/{at:03}.txt"), "old\n");
    }
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    put(&path, "large.txt", &large);
    for at in 0..260 {
        put(&path, &format!("many/{at:03}.txt"), "agent\n");
    }
    repo.review(&mut record).await;
    let landing = repo.landing(&record).await;
    let place = landing.recovery().unwrap();
    let undo = landing.undo.clone();
    assert_eq!(undo["changes"].as_array().unwrap().len(), 250);
    assert_eq!(undo["skipped"], 11);
    assert_eq!(landing.beyond.len(), 11);
    assert!(landing.beyond.contains(&"large.txt".to_owned()));
    landing.keep().await;
    let earlier = repo.data.join(place);
    let text = fs::read_to_string(earlier.join("large.txt")).unwrap();
    assert!(text.ends_with("\nunsaved\n"));
    // Only what is not on record takes up room twice.
    assert_eq!(repo.recovered().len(), 11);
}

#[tokio::test]
async fn a_file_keeps_the_permissions_that_the_user_gave_it() {
    let repo = Repo::new().await;
    let mode = |name: &str| {
        let meta = fs::metadata(repo.root.join(name)).unwrap();
        meta.permissions().mode() & 0o777
    };
    let set = |root: &Path, name: &str, mode: u32| {
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    for (name, mode) in [("private", 0o600), ("becomes", 0o640), ("was", 0o750)] {
        put(&repo.root, name, "old\n");
        set(&repo.root, name, mode);
    }
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    for name in ["private", "becomes", "was"] {
        put(&path, name, "agent\n");
    }
    set(&path, "becomes", 0o755);
    set(&path, "was", 0o644);
    repo.deliver(&mut record).await;
    let modes = ["private", "becomes", "was"].map(mode);
    assert_eq!(modes, [0o600, 0o750, 0o640], "{modes:?}");
    assert!(repo.status().await.contains("becomes"));
}
