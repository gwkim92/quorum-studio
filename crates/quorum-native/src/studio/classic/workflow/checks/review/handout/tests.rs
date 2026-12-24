use super::*;
use std::fs;

async fn git(root: &Path, args: &[&str]) -> String {
    let user = ["-c", "user.name=T", "-c", "user.email=t@example.invalid"];
    let args = [&user[..], args].concat();
    let (out, _) = crate::tools::git_bytes(root, &args, 65_536).await.unwrap();
    String::from_utf8(out).unwrap().trim().to_owned()
}

/// A repository with a few files, saved once.
async fn shop() -> (tempfile::TempDir, PathBuf, String) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for (path, text) in [
        ("cart.js", "one\ntwo\nthree\n"),
        ("old.js", "gone\n"),
        ("notes.txt", "note\n"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["commit", "-qm", "one"],
    ] {
        git(&root, args).await;
    }
    let head = git(&root, &["rev-parse", "HEAD"]).await;
    (tmp, root, head)
}

fn run(head: &str, changed: Value) -> Value {
    json!({"recordsEdits":true,"write":true,"priorChanges":{"head":head,"count":0,"files":[]},
        "steps":[{"role":"work","write":true,"editedFiles":changed}]})
}

/// The rows of the own files and the names of the earlier ones.
fn lists(text: &str) -> (Value, Value) {
    let mut lists = text
        .lines()
        .filter(|line| line.starts_with('['))
        .filter_map(|line| serde_json::from_str(line).ok());
    (
        lists.next().unwrap_or_default(),
        lists.next().unwrap_or_default(),
    )
}

#[tokio::test]
async fn a_file_of_an_inner_repository_is_named() {
    let project = crate::undo::inner::Inner::new();
    let head = git(&project.root, &["rev-parse", "HEAD"]).await;
    project.edit(200);
    let run = run(&head, json!([{"path":"sub/part.txt","status":"M"}]));
    let text = handout(&run, &project.root, &Versions::new()).await;
    let (own, _) = lists(&text);
    assert_eq!(own, json!([{"path":"sub/part.txt","status":"M"}]));
}

#[tokio::test]
async fn the_changes_of_a_run_and_earlier_ones_are_two_lists() {
    let (_tmp, root, head) = shop().await;
    // The user had edited two files. The run then changed one of them, another
    // file, a new and a deleted one.
    fs::write(root.join("notes.txt"), "mine\n").unwrap();
    fs::write(root.join("cart.js"), "ONE\ntwo\nTHREE\n").unwrap();
    fs::write(root.join("new.js"), "fresh\n").unwrap();
    fs::write(root.join("empty.js"), "").unwrap();
    fs::remove_file(root.join("old.js")).unwrap();
    let mut run = run(
        &head,
        json!([{"path":"cart.js","status":"M","earlier":true},{"path":"empty.js","status":"A"},
            {"path":"new.js","status":"A"},{"path":"old.js","status":"D"}]),
    );
    run["priorChanges"]["count"] = json!(2);
    run["priorChanges"]["files"] = json!(["cart.js", "notes.txt"]);
    let versions = Versions::from([(
        "cart.js".to_owned(),
        (
            "ONE\ntwo\nthree\n".to_owned(),
            "ONE\ntwo\nTHREE\n".to_owned(),
        ),
    )]);
    let text = handout(&run, &root, &versions).await;
    let (own, earlier) = lists(&text);
    assert_eq!(
        own,
        json!([
            {"path":"cart.js","status":"M","earlierChanges":true,"diff":"@@ -3,1 +3,1 @@\n-three\n+THREE"},
            {"path":"empty.js","status":"A"},
            {"path":"new.js","status":"A","diff":"@@ -0,0 +1,1 @@\n+fresh"},
            {"path":"old.js","status":"D","diff":"@@ -1 +0,0 @@\n-gone"},
        ])
    );
    assert_eq!(earlier, json!(["notes.txt"]));
    assert!(
        text.contains("다른 파일 1개는") && !text.contains("mine"),
        "{text}"
    );

    // Saving the work does not change what the run did.
    git(&root, &["add", "-A"]).await;
    git(&root, &["commit", "-qm", "two"]).await;
    assert_eq!(handout(&run, &root, &versions).await, text);
}

