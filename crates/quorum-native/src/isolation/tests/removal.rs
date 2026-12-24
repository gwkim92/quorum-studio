//! Giving a result up must not lose a byte that exists nowhere else.
use super::{
    landing::{commit_all, put, refer},
    *,
};

async fn give_up(repo: &Repo, record: &Value) -> Result<PathBuf> {
    let kept = repo.data.join("recovery/set");
    fs::create_dir_all(&kept).unwrap();
    discard(&repo.root, &repo.data, record, &kept, "result").await?;
    Ok(kept)
}

#[tokio::test]
async fn a_result_that_was_given_up_can_be_applied_again() {
    let repo = Repo::new().await;
    // Text in an old encoding and a binary file.
    put(&repo.root, "euc-kr.txt", b"\xb0\xa1\xb3\xaa\n");
    put(&repo.root, "old name.txt", "same\n");
    commit_all(&repo.root).await;
    let (record, path) = repo.start().await;
    put(&path, "euc-kr.txt", b"\xb0\xa1\xb3\xaa\xb4\xd9\n");
    put(&path, "image.bin", [0, 159, 146, 150]);
    fs::rename(path.join("old name.txt"), path.join("새 이름.txt")).unwrap();
    // The agent committed a part of it on its own.
    commit_all(&path).await;
    put(&path, "src/new.js", "last\n");

    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    assert_eq!(repo.status().await, "");
    let git = Git::new(&repo.root);
    let worktrees = git.run(&["worktree", "list", "--porcelain"]).await.unwrap();
    assert_eq!(worktrees.matches("worktree ").count(), 1);
    let patch = kept.join("result.patch");
    git.run(&["apply", "--", patch.to_str().unwrap()])
        .await
        .unwrap();
    let bytes = |name: &str| fs::read(repo.root.join(name)).unwrap();
    assert_eq!(bytes("euc-kr.txt"), b"\xb0\xa1\xb3\xaa\xb4\xd9\n");
    assert_eq!(bytes("image.bin"), [0, 159, 146, 150]);
    assert_eq!(bytes("새 이름.txt"), b"same\n");
    assert_eq!(bytes("src/new.js"), b"last\n");
    assert!(!repo.root.join("old name.txt").exists());
}

#[tokio::test]
async fn git_forgets_only_the_copy_whose_folder_is_gone() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    let (other, _) = repo.start().await;
    let known = async || {
        let list = Git::new(&repo.root).run(&["worktree", "list", "--porcelain"]);
        list.await.unwrap().matches("worktree ").count()
    };
    let forget = async |record: &Value| forget(&repo.root, &repo.data, record).await;
    assert_eq!(forget(&record).await, Err(MISSING));
    fs::remove_dir_all(&path).unwrap();
    assert_eq!(known().await, 3);
    forget(&record).await.unwrap();
    assert_eq!(known().await, 2);
    // A second time there is nothing left to do.
    forget(&record).await.unwrap();
    assert_eq!(forget(&other).await, Err(MISSING));
    assert_eq!(known().await, 2);
}

#[tokio::test]
async fn files_that_a_patch_cannot_hold_are_moved_as_they_are() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    put(&path, "conf/.env", "TOKEN=1");
    put(&path, "ignored/notes.txt", "local");
    put(&path, "node_modules/a/index.js", "generated");
    put(&path, "inner/file", "inside");
    symlink("/somewhere", path.join("link")).unwrap();
    let inner = path.join("inner");
    let nested = Git::new(&inner);
    nested.run(&["init", "-q"]).await.unwrap();
    commit_all(&inner).await;
    // A tracked file that became a link.
    fs::remove_file(path.join(".gitignore")).unwrap();
    symlink("shared", path.join(".gitignore")).unwrap();
    put(&repo.root, ".git/info/exclude", "ignored\nnode_modules\n");

    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    let read = |name: &str| fs::read_to_string(kept.join("result").join(name)).unwrap();
    assert_eq!(read("conf/.env"), "TOKEN=1");
    assert_eq!(read("ignored/notes.txt"), "local");
    assert_eq!(read("inner/file"), "inside");
    assert!(kept.join("result/inner/.git").is_dir());
    let link = |name: &str| fs::read_link(kept.join("result").join(name)).unwrap();
    assert_eq!(link("link"), Path::new("/somewhere"));
    assert_eq!(link(".gitignore"), Path::new("shared"));
    // What a tool can generate again is not worth keeping.
    assert!(!kept.join("result/node_modules").exists());
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+agent") && patch.contains("deleted file mode 100644"));
    assert!(!patch.contains("TOKEN"));
}

