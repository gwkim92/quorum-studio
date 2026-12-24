//! What a copy starts with, how its result reaches the project and what
//! happens when both sides moved on.
use super::*;
use crate::git_call::tests::Trap;

pub(super) fn put(root: &Path, name: &str, text: impl AsRef<[u8]>) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub(super) async fn commit_all(root: &Path) -> String {
    let git = Git::new(root);
    git.run(&["add", "-A"]).await.unwrap();
    git.run(&["commit", "-qm", "user commit"]).await.unwrap();
    git.oid("HEAD").await.unwrap()
}

/// A repository inside the project that the project knows by its commit.
pub(super) async fn refer(root: &Path, name: &str) {
    let inner = root.join(name);
    put(&inner, "file", "inner\n");
    Git::new(&inner).run(&["init", "-q"]).await.unwrap();
    let entry = format!("160000,{},{name}", commit_all(&inner).await);
    let git = Git::new(root);
    git.run(&["update-index", "--add", "--cacheinfo", &entry])
        .await
        .unwrap();
    git.run(&["commit", "-qm", "refer"]).await.unwrap();
}

fn names(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|row| row["path"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn a_copy_has_every_unsaved_file_except_secrets_and_packages() {
    let repo = Repo::new().await;
    put(&repo.root, "gone", "x");
    let head = commit_all(&repo.root).await;
    fs::remove_file(repo.root.join("gone")).unwrap();
    for name in [
        ".github/workflows/ci.yml",
        ".env.example",
        ".prettierrc",
        "src/새 파일.js",
        ":(top)*[odd].txt",
        ".env",
        "deploy.key",
        "web/node_modules/a/index.js",
    ] {
        put(&repo.root, name, name);
    }
    put(&repo.root, "shared", "staged\n");
    let source = Git::new(&repo.root);
    source.run(&["add", "shared"]).await.unwrap();
    let staged = source.run(&["write-tree"]).await.unwrap();
    put(&repo.root, "shared", "unsaved\n");
    symlink("shared", repo.root.join("link")).unwrap();

    let (mut record, path) = repo.start().await;
    for name in [
        ".github/workflows/ci.yml",
        ".env.example",
        ".prettierrc",
        "src/새 파일.js",
        ":(top)*[odd].txt",
    ] {
        assert_eq!(fs::read_to_string(path.join(name)).unwrap(), name);
    }
    assert_eq!(
        fs::read_to_string(path.join("shared")).unwrap(),
        "unsaved\n"
    );
    assert!(!path.join("gone").exists());
    let mut left_out = names(&record["leftOut"]);
    left_out.sort_unstable();
    assert_eq!(
        left_out,
        [".env", "deploy.key", "link", "web/node_modules/a/index.js"]
    );
    assert!(!path.join(".env").exists() && !path.join("web").exists());

    // The result comes back as an ordinary unsaved change.
    put(&path, "shared", "unsaved\nagent\n");
    put(&path, ".github/workflows/ci.yml", "changed by the agent");
    fs::remove_file(path.join(".prettierrc")).unwrap();
    let result = repo.deliver(&mut record).await;
    assert_eq!(result["patched"], true);
    assert_eq!(result["combined"], json!([]));
    assert_eq!(repo.read("shared"), "unsaved\nagent\n");
    assert_eq!(
        repo.read(".github/workflows/ci.yml"),
        "changed by the agent"
    );
    assert!(!repo.root.join(".prettierrc").exists());
    assert_eq!(repo.read(".env"), ".env");
    assert_eq!(source.oid("HEAD").await.unwrap(), head);
    assert_eq!(source.run(&["write-tree"]).await.unwrap(), staged);
    // A crash after publication repeats it without a trace.
    assert_eq!(repo.publish(&record).await.unwrap()["changed"], true);
    assert_eq!(repo.read("shared"), "unsaved\nagent\n");
}

#[tokio::test]
async fn a_copy_starts_without_what_a_failed_attempt_left_behind() {
    let repo = Repo::new().await;
    put(&repo.root, ".gitattributes", "*.txt text eol=crlf\n");
    put(&repo.root, "gone/deep.txt", "g\r\n");
    commit_all(&repo.root).await;
    // The files as they were, beside what the attempt made of them.
    let earlier = Earlier {
        folder: Some(tempfile::tempdir().unwrap()),
        names: ["shared", "gone/deep.txt", "half.txt"]
            .map(str::to_owned)
            .into(),
    };
    let before = earlier.folder.as_ref().unwrap().path();
    put(before, "shared", "unsaved line of the user\n");
    put(before, "gone/deep.txt", "g\r\n");
    put(&repo.root, "shared", "half\n");
    put(&repo.root, "half.txt", "half\r\n");
    fs::remove_dir_all(repo.root.join("gone")).unwrap();
    put(&repo.root, "mine", "since then\n");

    let start = snapshot_without(&repo.root, &earlier).await.unwrap();
    assert_eq!(start["preexisting"], 2);
    let id = Uuid::new_v4().to_string();
    let record = copy(&repo.root, &repo.data, &id, &start).await.unwrap();
    let path = resume(&repo.root, &repo.data, &record).await.unwrap();
    let text = |name: &str| fs::read_to_string(path.join(name)).ok();
    assert_eq!(text("shared").unwrap(), "unsaved line of the user\n");
    assert_eq!(text("gone/deep.txt").unwrap(), "g\r\n");
    assert_eq!(text("mine").unwrap(), "since then\n");
    assert_eq!(text("half.txt"), None);
    // Neither the project nor its staging area took part.
    assert_eq!(repo.read("shared"), "half\n");
    assert!(!repo.root.join("gone").exists());
    let staged = Git::new(&repo.root).run(&["diff", "--cached"]);
    assert_eq!(staged.await.unwrap(), "");
}

#[tokio::test]
async fn work_done_beside_the_copy_never_stands_in_the_way_of_another_file() {
    // The other session saved nothing, committed, or switched the branch.
    for beside in ["unsaved", "committed", "other branch", "detached"] {
        let repo = Repo::new().await;
        put(&repo.root, "both", "1\n2\n3\n4\n5\n6\n7\n8\n");
        commit_all(&repo.root).await;
        let (mut record, path) = repo.start().await;
        put(&path, "agent", "new\n");
        put(&path, "both", "1\n2\n3\n4\n5\n6\n7\nagent\n");
        put(&repo.root, "shared", "user\n");
        put(&repo.root, "both", "user\n2\n3\n4\n5\n6\n7\n8\n");
        let source = Git::new(&repo.root);
        match beside {
            "committed" => drop(commit_all(&repo.root).await),
            "other branch" => drop(source.run(&["switch", "-qc", "other"]).await.unwrap()),
            "detached" => drop(source.run(&["checkout", "-q", "--detach"]).await.unwrap()),
            _ => {}
        }
        let head = source.oid("HEAD").await.unwrap();
        let preview = {
            repo.review(&mut record).await;
            preview(&repo.root, &repo.data, &record).await.unwrap()
        };
        assert_eq!(preview["canMerge"], true, "{beside}");
        assert_eq!(preview["dirtyMain"], false);
        let result = repo.deliver(&mut record).await;
        assert_eq!(result["combined"], json!(["both"]), "{beside}");
        assert_eq!(repo.read("agent"), "new\n");
        assert_eq!(repo.read("shared"), "user\n");
        assert_eq!(repo.read("both"), "user\n2\n3\n4\n5\n6\n7\nagent\n");
        assert_eq!(source.oid("HEAD").await.unwrap(), head, "{beside}");
        cleanup(&repo.root, &repo.data, &record).await.unwrap();
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn a_real_conflict_names_each_file_and_changes_nothing() {
    let repo = Repo::new().await;
    for name in ["edited here", "removed here"] {
        put(&repo.root, name, "old\n");
    }
    put(&repo.root, "old.bin", b"\0old");
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    for (root, text) in [(&repo.root, "mine\n"), (&path, "theirs\n")] {
        put(root, "shared", text);
        put(root, "added", text);
        put(root, "old.bin", format!("\0{text}"));
    }
    put(&repo.root, "edited here", "mine\n");
    fs::remove_file(path.join("edited here")).unwrap();
    fs::remove_file(repo.root.join("removed here")).unwrap();
    put(&path, "removed here", "theirs\n");
    put(&path, "fine", "no conflict\n");
    repo.review(&mut record).await;
    let before = repo.status().await;
    let expected = json!(["added", "edited here", "old.bin", "removed here", "shared"]);
    assert_eq!(
        repo.refusal(repo.publish(&record)).await,
        (CONFLICT, expected.clone())
    );
    assert_eq!(repo.status().await, before);
    assert!(!repo.root.join("fine").exists());

    let shown = preview(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(shown["conflicts"], expected);
    assert_eq!(shown["canMerge"], false);
    let part = |line: u32, current: &str, result: &str| json!([{"line":line,"current":current,"result":result,"truncated":false}]);
    let file = |name: &str| {
        let files = shown["files"].as_array().unwrap();
        files.iter().find(|f| f["path"] == name).unwrap().clone()
    };
    assert_eq!(file("shared")["parts"], part(1, "mine", "theirs"));
    assert_eq!(file("added")["kind"], "added");
    assert_eq!(file("added")["parts"], part(1, "mine", "theirs"));
    assert_eq!(file("edited here")["kind"], "deleted_in_result");
    assert_eq!(file("edited here")["parts"], part(1, "mine", ""));
    assert_eq!(file("removed here")["kind"], "deleted_here");
    assert_eq!(file("removed here")["parts"], part(1, "", "theirs"));
    assert!(file("old.bin")["parts"].is_null());

    // Once the user settles the lines, the same result goes in.
    for name in ["shared", "added", "old.bin", "edited here", "removed here"] {
        let _ = fs::remove_file(repo.root.join(name));
        if name != "edited here" {
            fs::copy(path.join(name), repo.root.join(name)).unwrap();
        }
    }
    repo.publish(&record).await.unwrap();
    assert_eq!(repo.read("fine"), "no conflict\n");
}

#[tokio::test]
async fn a_file_and_a_folder_of_one_name_are_named_as_they_are() {
    let repo = Repo::new().await;
    put(&repo.root, "was", "old\n");
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    // A folder in the project, a file in the result.
    put(&path, "src/new.js", "agent\n");
    put(&repo.root, "src/new.js/inner", "user\n");
    put(&path, "was", "agent\n");
    fs::remove_file(repo.root.join("was")).unwrap();
    put(&repo.root, "was/inner", "user\n");
    // And the other way round.
    put(&path, "both/inner", "agent\n");
    put(&repo.root, "both", "user\n");
    repo.review(&mut record).await;
    let expected = json!(["both", "src/new.js", "was"]);
    let refused = repo.refusal(repo.publish(&record)).await;
    assert_eq!(refused, (CONFLICT, expected.clone()));
    let shown = preview(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(shown["conflicts"], expected);
    let files = shown["files"].as_array().unwrap();
    let kinds: Vec<_> = files.iter().map(|row| row["kind"].clone()).collect();
    assert_eq!(kinds, ["occupied", "occupied", "deleted_here"]);
    let part = json!([{"line":1,"current":"","result":"agent","truncated":false}]);
    assert_eq!(files[2]["parts"], part);
    assert_eq!(repo.read("was/inner"), "user\n");
}

#[tokio::test]
async fn a_new_file_never_replaces_one_the_project_does_not_share() {
    for occupant in ["ignored", "secret", "folder", "linked folder", "file"] {
        let repo = Repo::new().await;
        put(&repo.root, ".gitignore", "ignored\nlocal/\nout\n");
        commit_all(&repo.root).await;
        let (mut record, path) = repo.start().await;
        put(&path, ".gitignore", "local/\n");
        let added = match occupant {
            "ignored" => "ignored",
            "secret" | "file" => "out/new",
            _ => "out",
        };
        put(&path, added, "agent");
        put(&path, "shared", "agent");
        repo.review(&mut record).await;
        let outside = repo.data.join("outside");
        fs::create_dir(&outside).unwrap();
        match occupant {
            "ignored" => put(&repo.root, "ignored", "precious"),
            "secret" => put(&repo.root, "out/new", "precious"),
            "folder" => put(&repo.root, "out/inner", "precious"),
            "file" => put(&repo.root, "out", "precious"),
            _ => symlink(&outside, repo.root.join("out")).unwrap(),
        }
        let refused = repo.refusal(repo.publish(&record)).await;
        assert_eq!(refused, (CONFLICT, json!([added])), "{occupant}");
        assert_eq!(repo.read("shared"), "original\n", "{occupant}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        match occupant {
            "ignored" => assert_eq!(repo.read("ignored"), "precious"),
            "secret" => assert_eq!(repo.read("out/new"), "precious"),
            "folder" => assert_eq!(repo.read("out/inner"), "precious"),
            "file" => assert_eq!(repo.read("out"), "precious"),
            _ => assert!(repo.root.join("out").is_symlink()),
        }
    }
}

#[tokio::test]
async fn a_link_in_the_place_of_a_file_is_named_and_stays() {
    for place in ["src/cart.js", "src"] {
        let repo = Repo::new().await;
        put(&repo.root, "src/cart.js", "old\n");
        commit_all(&repo.root).await;
        let (mut record, path) = repo.start().await;
        put(&path, "src/cart.js", "agent\n");
        put(&path, "shared", "agent\n");
        repo.review(&mut record).await;
        let outside = repo.data.join("outside");
        fs::rename(repo.root.join(place), &outside).unwrap();
        symlink(&outside, repo.root.join(place)).unwrap();
        for commit in [false, true] {
            record["commit"] = json!(commit);
            let refused = repo.refusal(repo.publish(&record)).await;
            assert_eq!(refused, (CONFLICT, json!(["src/cart.js"])), "{place}");
        }
        let shown = preview(&repo.root, &repo.data, &record).await.unwrap();
        assert_eq!(shown["canMerge"], false);
        assert_eq!(shown["conflicts"], json!(["src/cart.js"]));
        assert!(repo.root.join(place).is_symlink());
        assert_eq!(repo.read("src/cart.js"), "old\n");
        assert_eq!(repo.read("shared"), "original\n");
        // The same result arrives once the file is back.
        fs::remove_file(repo.root.join(place)).unwrap();
        fs::rename(&outside, repo.root.join(place)).unwrap();
        repo.publish(&record).await.unwrap();
        assert_eq!(repo.read("src/cart.js"), "agent\n");
    }
}

#[tokio::test]
async fn files_and_folders_can_trade_places_and_change_their_spelling() {
    let repo = Repo::new().await;
    put(&repo.root, "one", "file");
    put(&repo.root, "two/a", "a");
    put(&repo.root, "Name.txt", "old spelling");
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    fs::remove_file(path.join("one")).unwrap();
    put(&path, "one/inner", "folder now");
    fs::remove_dir_all(path.join("two")).unwrap();
    put(&path, "two", "file now");
    fs::remove_file(path.join("Name.txt")).unwrap();
    put(&path, "name.txt", "new spelling");
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("one/inner"), "folder now");
    assert_eq!(repo.read("two"), "file now");
    assert_eq!(repo.read("name.txt"), "new spelling");
}

#[tokio::test]
async fn what_a_result_may_not_carry_stays_in_the_copy_by_name() {
    let repo = Repo::new().await;
    let (mut record, path) = repo.start().await;
    put(&path, "shared", "agent");
    put(&path, ".env", "TOKEN=1");
    symlink("shared", path.join("link")).unwrap();
    let sealed = sealed(&repo.root, &repo.data, &record).await.unwrap();
    let mut left_out = names(&json!(sealed.left_out))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    left_out.sort_unstable();
    assert_eq!(left_out, [".env", "link"]);
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("shared"), "agent");
    assert!(!repo.root.join(".env").exists() && !repo.root.join("link").exists());
    let kept = repo.refusal(cleanup(&repo.root, &repo.data, &record)).await;
    assert_eq!(kept, (UNIQUE, json!([".env", "link"])));
    assert_eq!(fs::read_to_string(path.join(".env")).unwrap(), "TOKEN=1");
}

#[tokio::test]
async fn a_folder_that_became_a_file_leaves_nothing_behind() {
    let repo = Repo::new().await;
    put(&repo.root, "conf/a.txt", "a\n");
    put(&repo.root, "conf/deep/b.txt", "b\n");
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    fs::remove_dir_all(path.join("conf")).unwrap();
    put(&path, "conf", "agent\n");
    let sealed = sealed(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(json!(sealed.left_out), json!([]));
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("conf"), "agent\n");
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
    assert!(!path.exists());
}

#[tokio::test]
async fn a_folder_that_became_a_link_is_named_and_the_rest_arrives() {
    let repo = Repo::new().await;
    for name in ["conf/a.txt", "conf/deep/b.txt", "conf/only-here.txt"] {
        put(&repo.root, name, "old\n");
    }
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    let elsewhere = tempfile::tempdir().unwrap();
    put(elsewhere.path(), "a.txt", "elsewhere\n");
    put(elsewhere.path(), "deep/b.txt", "old\n");
    fs::remove_dir_all(path.join("conf")).unwrap();
    symlink(elsewhere.path(), path.join("conf")).unwrap();
    put(&path, "shared", "agent\n");
    let sealed = sealed(&repo.root, &repo.data, &record).await.unwrap();
    let row = json!([{"path":"conf","reason":"special","label":"링크·특수 파일"}]);
    assert_eq!(json!(sealed.left_out), row);
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("shared"), "agent\n");
    assert_eq!(repo.read("conf/a.txt"), "old\n");
    assert!(repo.root.join("conf/only-here.txt").is_file());
    let kept = repo.refusal(cleanup(&repo.root, &repo.data, &record)).await;
    assert_eq!(kept, (UNIQUE, json!(["conf"])));
    let text = fs::read_to_string(elsewhere.path().join("a.txt")).unwrap();
    assert_eq!(text, "elsewhere\n");
}

#[tokio::test]
async fn only_generated_leftovers_go_away_with_a_merged_copy() {
    let repo = Repo::new().await;
    put(&repo.root, ".gitignore", "target/\nweb/dist/\nnotes\n");
    commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    put(&path, "shared", "agent");
    put(&path, "target/debug/app", "binary");
    put(&path, "web/dist/app.js", "bundle");
    put(&path, "notes", "somebody wrote this");
    repo.deliver(&mut record).await;
    let kept = repo.refusal(cleanup(&repo.root, &repo.data, &record)).await;
    assert_eq!(kept, (UNIQUE, json!(["notes"])));
    fs::remove_file(path.join("notes")).unwrap();
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
    assert!(!path.exists() && !admin(&repo, &record).exists());
}

#[tokio::test]
async fn a_result_over_the_limit_is_refused_with_the_name_of_the_file() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    for i in 0..5_001 {
        put(&path, &format!("many/{i:04}"), "");
    }
    let (code, files) = repo.refusal(seal(&repo.root, &repo.data, &record)).await;
    assert_eq!((code, files), (UNSAFE, json!(["many/5000"])));
    // The user's own files beyond the limit only stay out of the copy.
    fs::rename(path.join("many"), repo.root.join("many")).unwrap();
    put(&repo.root, "shared", "unsaved");
    let (record, path) = repo.start().await;
    assert_eq!(names(&record["leftOut"]), ["many/4999", "many/5000"]);
    assert_eq!(fs::read_to_string(path.join("shared")).unwrap(), "unsaved");
}

#[tokio::test]
async fn a_repeated_run_takes_over_the_current_code_first() {
    let repo = Repo::new().await;
    put(&repo.root, "neighbour", "half fini");
    let (mut record, path) = repo.start().await;
    put(&path, "agent", "mine\n");
    put(&path, "shared", "original\nagent\n");
    repo.review(&mut record).await;
    let start = snapshot(&repo.root).await.unwrap();
    let same = refresh(&repo.root, &repo.data, &record, &start).await;
    assert_eq!(same.unwrap(), None);

    put(&repo.root, "neighbour", "finished\n");
    put(&repo.root, "later", "new\n");
    let start = snapshot(&repo.root).await.unwrap();
    let mut moved = refresh(&repo.root, &repo.data, &record, &start)
        .await
        .unwrap()
        .unwrap();
    let text = |name: &str| fs::read_to_string(path.join(name)).unwrap();
    assert_eq!(text("neighbour"), "finished\n");
    assert_eq!(text("later"), "new\n");
    assert_eq!(text("agent"), "mine\n");
    // The host stopped before it saved the new record: the old one still
    // delivers exactly the work of the run.
    assert_eq!(moved["base"], start["base"]);
    let again = refresh(&repo.root, &repo.data, &record, &start).await;
    assert_eq!(again.unwrap().unwrap()["base"], start["base"]);
    // It stopped right after: Git's position follows on its own.
    resume(&repo.root, &repo.data, &moved).await.unwrap();
    resume(&repo.root, &repo.data, &moved).await.unwrap();
    let inside = Git::new(&path);
    assert_eq!(inside.oid("HEAD").await.unwrap(), start["base"]);
    assert_eq!(
        inside.status("all", false).await.unwrap(),
        " M shared\0?? agent\0"
    );
    // The reviewer saw something else than what is in there now.
    assert_eq!(repo.publish(&moved).await, Err(REVIEW));
    repo.deliver(&mut moved).await;
    assert_eq!(repo.read("shared"), "original\nagent\n");
    assert_eq!(repo.read("neighbour"), "finished\n");
    cleanup(&repo.root, &repo.data, &moved).await.unwrap();
}

#[tokio::test]
async fn a_result_without_a_sealed_review_is_never_published() {
    let repo = Repo::new().await;
    let (mut record, path) = repo.start().await;
    put(&path, "agent", "mine\n");
    let shown = async |record: &Value| {
        let shown = preview(&repo.root, &repo.data, record).await.unwrap();
        ["canMerge", "dirtyWorktree"].map(|key| shown[key].as_bool().unwrap())
    };
    // The way into the project never puts the seal on by itself.
    for seal in [
        Value::Null,
        json!(""),
        json!("no tree"),
        record["base"].clone(),
    ] {
        record["reviewTree"] = seal;
        assert_eq!(shown(&record).await, [false, true]);
        assert_eq!(repo.publish(&record).await, Err(REVIEW));
    }
    repo.review(&mut record).await;
    assert_eq!(shown(&record).await, [true, false]);
    put(&path, "agent", "after the review\n");
    assert_eq!(shown(&record).await, [false, true]);
    assert_eq!(repo.publish(&record).await, Err(REVIEW));
    assert!(!repo.root.join("agent").exists());
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("agent"), "after the review\n");
}

#[tokio::test]
async fn new_code_that_contradicts_the_copy_stops_a_repeated_run_untouched() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    put(&repo.root, "shared", "user\n");
    put(&repo.root, "other", "new\n");
    let start = snapshot(&repo.root).await.unwrap();
    let refused = repo
        .refusal(refresh(&repo.root, &repo.data, &record, &start))
        .await;
    assert_eq!(refused, (CONFLICT, json!(["shared"])));
    assert_eq!(fs::read_to_string(path.join("shared")).unwrap(), "agent\n");
    assert!(!path.join("other").exists());
}

