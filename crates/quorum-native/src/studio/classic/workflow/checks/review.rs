use super::*;
use crate::studio::classic::devtools::{CommandScope, agent_grant};
use handout::{Versions, handout};
use std::path::PathBuf;
mod handout;
mod impact;

// A review of what this run changed on this computer.
fn reviews_edits(n: &Value, st: &Value) -> bool {
    n["classic"] == true
        && n["write"] == true
        && n["batch"].is_string()
        && n["id"].is_string()
        && st["role"] == "review"
        && st["write"] != true
        && st["status"] == "running"
        && n["demo"] != true
        && n["remote"] != true
}

// Discovery cannot expand a queued check or correction.
fn selects_tests(n: &Value, st: &Value) -> bool {
    (n["autoReview"] == true
        || n["mode"] == "ship"
        || n["automatic"] == true && n["requiresEdit"] == true)
        && n["transfer"] != true
        && n["automationId"].is_null()
        && n["followupId"].is_null()
        && n["mailId"].is_null()
        && !st["reviewCorrection"].is_object()
        && rows(&st["pendingVerification"]).is_empty()
        && rows(&st["pendingCheckIds"]).is_empty()
}

fn permitted(path: &str) -> bool {
    path.len() <= 320
        && crate::source::allowed(path)
        && !rooms::contains_credential(path)
        && !path.split('/').any(|part| {
            let part = part.to_ascii_lowercase();
            matches!(
                part.as_str(),
                "target" | "build" | "dist" | "coverage" | "private_key" | "__pycache__"
            ) || [".secret", ".kdbx", ".sqlite", ".db"]
                .iter()
                .any(|ext| part.ends_with(*ext))
        })
}

// The checkpoints are newest first. Only a continuous sequence of edits is one
// change, so that nobody else's edit in between is taken for the run's own.
fn fold(store: &Path, records: &[Value]) -> (Versions, impact::Changes) {
    let mut versions = Versions::new();
    let mut scope = impact::Changes::default();
    scope.incomplete |= records.len() >= crate::undo::REVIEW_HISTORY;
    for record in records {
        // Files that already have a later version come first in the byte budget.
        let known = |c: &Value| c["path"].as_str().is_some_and(|p| versions.contains_key(p));
        let mut indices: Vec<_> = rows(&record["changes"])
            .iter()
            .enumerate()
            .filter(|(_, c)| c["undone"] == false && c["path"].as_str().is_some_and(permitted))
            .map(|(index, c)| (!known(c), index))
            .collect();
        indices.sort_unstable();
        let indices: Vec<_> = indices.into_iter().map(|(_, i)| i).take(250).collect();
        scope.observe(record, indices.len());
        let Ok(files) = crate::undo::review_files(store, record, &indices) else {
            scope.incomplete = true;
            continue;
        };
        scope.incomplete |= files.len() != indices.len();
        for (path, before, after) in files {
            scope.include(&path, &before, &after);
            match versions.get_mut(&path) {
                Some((first, _)) if *first == after => *first = before,
                Some(_) => scope.incomplete = true,
                None => drop(versions.insert(path, (before, after))),
            }
        }
    }
    scope.finish();
    (versions, scope)
}

/// What the live room holds for this review.
struct Stored {
    store: PathBuf,
    main: PathBuf,
    checkpoints: Vec<Value>,
    grant: Option<usize>,
}

impl Stored {
    fn read(shared: &Shared, id: &str, n: &Value, st: &Value, project: &Path) -> Option<Self> {
        let s = shared.lock().ok()?;
        let room = rows(&s.data["rooms"]).iter().find(|r| r["id"] == id)?;
        let live = &room["nativeRun"];
        if s.remote_room(room)
            || ["batch", "id", "isolated", "worktree"]
                .iter()
                .any(|key| live[*key] != n[*key])
            || room["workspace"].as_str() != s.project.to_str()
        {
            return None;
        }
        let grant = rows(&live["steps"])
            .iter()
            .position(|step| {
                step["role"] == "review"
                    && st["stepId"].is_string()
                    && step["stepId"] == st["stepId"]
            })
            .filter(|&index| {
                matches!(
                    agent_grant(&s, id, index, project),
                    Ok((CommandScope::ReadOnlyVerify, _))
                )
            });
        let checkpoints = review_checkpoints(room, n)
            .filter(|_| n["isolated"] != true)
            .take(crate::undo::REVIEW_HISTORY)
            .cloned()
            .collect();
        Some(Self {
            store: s.file.clone(),
            main: s.project.clone(),
            checkpoints,
            grant,
        })
    }
}