#[tokio::test]
async fn a_private_copy_gets_the_same_two_lists() {
    let (_tmp, root, source) = shop().await;
    fs::write(root.join("notes.txt"), "mine\n").unwrap();
    git(&root, &["commit", "-qam", "what the user had changed"]).await;
    let base = git(&root, &["rev-parse", "HEAD"]).await;
    fs::write(root.join("cart.js"), "one\ntwo\nTHREE\n").unwrap();
    fs::write(root.join("new.js"), "fresh\n").unwrap();
    git(&root, &["add", "-A"]).await;
    let tree = git(&root, &["write-tree"]).await;
    let run = json!({"isolated":true,"worktree":{"sourceHead":source,"base":base,"reviewTree":tree},
        "mergedChanges":{"files":[{"path":"cart.js","before":"","after":" M"},
            {"path":"new.js","before":"","after":"??"}]}});
    // A file that a check wrote afterwards is not part of the result.
    fs::write(root.join("new.js"), "later\n").unwrap();
    let text = handout(&run, &root, &Versions::new()).await;
    let (own, earlier) = lists(&text);
    let three = "@@ -1,3 +1,3 @@\n one\n two\n-three\n+THREE";
    assert_eq!(
        own,
        json!([{"path":"cart.js","status":"M","diff":three},
            {"path":"new.js","status":"A","diff":"@@ -0,0 +1 @@\n+fresh"}])
    );
    assert_eq!(earlier, json!(["notes.txt"]));
}

#[tokio::test]
async fn what_nobody_can_read_or_needs_to_read_is_named_only() {
    let (_tmp, root, head) = shop().await;
    fs::create_dir(root.join("dist")).unwrap();
    let files = ["Cargo.lock", "dist/app.js", "logo.png", "server.key"];
    for path in files {
        fs::write(root.join(path), b"value\0\n").unwrap();
    }
    fs::write(
        root.join("env.js"),
        "a\nconst token = \"9f86d081884c7d65\"\n",
    )
    .unwrap();
    let mut changed: Vec<_> = files.map(|path| json!({"path":path,"status":"A"})).into();
    changed.push(json!({"path":"env.js","status":"A"}));
    let (own, _) = lists(&handout(&run(&head, json!(changed)), &root, &Versions::new()).await);
    for row in rows(&own) {
        assert_eq!(row["diff"], Value::Null, "{row}");
    }
    assert_eq!(rows(&own).len(), 5);
}

// The reviewer is asked to read what has no diff, but never one of these.
#[tokio::test]
async fn a_file_with_secrets_is_marked_and_not_for_reading() {
    let (_tmp, root, head) = shop().await;
    let secret = [".env.local", ".npmrc", "server.key"];
    let mut files = [&secret[..], &[".env.example", "logo.png"]].concat();
    files.sort_unstable();
    for path in &files {
        fs::write(root.join(path), "PORT=3000\n").unwrap();
    }
    fs::write(root.join("logo.png"), b"\0").unwrap();
    let changed = files.iter().map(|path| json!({"path":path,"status":"A"}));
    let run = run(&head, changed.collect());
    let text = handout(&run, &root, &Versions::new()).await;
    let (own, _) = lists(&text);
    for row in rows(&own) {
        let path = row["path"].as_str().unwrap();
        let hidden = secret.contains(&path);
        assert_eq!(row["secret"] == true, hidden, "{row}");
        assert_eq!(row["diff"].is_string(), path == ".env.example", "{row}");
    }
    assert_eq!(rows(&own).len(), files.len());
    assert!(text.contains("secret이 true인 파일") && text.contains("열지 말고"));
    let run = super::tests::run(&head, json!([{"path":"logo.png","status":"A"}]));
    let text = handout(&run, &root, &Versions::new()).await;
    assert!(!text.contains("secret이"), "{text}");
}