#[tokio::test]
async fn an_agent_that_commits_inside_its_copy_still_delivers_its_files() {
    let repo = Repo::new().await;
    put(&repo.root, "gone", "x");
    let head = commit_all(&repo.root).await;
    let (mut record, path) = repo.start().await;
    let inside = Git::new(&path);
    put(&path, "shared", "committed\n");
    put(&path, "new", "committed\n");
    fs::remove_file(path.join("gone")).unwrap();
    inside.run(&["switch", "-qc", "topic"]).await.unwrap();
    commit_all(&path).await;
    put(&path, "later", "not committed\n");
    repo.deliver(&mut record).await;
    assert_eq!(repo.read("shared"), "committed\n");
    assert_eq!(repo.read("new"), "committed\n");
    assert_eq!(repo.read("later"), "not committed\n");
    assert!(!repo.root.join("gone").exists());
    assert_eq!(Git::new(&repo.root).oid("HEAD").await.unwrap(), head);
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
    assert!(!path.exists());
    // Any other position in the history belongs to another record.
    let (record, path) = repo.start().await;
    let orphan = Git::new(&path)
        .run(&["commit-tree", "HEAD^{tree}", "-m", "unrelated"])
        .await
        .unwrap();
    Git::new(&path)
        .run(&["update-ref", "--no-deref", "HEAD", &orphan])
        .await
        .unwrap();
    assert_eq!(resume(&repo.root, &repo.data, &record).await, Err(CHANGED));
}