#[tokio::test]
async fn work_in_the_place_of_another_repository_is_moved_and_not_shown_as_its_removal() {
    let repo = Repo::new().await;
    refer(&repo.root, "vendor").await;
    let (record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    put(&path, "vendor/dist/file.js", "agent\n");
    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    let moved = kept.join("result/vendor/dist/file.js");
    assert_eq!(fs::read_to_string(moved).unwrap(), "agent\n");
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+agent") && !patch.contains("vendor"));
}

// Git never removes a worktree in which a submodule was set up.
#[tokio::test]
async fn a_submodule_that_the_agent_set_up_never_keeps_the_folder() {
    let repo = Repo::new().await;
    let source = repo.data.join("source");
    put(&source, "file", "inner\n");
    let inner = Git::new(&source);
    inner.run(&["init", "-q"]).await.unwrap();
    commit_all(&source).await;
    let set_up = async |root: &Path, args: &str| {
        let local = ["-c", "protocol.file.allow=always", "submodule"];
        let args: Vec<_> = local.into_iter().chain(args.split(' ')).collect();
        let done = std::process::Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    let origin = source.to_str().unwrap();
    set_up(&repo.root, &format!("add -q {origin} vendor")).await;
    let git = Git::new(&repo.root);
    git.run(&["commit", "-qm", "refer"]).await.unwrap();
    let (record, path) = repo.start().await;
    set_up(&path, "update --init -q").await;
    put(&path, "shared", "agent\n");
    put(&path, "vendor/file", "agent\n");

    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    let moved = kept.join("result/vendor/file");
    assert_eq!(fs::read_to_string(moved).unwrap(), "agent\n");
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+agent") && !patch.contains("vendor"));
    let worktrees = git.run(&["worktree", "list", "--porcelain"]).await.unwrap();
    assert_eq!(worktrees.matches("worktree ").count(), 1);
}

#[tokio::test]
async fn too_many_new_files_for_a_patch_do_not_keep_the_folder() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    fs::create_dir(path.join("vendor")).unwrap();
    for i in 0..5_001 {
        fs::write(path.join(format!("vendor/{i}")), "x").unwrap();
    }
    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    let moved = fs::read_dir(kept.join("result/vendor")).unwrap();
    assert_eq!(moved.count(), 5_001);
    let patch = fs::read_to_string(kept.join("result.patch")).unwrap();
    assert!(patch.contains("+agent") && !patch.contains("vendor/"));
}

#[tokio::test]
async fn a_copy_that_git_no_longer_knows_goes_as_a_folder() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    fs::remove_dir_all(admin(&repo, &record)).unwrap();
    assert_eq!(
        resume(&repo.root, &repo.data, &record).await.err(),
        Some(MISSING)
    );
    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    let left = fs::read_to_string(kept.join("result-folder/shared")).unwrap();
    assert_eq!(left, "agent\n");
    assert_eq!(give_up(&repo, &record).await, Err(MISSING));
}

#[tokio::test]
async fn a_result_beyond_every_limit_goes_as_a_folder() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    for i in 0..5_001 {
        fs::write(path.join(format!("{i}")), "x").unwrap();
    }
    // The agent committed them, so they are no new files for Git.
    commit_all(&path).await;
    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    assert!(kept.join("result-folder/5000").is_file());
    let git = Git::new(&repo.root);
    let worktrees = git.run(&["worktree", "list", "--porcelain"]).await.unwrap();
    assert_eq!(worktrees.matches("worktree ").count(), 1);
}

#[tokio::test]
async fn a_copy_without_changes_leaves_nothing_behind() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    let kept = give_up(&repo, &record).await.unwrap();
    assert!(!path.exists());
    assert_eq!(fs::read_dir(kept).unwrap().count(), 0);
}