#[tokio::test]
async fn no_diff_shows_a_secret_in_a_form_that_was_once_shown() {
    let folder = tempfile::tempdir().unwrap();
    let run = run("", json!([]));
    for removed in [true, false] {
        for cases in source::measured().chunks(SHOWN / 2) {
            let version = |text: &str| match removed {
                true => (text.to_owned(), String::new()),
                false => (String::new(), text.to_owned()),
            };
            let names = (0..cases.len()).map(|at| format!("{at:02}.txt"));
            let files = names.zip(cases.iter().map(|case| version(&case.text)));
            let text = handout(&run, folder.path(), &files.collect()).await;
            let (own, _) = lists(&text);
            // Both are in the order of the names.
            assert_eq!(rows(&own).len(), cases.len());
            for (row, case) in rows(&own).iter().zip(cases) {
                let diff = row["diff"].as_str().unwrap_or_default();
                let mut secrets = case.secrets.iter();
                let left = secrets.any(|secret| diff.contains(secret.as_str()));
                assert!(!left || case.harmless, "{}: {diff}", case.name);
            }
        }
    }
}

// A patch with a secret has always stayed out of the prompt, whatever form its
// value has. The files, the record of an attempt and Git show the same text.
#[tokio::test]
async fn no_diff_shows_more_of_a_secret_than_before() {
    let texts: Vec<_> = secrets::texts().collect();
    let kept_out = |text: &secrets::Text| {
        let lines = text.text.lines().map(|line| format!("+{line}\n"));
        let patch = lines.collect::<String>().replace(['\'', '"'], "");
        rooms::contains_credential(&patch)
    };
    assert!(texts.iter().filter(|text| kept_out(text)).count() > texts.len() / 2);
    let check = |shown: &str, part: &[&secrets::Text]| {
        let (own, _) = lists(shown);
        assert_eq!(rows(&own).len(), part.len());
        for (row, text) in rows(&own).iter().zip(part) {
            let diff = row["diff"].as_str().unwrap_or_default();
            text.assert_hidden(diff);
            if kept_out(text) {
                assert_eq!(row["diff"], Value::Null, "{}", text.text);
            }
        }
    };
    let folder = tempfile::tempdir().unwrap();
    let all: Vec<_> = texts.iter().collect();
    for part in all.chunks(NAMES) {
        let version = |text: &str| ("start\n".to_owned(), format!("start\n{text}\nend\n"));
        let files = part.iter().enumerate();
        let files = files.map(|(at, text)| (format!("{at:03}.txt"), version(&text.text)));
        let run = run("", json!([]));
        check(&handout(&run, folder.path(), &files.collect()).await, part);
    }
    let (_tmp, root, head) = shop().await;
    let some: Vec<_> = texts.iter().step_by(11).collect();
    for (new, part) in some.chunks(SHOWN).enumerate() {
        let mut changed = Vec::new();
        for (at, text) in part.iter().enumerate() {
            let path = format!("{at:03}.txt");
            fs::write(root.join(&path), format!("start\n{}\nend\n", text.text)).unwrap();
            // One half comes from the file, the other one from Git.
            let status = if new % 2 == 0 { "A" } else { "M" };
            changed.push(json!({"path":path,"status":status}));
        }
        git(&root, &["add", "-A"]).await;
        let run = run(&head, json!(changed));
        check(&handout(&run, &root, &Versions::new()).await, part);
    }
}