#[tokio::test]
async fn an_agent_that_amends_a_commit_inside_its_copy_still_delivers_its_files() {
    for unsaved in [false, true] {
        let repo = Repo::new().await;
        put(&repo.root, "last", "of the user\n");
        let head = commit_all(&repo.root).await;
        if unsaved {
            put(&repo.root, "last", "not committed\n");
        }
        let kept = repo.read("last");
        let (mut record, path) = repo.start().await;
        let inside = Git::new(&path);
        put(&path, "shared", "agent\n");
        let amend = ["commit", "-qa", "--amend", "-m", "amended"];
        inside.run(&["switch", "-qc", "topic"]).await.unwrap();
        inside.run(&amend).await.unwrap();
        inside.run(&["reset", "-q"]).await.unwrap();
        put(&path, "new", "agent\n");
        commit_all(&path).await;
        repo.deliver(&mut record).await;
        assert_eq!(repo.read("shared"), "agent\n");
        assert_eq!(repo.read("new"), "agent\n");
        assert_eq!(repo.read("last"), kept);
        assert_eq!(Git::new(&repo.root).oid("HEAD").await.unwrap(), head);
        // Notes that end earlier do not tell what happened in there.
        let notes = admin(&repo, &record).join("logs/HEAD");
        let text = fs::read_to_string(&notes).unwrap();
        let first = text.lines().next().unwrap();
        fs::write(&notes, format!("{first}\n")).unwrap();
        let refused = resume(&repo.root, &repo.data, &record).await;
        assert_eq!(refused, Err(CHANGED));
        fs::write(&notes, text).unwrap();
        cleanup(&repo.root, &repo.data, &record).await.unwrap();
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn a_copy_without_the_last_commit_says_so_and_never_takes_it_back() {
    let back: [&[&[&str]]; 3] = [
        &[&["reset", "-q", "--hard", "HEAD~1"]],
        &[&["checkout", "-q", "HEAD~1"]],
        // A commit on top looks like an amended one.
        &[
            &["reset", "-q", "--hard", "HEAD~1"],
            &["commit", "-q", "--allow-empty", "-m", "on top"],
        ],
    ];
    for steps in back {
        let repo = Repo::new().await;
        put(&repo.root, "last", "of the user\n");
        commit_all(&repo.root).await;
        let (record, path) = repo.start().await;
        for step in steps {
            Git::new(&path).run(step).await.unwrap();
        }
        put(&path, "shared", "agent\n");
        let refused = refusal::scope(sealed(&repo.root, &repo.data, &record)).await;
        let Err((code, details)) = refused else {
            panic!("not refused: {steps:?}");
        };
        assert_eq!(code, CHANGED, "{steps:?}");
        let said = refusal::sentence("", &details);
        assert!(said.starts_with("작업 사본의 커밋이"), "{said}");
        assert!(path.join("shared").exists());
        assert_eq!(repo.read("last"), "of the user\n");
    }
}

#[tokio::test]
async fn commits_are_made_only_when_asked_for_and_only_on_an_unmoved_branch() {
    for beside in ["elsewhere", "same file", "other branch"] {
        let repo = Repo::new().await;
        let (mut record, path) = repo.committing().await;
        let source = Git::new(&repo.root);
        put(&path, "shared", "original\nagent\n");
        let mut head = source.oid("HEAD").await.unwrap();
        match beside {
            "elsewhere" => put(&repo.root, "unsaved", "user"),
            "same file" => put(&repo.root, "shared", "user\noriginal\n"),
            _ => drop(source.run(&["switch", "-qc", "other"]).await.unwrap()),
        }
        let result = repo.deliver(&mut record).await;
        assert_eq!(result["patched"].is_null(), beside == "elsewhere");
        if beside == "elsewhere" {
            head = result["head"].as_str().unwrap().to_owned();
            assert_eq!(repo.status().await, "?? unsaved\0");
        }
        assert_eq!(source.oid("HEAD").await.unwrap(), head, "{beside}");
        let text = repo.read("shared");
        let expected = match beside {
            "same file" => "user\noriginal\nagent\n",
            _ => "original\nagent\n",
        };
        assert_eq!(text, expected);
    }
}

#[tokio::test]
async fn a_new_hidden_file_is_committed_only_with_a_word_of_the_user() {
    let (known, new) = (".tool/known.json", ".tool/session.json");
    for confirmed in [json!(null), json!(["shared"]), json!([new])] {
        let repo = Repo::new().await;
        put(&repo.root, known, "one\n");
        let head = commit_all(&repo.root).await;
        let (mut record, path) = repo.committing().await;
        for name in ["shared", known, new] {
            put(&path, name, "agent\n");
        }
        repo.review(&mut record).await;
        // Whoever reviews the result hears about the file.
        let files = changes(&repo.root, &record).await.unwrap()["files"].clone();
        let marked = files.as_array().unwrap().iter();
        let marked: Vec<_> = marked.filter(|row| !row["reason"].is_null()).collect();
        assert_eq!((marked.len(), &marked[0]["path"]), (1, &json!(new)));
        assert_eq!(marked[0]["reason"], "unfamiliar");
        let shown = preview(&repo.root, &repo.data, &record).await.unwrap();
        assert_eq!(
            (names(&shown["undecided"]), &shown["canMerge"]),
            (vec![new], &json!(true))
        );

        record["commitFiles"] = confirmed.clone();
        let result = repo.publish(&record).await.unwrap();
        let agreed = confirmed == json!([new]);
        assert_eq!(result["commit"].is_object(), agreed);
        let now = Git::new(&repo.root).oid("HEAD").await.unwrap();
        assert_eq!(now != head, agreed);
        // Nothing of the result is lost either way.
        for name in ["shared", known, new] {
            assert_eq!(repo.read(name), "agent\n");
        }
        let left = if agreed { vec![] } else { vec![new] };
        assert_eq!(names(&result["uncommitted"]), left);
        let status = [
            " M .tool/known.json\0 M shared\0?? .tool/session.json\0",
            "",
        ];
        assert_eq!(repo.status().await, status[usize::from(agreed)]);
    }
    // Without commits there is nothing to ask.
    let repo = Repo::new().await;
    let (mut record, path) = repo.start().await;
    put(&path, new, "agent\n");
    repo.review(&mut record).await;
    let shown = preview(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(shown["undecided"], json!([]));
    assert!(repo.publish(&record).await.unwrap()["uncommitted"].is_null());
}

#[tokio::test]
async fn the_merge_of_a_branch_waits_for_files_that_a_commit_asks_about() {
    let repo = Repo::new().await;
    put(&repo.root, ".npmrc", "registry=one\n");
    let head = commit_all(&repo.root).await;
    let sibling = repo.root.with_file_name("other");
    let source = Git::new(&repo.root);
    let add = ["worktree", "add", "-b", "topic", "--"];
    let add = [&add[..], &[sibling.to_str().unwrap()]].concat();
    source.run(&add).await.unwrap();
    let sibling = sibling.canonicalize().unwrap();
    for name in [".npmrc", ".mcp.json", "prod.tfvars", "feature"] {
        put(&sibling, name, "new\n");
    }
    commit_all(&sibling).await;
    let asked = [".mcp.json", "prod.tfvars"];
    let answers = [Value::Null, json!([".mcp.json", "feature"]), json!(asked)];
    let merge = |files| sibling_merge(&repo.root, &repo.data, &sibling, files);
    let shown = merge(None).await.unwrap();
    assert_eq!(
        (names(&shown["undecided"]), &shown["canMerge"]),
        (asked.into(), &json!(true))
    );
    for (files, left) in answers.iter().zip([&asked[..], &asked[1..]]) {
        let refused = repo.refusal(merge(Some(files))).await;
        assert_eq!(refused, ("COMMIT_CONFIRM", json!(left)));
        assert_eq!(source.oid("HEAD").await.unwrap(), head);
        assert!(!repo.root.join("feature").exists());
    }
    assert_eq!(merge(Some(&answers[2])).await.unwrap()["merged"], true);
    assert_ne!(source.oid("HEAD").await.unwrap(), head);
    assert_eq!(repo.read(".mcp.json"), "new\n");
}

#[tokio::test]
async fn a_secret_that_is_only_in_the_index_never_gets_into_a_copy() {
    let repo = Repo::new().await;
    for name in [".npmrc", "prod.tfvars", ".tool/state.json", "notes"] {
        put(&repo.root, name, "token\n");
    }
    let source = Git::new(&repo.root);
    let staged = ["add", ".npmrc", ".tool/state.json", "notes"];
    source.run(&staged).await.unwrap();
    let announced = ["add", "--intent-to-add", "prod.tfvars"];
    source.run(&announced).await.unwrap();
    let (record, path) = repo.start().await;
    assert_eq!(names(&record["leftOut"]), [".npmrc", "prod.tfvars"]);
    for (name, there) in [
        (".npmrc", false),
        ("prod.tfvars", false),
        (".tool/state.json", true),
        ("notes", true),
    ] {
        assert_eq!(path.join(name).exists(), there, "{name}");
    }
}

#[tokio::test]
async fn a_file_saved_in_the_last_moment_stops_the_whole_write() {
    let repo = Repo::new().await;
    put(&repo.root, "other", "old\n");
    let head = commit_all(&repo.root).await;
    let source = Git::new(&repo.root);
    let now = Capture::take(&repo.root, &head, Owner::User).await.unwrap();
    let (record, path) = repo.start().await;
    put(&path, "other", "agent\n");
    put(&path, "shared", "agent\n");
    let result = seal(&repo.root, &repo.data, &record).await.unwrap();
    put(&repo.root, "shared", "saved just now\n");
    let done = crate::isolation::arrival::renew(source, &repo.data, &now, &result).await;
    assert!(!done.unwrap());
    assert_eq!(repo.read("other"), "old\n");
    assert_eq!(repo.read("shared"), "saved just now\n");
    assert_eq!(source.oid("HEAD").await.unwrap(), head);
}

#[tokio::test]
async fn a_repository_inside_is_named_and_its_settings_start_nothing() {
    let (repo, trap) = (Repo::new().await, Trap::new());
    let inside = ["linked/deep", "linked", "loose"].map(|name| repo.root.join(name));
    for dir in &inside {
        fs::create_dir_all(dir).unwrap();
        Trap::mark_files(dir);
        git_call::tests::repository(dir);
    }
    git_call::tests::run(&repo.root, &["add", "linked"]);
    git_call::tests::run(&repo.root, &["commit", "-qm", "inner"]);
    for dir in &inside {
        trap.arm(dir);
        // The same size: Git has to read the file to tell.
        put(dir, "lib.txt", "two\n");
    }
    let (mut record, path) = repo.start().await;
    let mut left_out = names(&record["leftOut"]);
    left_out.sort_unstable();
    assert_eq!(left_out, ["linked", "loose/"]);
    assert_eq!(record["leftOut"][0]["reason"], "repository");
    put(&path, "shared", "agent\n");
    repo.deliver(&mut record).await;
    cleanup(&repo.root, &repo.data, &record).await.unwrap();

    // An agent can put one with settings of its own into the copy.
    let (mut record, path) = repo.start().await;
    let place = path.join("linked");
    Trap::mark_files(&place);
    git_call::tests::repository(&place);
    trap.arm(&place);
    put(&place, "lib.txt", "two\n");
    put(&path, "shared", "again\n");
    repo.deliver(&mut record).await;
    let kept = cleanup(&repo.root, &repo.data, &record);
    assert_eq!(repo.refusal(kept).await, (UNIQUE, json!(["linked"])));
    let folder = repo.data.join("recovery/set");
    fs::create_dir_all(&folder).unwrap();
    discard(&repo.root, &repo.data, &record, &folder, "result")
        .await
        .unwrap();
    let kept = fs::read_to_string(folder.join("result/linked/lib.txt"));
    assert_eq!(kept.unwrap(), "two\n");
    assert_eq!(repo.read("shared"), "again\n");
    assert_eq!(repo.read("linked/deep/lib.txt"), "two\n");
    assert_eq!(trap.sprung(), None);
}

// A copy has an empty folder in the place of such a repository, and Git says
// nothing about files that somebody puts there.
#[tokio::test]
async fn work_in_the_place_of_another_repository_arrives_or_is_named() {
    type Arrange = fn(&Repo, &Path);
    let repo = Repo::new().await;
    refer(&repo.root, "vendor").await;
    let layouts: [(&str, Arrange); 4] = [
        ("empty", |_, _| {}),
        ("damaged", |_, place| put(place, ".git/config", "")),
        ("a link to nowhere", |_, place| {
            put(place, ".git", "gitdir: /nowhere\n")
        }),
        ("a link to the project itself", |repo, place| {
            let project = repo.root.canonicalize().unwrap().join(".git");
            put(place, ".git", format!("gitdir: {}\n", project.display()));
        }),
    ];
    for (layout, arrange) in layouts {
        for name in ["vendor", "loose"] {
            let (mut record, path) = repo.start().await;
            arrange(&repo, &path.join(name));
            let file = format!("{name}/dist/file.js");
            put(&path, &file, "agent\n");
            put(&path, "shared", format!("{layout} {name}\n"));
            repo.deliver(&mut record).await;
            if repo.root.join(&file).exists() {
                fs::remove_dir_all(repo.root.join(name)).unwrap();
                continue;
            }
            let kept = cleanup(&repo.root, &repo.data, &record);
            let (code, named) = repo.refusal(kept).await;
            assert_eq!(code, UNIQUE, "{layout} {name}");
            assert_eq!(named[0].as_str().unwrap().trim_end_matches('/'), name);
            assert_eq!(fs::read_to_string(path.join(&file)).unwrap(), "agent\n");
        }
    }
    // An untouched folder is no reason to keep a copy.
    let (mut record, path) = repo.start().await;
    put(&path, "shared", "agent\n");
    repo.deliver(&mut record).await;
    cleanup(&repo.root, &repo.data, &record).await.unwrap();
    assert_eq!(repo.read("vendor/file"), "inner\n");
}

#[tokio::test]
async fn settings_that_start_programs_and_an_unfinished_merge_refuse_a_copy() {
    let repo = Repo::new().await;
    let source = Git::new(&repo.root);
    source
        .run(&["config", "filter.example.clean", "touch ran"])
        .await
        .unwrap();
    let Err((code, details)) = refusal::scope(snapshot(&repo.root)).await else {
        panic!("not refused");
    };
    assert_eq!(code, UNSAFE);
    assert_eq!(details, [("setting", json!("filter.example.clean"))]);
    source
        .run(&["config", "--unset", "filter.example.clean"])
        .await
        .unwrap();
    put(&repo.root, ".git/MERGE_HEAD", "");
    assert_eq!(snapshot(&repo.root).await, Err(DIRTY));
    fs::remove_file(repo.root.join(".git/MERGE_HEAD")).unwrap();
    // Another Git command finishes within a moment.
    let lock = repo.root.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    let release = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        fs::remove_file(&lock).unwrap();
    };
    let (start, ()) = tokio::join!(snapshot(&repo.root), release);
    start.unwrap();
}

#[tokio::test]
async fn a_lock_that_stays_is_named_and_not_called_a_merge() {
    let repo = Repo::new().await;
    let (record, path) = repo.start().await;
    let source = Git::new(&repo.root);
    let own = Git::new(&path);
    let admin = own.run(&["rev-parse", "--absolute-git-dir"]).await.unwrap();
    let admin = PathBuf::from(admin);
    let copy = format!(".git/worktrees/{}", record["id"].as_str().unwrap());
    for in_copy in [false, true] {
        let (lock, name) = if in_copy {
            (admin.join("HEAD.lock"), format!("{copy}/HEAD.lock"))
        } else {
            (repo.root.join(".git/index.lock"), ".git/index.lock".into())
        };
        fs::write(&lock, "").unwrap();
        let refused = refusal::scope(async {
            if in_copy {
                resume(&repo.root, &repo.data, &record).await.map(drop)
            } else {
                snapshot(&repo.root).await.map(drop)
            }
        });
        let (code, details) = refused.await.unwrap_err();
        assert_eq!(code, DIRTY);
        let text = refusal::text(code).unwrap().1;
        let said = refusal::sentence(text, &details);
        assert!(said.contains("다른 Git 작업"), "{said}");
        assert!(said.ends_with(&format!("잠금 파일: {name}")), "{said}");
        fs::remove_file(&lock).unwrap();
    }
    // An unfinished merge has the general sentence.
    fs::write(repo.root.join(".git/MERGE_HEAD"), "").unwrap();
    let refused = refusal::scope(source.idle()).await;
    assert_eq!(refused, Err((DIRTY, Vec::new())));
}

#[tokio::test]
async fn line_endings_of_the_checkout_survive_the_way_back() {
    for autocrlf in [false, true] {
        let repo = Repo::new().await;
        let source = Git::new(&repo.root);
        if autocrlf {
            source
                .run(&["config", "core.autocrlf", "true"])
                .await
                .unwrap();
            source
                .run(&["config", "core.safecrlf", "true"])
                .await
                .unwrap();
        } else {
            put(&repo.root, ".git/info/attributes", "*.txt text eol=crlf\n");
        }
        put(&repo.root, "new.txt", "user\r\n");
        put(&repo.root, "untouched.txt", "a\r\nb\r\n");
        let (mut record, path) = repo.start().await;
        assert_eq!(fs::read(path.join("new.txt")).unwrap(), b"user\r\n");
        put(&path, "new.txt", "user\r\nagent\r\n");
        repo.deliver(&mut record).await;
        assert_eq!(repo.read("new.txt"), "user\r\nagent\r\n");
        assert_eq!(repo.read("untouched.txt"), "a\r\nb\r\n");
    }
}