/// The changes that a reviewer has to judge, and the tests to begin with.
pub(crate) async fn review_diff(
    shared: &Shared,
    id: &str,
    n: &Value,
    st: &Value,
    project: &Path,
) -> (String, Value) {
    if !reviews_edits(n, st) {
        return Default::default();
    }
    let Some(stored) = Stored::read(shared, id, n, st, project) else {
        return Default::default();
    };
    let Stored {
        store,
        main,
        checkpoints,
        grant,
    } = stored;
    let file = store.clone();
    let (versions, mut changes) =
        crate::studio::classic::project_read(move || Ok(fold(&file, &checkpoints)))
            .await
            .unwrap_or_default();
    let mut diff = handout(n, project, &versions).await;
    let asked = n["autoReview"] == true || n["mode"] == "ship";
    if !selects_tests(n, st) || !asked && grant.is_none() {
        return (diff, Value::Null);
    }
    changes.incomplete |= rows(&n["steps"]).iter().any(|s| {
        s["write"] == true
            && s["undo"]
                .as_str()
                .is_some_and(|v| !matches!(v, "ready" | "partial"))
    });
    let selection = if n["isolated"] == true {
        impact::isolated(project, &main, &store, n, grant.is_some()).await
    } else {
        impact::recommend(project, changes, grant.is_some()).await
    };
    if grant.is_some()
        && Stored::read(shared, id, n, st, project).is_none_or(|live| live.grant != grant)
    {
        return Default::default();
    }
    impact::guide(&mut diff, &selection);
    (diff, selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn record(store: &Path, before: &str, after: &str) -> Value {
        multi_record(store, &["src/main.rs"], before, after)
    }

    pub(super) fn multi_record(store: &Path, paths: &[&str], before: &str, after: &str) -> Value {
        let id = uuid();
        let image = |s: &str| json!({"mode":420,"data":STANDARD.encode(s)});
        let files: Vec<_> = paths
            .iter()
            .map(|path| json!({"path":path,"before":image(before),"after":image(after)}))
            .collect();
        let changes: Vec<_> = paths
            .iter()
            .map(|path| json!({"path":path,"undone":false}))
            .collect();
        let data = json!({"rows":files}).to_string();
        quorum_files::create(&store.with_file_name(format!("undo-{id}.json")), &data).unwrap();
        json!({"id":id,"hash":format!("{:x}",Sha256::digest(&data)),"changes":changes})
    }

    fn version(before: &str, after: &str) -> Option<(String, String)> {
        Some((before.to_owned(), after.to_owned()))
    }

    #[test]
    fn continued_edits_are_one_change() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("native-rooms.json");
        let paths = ["a.rs", "b.rs", "c.rs", "d.rs", "src/main.rs"];
        let older = multi_record(&file, &paths, "original", "middle");
        let latest = record(&file, "middle", "final");
        let (versions, scope) = fold(&file, &[latest, older]);
        assert!(!scope.incomplete);
        assert_eq!(versions.len(), 5);
        assert_eq!(
            versions.get("src/main.rs").cloned(),
            version("original", "final")
        );
        assert_eq!(versions.get("a.rs").cloned(), version("original", "middle"));
    }

    #[test]
    fn undone_foreign_and_damaged_checkpoints_are_no_change_of_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("native-rooms.json");
        let mut latest = record(&file, "middle", "new");
        let foreign = record(&file, "somebody", "else");
        let (versions, scope) = fold(&file, &[latest.clone(), foreign]);
        assert_eq!(
            versions.get("src/main.rs").cloned(),
            version("middle", "new")
        );
        assert!(scope.incomplete);
        latest["changes"][0]["undone"] = json!(true);
        assert!(fold(&file, &[latest.clone()]).0.is_empty());
        latest["changes"][0]["undone"] = json!(false);
        latest["hash"] = json!("mismatch");
        let (versions, scope) = fold(&file, &[latest]);
        assert!(versions.is_empty() && scope.incomplete);
    }

    #[tokio::test]
    async fn undone_or_reverted_edits_have_no_test_recommendations() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().canonicalize().unwrap();
        let file = root.join("native-rooms.json");
        let old = record(&file, "before", "after");
        let revert = record(&file, "after", "before");
        let (versions, changes) = fold(&file, &[revert, old]);
        assert_eq!(
            versions.get("src/main.rs").cloned(),
            version("before", "before")
        );
        assert!(impact::recommend(&root, changes, false).await.is_null());
    }

    #[tokio::test]
    async fn review_uses_the_active_checkpoint_and_grant_without_replacing_required_checks() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        crate::tools::git_bytes(&root, &["init", "-q"], 1024)
            .await
            .unwrap();
        std::fs::write(root.join(".gitignore"), "ignored.test.js\n").unwrap();
        let source = "export const price = 5;";
        std::fs::write(root.join("price.js"), source).unwrap();
        for test in ["price.test.js", "ignored.test.js"] {
            std::fs::write(root.join(test), "import 'node:test'; import './price.js'").unwrap();
        }
        let app = Studio::open(data.path(), &root, true, None).unwrap();
        let access = json!({"workspace":root, "allowTestShell":true, "fullAccess":false});
        let st = json!({"role":"review","stepId":"review","status":"running","write":false});
        let n = json!({"id":"current","batch":"batch","mode":"work","classic":true,
            "status":"running","steps":[st],
            "write":true,"autoReview":true,"nativeAccess":access,"verifyCommand":"npm test"});
        {
            let mut s = app.lock().unwrap();
            let mut edit = multi_record(&s.file, &["price.js"], "export const price = 1;", source);
            edit["batch"] = n["batch"].clone();
            edit["runId"] = n["id"].clone();
            s.data["rooms"] = json!([{"id":"r","workspace":root,"nativeRun":n,
                "nativeClassicAccess":access,"nativeCheckpoints":[edit]}]);
            s.active.insert(
                "r".into(),
                crate::studio::Live::new(tokio::sync::watch::channel(false).0),
            );
        }
        let (prompt, selection) = review_diff(&app, "r", &n, &st, &root).await;
        if crate::tools::locate("node").is_ok() {
            assert_eq!(
                selection["commands"],
                json!(["node --test price.test.js"]),
                "{selection}"
            );
            assert!(prompt.contains("node --test price.test.js") && prompt.contains("전체 검증"));
        } else {
            assert_eq!(selection["reason"], "runner_unavailable");
        }
        assert!(!prompt.contains("ignored.test.js"));
        let mut ordinary = n.clone();
        ordinary["autoReview"] = json!(false);
        ordinary["automatic"] = json!(true);
        ordinary["requiresEdit"] = json!(true);
        app.lock().unwrap().data["rooms"][0]["nativeRun"] = ordinary.clone();
        let (hint, same) = review_diff(&app, "r", &ordinary, &st, &root).await;
        assert_eq!(same, selection);
        assert!(hint.contains("export const price = 5;"));
        app.lock().unwrap().data["rooms"][0]["nativeRun"] = n.clone();
        let mut retry = st.clone();
        retry["pendingVerification"] = json!([{"check":"A","command":"npm test"}]);
        let (prompt, plan) = review_diff(&app, "r", &n, &retry, &root).await;
        assert!(plan.is_null() && !prompt.contains("node --test"));
        {
            let mut s = app.lock().unwrap();
            assert_eq!(s.data["rooms"][0]["nativeRun"], n);
            s.data["rooms"][0]["nativeClassicAccess"]["allowTestShell"] = json!(false);
        }
        let (prompt, plan) = review_diff(&app, "r", &n, &st, &root).await;
        assert_eq!(plan["mode"], "restricted");
        assert!(!prompt.contains("node --test"));
    }

    #[tokio::test]
    async fn every_review_gets_the_whole_chain_of_edits() {
        let measure = std::env::var_os("QUORUM_BENCH_REVIEW").is_some();
        check_repeated_review(8, 1600, measure).await;
        if measure {
            for (blocks, lines) in [(0, 1600), (1, 1600), (22, 1600), (8, 6400), (22, 6400)] {
                check_repeated_review(blocks, lines, true).await;
            }
        }
    }

    async fn check_repeated_review(blocks: usize, lines: usize, measure: bool) {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let app = Studio::open(data.path(), &root, true, None).unwrap();
        let access = json!({"workspace":root, "allowTestShell":true, "fullAccess":false});
        let st = json!({"role":"review","stepId":"review","status":"running","write":false,
            "reviewCorrection":{"issue":"recheck"}});
        let mut n = json!({"id":"current","batch":"batch","mode":"work","classic":true,
            "status":"running","steps":[st],"automatic":true,"requiresEdit":true,
            "write":true,"nativeAccess":access});
        let file = app.lock().unwrap().file.clone();
        let mut records = vec![multi_record(
            &file,
            &["src/main.rs", "b.rs", "c.rs", "d.rs"],
            "middle",
            "latest",
        )];
        let body = "line\n".repeat(lines);
        for i in 0..blocks {
            let paths: Vec<_> = (0..16).map(|j| format!("src/other-{i}-{j}.rs")).collect();
            let paths: Vec<_> = paths.iter().map(String::as_str).collect();
            records.push(multi_record(&file, &paths, &body, &format!("{body}new")));
        }
        records.push(record(&file, "first", "middle"));
        for item in &mut records {
            item["batch"] = n["batch"].clone();
            item["runId"] = n["id"].clone();
        }
        {
            let mut s = app.lock().unwrap();
            s.data["rooms"] = json!([{"id":"r","workspace":root,"nativeRun":n,
                "nativeClassicAccess":access,"nativeCheckpoints":records}]);
            s.active.insert(
                "r".into(),
                crate::studio::Live::new(tokio::sync::watch::channel(false).0),
            );
            assert!(matches!(
                agent_grant(&s, "r", 0, &root),
                Ok((CommandScope::ReadOnlyVerify, _))
            ));
        }
        for shared in [false, true] {
            use std::hint::black_box;
            n["autoReview"] = json!(shared);
            app.lock().unwrap().data["rooms"][0]["nativeRun"] = n.clone();
            let mut times = Vec::new();
            for round in 0..if measure { 15 } else { 1 } {
                let start = std::time::Instant::now();
                let (diff, plan) =
                    black_box(review_diff(&app, "r", black_box(&n), black_box(&st), &root).await);
                assert!(plan.is_null());
                assert!(
                    diff.contains("-first") && diff.contains("+latest"),
                    "{diff}"
                );
                assert!(!diff.contains("middle\\n") || diff.contains("b.rs"));
                if round >= 2 {
                    times.push(start.elapsed().as_nanos());
                }
            }
            if measure {
                println!(
                    "{}",
                    json!({"shared":shared, "extra_edits":blocks * 16,
                    "bytes_per_side":body.len(), "samples_ns":times})
                );
            }
        }
        // The next request must authenticate the older continuation again.
        app.lock().unwrap().data["rooms"][0]["nativeCheckpoints"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["hash"] = json!("stale");
        let (diff, plan) = review_diff(&app, "r", &n, &st, &root).await;
        assert!(plan.is_null() && diff.contains("-middle") && !diff.contains("-first"));
    }

    #[tokio::test]
    async fn retry_reviews_only_live_batch_and_worktree_across_attempts() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let app = Studio::open(data.path(), project.path(), false, None).unwrap();
        let n = json!({"id":"third","batch":"b","retry":true,"classic":true,"write":true,
            "selectedWorktree":"tree","autoReview":true});
        let st = json!({"role":"review","status":"running","write":false});
        {
            let mut s = app.lock().unwrap();
            let mut first = record(&s.file, "original\n", "intermediate\n");
            first["batch"] = json!("b");
            first["runId"] = json!("first");
            first["worktree"] = json!("tree");
            let mut second = record(&s.file, "intermediate\n", "final\n");
            second["batch"] = json!("b");
            second["runId"] = json!("second");
            second["worktree"] = json!("tree");
            let mut foreign = record(&s.file, "foreign\n", "original\n");
            foreign["batch"] = json!("other");
            foreign["runId"] = json!("other");
            foreign["worktree"] = json!("tree");
            let mut other_tree = foreign.clone();
            other_tree["batch"] = json!("b");
            other_tree["worktree"] = json!("another");
            let mut room = json!({"id":"r","workspace":s.project,"nativeRun":n,
                "nativeCheckpoints":[second,first,foreign,other_tree,
                    {"batch":"other","runId":"third","worktree":"tree","changes":[{"path":"foreign.rs"}]},
                    {"batch":"b","runId":"first","worktree":"tree","changes":[{"path":"undone.rs","undone":true}]}]});
            // Enough later edits to push the original out of the normal undo window.
            for _ in 0..8 {
                room["nativeCheckpoints"].as_array_mut().unwrap().insert(
                    0,
                    json!({"batch":"b","runId":"second","worktree":"tree","changes":[]}),
                );
            }
            s.data["rooms"] = json!([room]);
        }
        let (diff, selection) = review_diff(&app, "r", &n, &st, project.path()).await;
        assert_eq!(selection["mode"], "restricted");
        assert_eq!(selection["changedFiles"], 1);
        assert!(
            diff.contains("-original") && diff.contains("+final"),
            "{diff}"
        );
        assert!(diff.contains("src/main.rs"));
        for absent in ["intermediate", "foreign", "undone.rs"] {
            assert!(!diff.contains(absent), "{absent}: {diff}");
        }
        let mut stale = n.clone();
        stale["id"] = json!("first");
        assert_eq!(
            review_diff(&app, "r", &stale, &st, project.path()).await,
            (String::new(), Value::Null)
        );
    }

    #[test]
    fn only_local_reviews_of_edits_get_the_list() {
        for path in [
            ".env",
            "../x",
            "auth.json",
            "a.pem",
            "db.sqlite",
            "private_key",
        ] {
            assert!(!permitted(path));
        }
        let mut n = json!({"id":"r","batch":"b","write":true,"classic":true});
        let st = json!({"role":"review","status":"running","write":false});
        assert!(reviews_edits(&n, &st) && !selects_tests(&n, &st));
        n["autoReview"] = json!(true);
        assert!(selects_tests(&n, &st));
        n["automationId"] = json!("nightly");
        assert!(reviews_edits(&n, &st) && !selects_tests(&n, &st));
        let writer = json!({"role":"work","status":"running","write":true});
        assert!(!reviews_edits(&n, &writer));
        n["remote"] = json!(true);
        assert!(!reviews_edits(&n, &st));
    }
}