#[tokio::test]
async fn the_name_of_a_file_shows_no_secret() {
    let (_tmp, root, _) = shop().await;
    let value = "Inv1ntedZq7kP9wLx2";
    let path = format!("notes/password={value} old.txt");
    let version = (String::new(), "one\n".to_owned());
    let versions = Versions::from([(path.clone(), version)]);
    let mut run = run("", json!([]));
    run["priorChanges"]["count"] = json!(1);
    run["priorChanges"]["files"] = json!([format!("api_key={value}.txt")]);
    let text = handout(&run, &root, &versions).await;
    assert!(!text.contains(value), "{text}");
    assert_eq!(lists(&text).0[0]["path"], HIDDEN);
}

#[tokio::test]
async fn a_secret_that_changed_below_its_name_is_not_shown() {
    let (_tmp, root, _) = shop().await;
    let text = |value: &str| format!("one\napi_key=\n    \"{value}\"\ntwo\n");
    let (old, new) = (
        text("Kx7Pq2Lm9Rt4Vw8Zs3Nd6Fg1"),
        text("Hj5Bc0Ty4Ua9We2Qi7Ro6Pz3"),
    );
    fs::write(root.join("cart.js"), &old).unwrap();
    git(&root, &["commit", "-qam", "two"]).await;
    let head = git(&root, &["rev-parse", "HEAD"]).await;
    fs::write(root.join("cart.js"), &new).unwrap();
    let row = json!([{"path":"cart.js","status":"M"}]);
    let from_git = handout(&run(&head, row), &root, &Versions::new()).await;
    let named = json!([{"path":"cart.js","status":"M"}]);
    assert_eq!(lists(&from_git).0, named);
    // Between two attempts only the changed lines are known.
    let versions = Versions::from([("cart.js".to_owned(), (old, new))]);
    let between = handout(&run("", json!([])), &root, &versions).await;
    assert_eq!(lists(&between).0, named);
}

#[tokio::test]
async fn an_attempt_without_a_record_is_named() {
    let (_tmp, root, head) = shop().await;
    let mut run = run(&head, json!("unknown"));
    let text = handout(&run, &root, &Versions::new()).await;
    assert!(text.contains("변경 기록이 남지 않았습니다"), "{text}");
    let versions = Versions::from([("cart.js".to_owned(), ("one\n".into(), "two\n".into()))]);
    let text = handout(&run, &root, &versions).await;
    assert_eq!(
        lists(&text).0,
        json!([{"path":"cart.js","status":"M","diff":"@@ -1,1 +1,1 @@\n-one\n+two"}])
    );
    assert!(text.contains("목록에 없는 변경이 더"), "{text}");
    // An edit that was taken back is no change.
    run["steps"][0]["editedFiles"] = json!([{"path":"cart.js","status":"M"}]);
    let text = handout(&run, &root, &Versions::new()).await;
    assert!(text.contains("바뀐 파일이 없습니다"), "{text}");
}

#[test]
fn small_diffs_stay_whole_and_long_ones_share_the_rest() {
    let row = |path: &str, diff: String| Row {
        path: path.into(),
        edit: Edit::between(&("a".into(), "b".into())),
        diff,
    };
    let line = format!("+{}\n", "긴".repeat(30));
    let small = "+small\n".to_owned();
    let mut rows = vec![
        row("long.js", line.repeat(400)),
        row("packed.js", "x".repeat(30_000)),
        row("small.js", small.clone()),
        row("large.js", line.repeat(300)),
    ];
    share(&mut rows, DIFFS);
    assert_eq!(rows[2].diff, small);
    assert_eq!(rows[1].diff, "");
    for long in [&rows[0].diff, &rows[3].diff] {
        let whole = long.strip_suffix('…').unwrap();
        assert!(
            whole.ends_with(&line) && whole.len() > DIFFS / 4,
            "{}",
            whole.len()
        );
    }
    let total: usize = rows.iter().map(|row| row.diff.len()).sum();
    assert!(total <= DIFFS + 6 && total > DIFFS / 2, "{total}");
}
