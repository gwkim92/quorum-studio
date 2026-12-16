//! Optional, offline comparison with the isolated run's starting commit.
//! These reports belong only to the comparison, never to the review ledger.
use super::*;
use crate::{terminal::Terminal, undo::verification_stamp};
use std::time::Duration;

type Request = (String, String, bool);
type Sample = (String, Value, Option<Value>);

// Reserve the batch budget under the store lock. Two concurrent reviewers
// may have loaded the same snapshot before either issued a command.
pub(super) fn reserve(run: &mut Value, requests: Vec<Request>) -> Vec<Request> {
    if !run["baselineAttempts"].is_array() {
        run["baselineAttempts"] = json!([]);
    }
    let Some(attempts) = run["baselineAttempts"].as_array_mut() else {
        return Vec::new();
    };
    let mut jobs = Vec::new();
    for request in requests {
        if attempts.len() >= 2 {
            break;
        }
        let key = json!(request.0);
        if !attempts.contains(&key) {
            attempts.push(key);
            jobs.push(request);
        }
    }
    jobs
}

fn selected(requests: &[Request]) -> Vec<&Request> {
    let mut seen = std::collections::HashSet::new();
    requests
        .iter()
        .filter(|(scope, command, _)| {
            scope.len() == 64
                && scope.bytes().all(|b| b.is_ascii_hexdigit())
                && Terminal::baseline_allowed(command)
                && seen.insert(scope)
        })
        .take(2)
        .collect()
}

async fn replay(
    root: &Path,
    project: &Path,
    revision: &str,
    requests: Vec<&Request>,
    mut lifetime: watch::Receiver<bool>,
    recheck: impl Fn() -> Result<()>,
) -> Result<Vec<Sample>> {
    let mut lease = None;
    let (cancel, stop) = watch::channel(false);
    let result = {
        let checks = async {
            recheck()?;
            lease = isolation::dependencies::prepare(root, &stop).await?;
            let original = verification_stamp(root).await?;
            let mut collected = vec![];
            for (scope, command, cases) in requests {
                recheck()?;
                if *stop.borrow() {
                    return Err("STOPPED");
                }
                let report = Terminal::baseline_test(root, command, *cases, stop.clone()).await;
                recheck()?;
                if verification_stamp(root).await? != original {
                    return Err("WORKTREE_CHANGED");
                }
                let Ok(report) = report else { continue };
                // A restriction imposed only during comparison could itself
                // break a test. Replay the edited checkout under the same
                // restrictions before attributing any failure to the base.
                let restricted = if report["failed"]
                    .as_array()
                    .is_some_and(|ids| !ids.is_empty())
                {
                    if verification_stamp(project).await? != revision {
                        return Err("WORKTREE_CHANGED");
                    }
                    recheck()?;
                    let current =
                        Terminal::baseline_test(project, command, *cases, stop.clone()).await;
                    recheck()?;
                    if verification_stamp(project).await? != revision {
                        return Err("WORKTREE_CHANGED");
                    }
                    current.ok()
                } else {
                    None
                };
                collected.push((scope.clone(), report, restricted));
            }
            Ok(collected)
        };
        // Signal the child and drain it before relinquishing its
        // dependencies, even on timeout or a user cancellation.
        tokio::pin!(checks);
        let finished = tokio::select! {
            biased;
            _ = lifetime.changed() => None,
            _ = tokio::time::sleep(Duration::from_secs(25)) => None,
            result = &mut checks => Some(result),
        };
        match finished {
            Some(result) => result,
            None => {
                let _ = cancel.send(true);
                let _ = checks.await;
                Err("STOPPED")
            }
        }
    };
    if let Some(lease) = lease {
        lease.release().await;
    }
    result
}

pub(super) async fn sample(
    shared: &Shared,
    id: &str,
    index: usize,
    project: &Path,
    run: &Value,
    requests: &[Request],
    rx: watch::Receiver<bool>,
) -> Vec<Sample> {
    let requests = selected(requests);
    let parent = &run["worktree"];
    if requests.is_empty()
        || run["isolated"] != true
        || run["classic"] != true
        || run["write"] != true
        || !run["batch"].is_string()
        || parent["id"] != run["batch"]
        || parent["path"].as_str() != project.to_str()
        || !run["steps"][index]["baselineWorktree"].is_null()
    {
        return vec![];
    }
    let current = |live: &Value| {
        live["id"] == run["id"]
            && live["batch"] == run["batch"]
            && live["worktree"] == *parent
            && live["nativeAccess"] == run["nativeAccess"]
            && live["steps"][index]["stepId"] == run["steps"][index]["stepId"]
            && live["steps"][index]["agent"] == run["steps"][index]["agent"]
    };
    let granted = || {
        let s = shared.lock().map_err(|_| "STATE")?;
        let (scope, stop) = classic::devtools::agent_grant(&s, id, index, project)?;
        if scope != classic::devtools::CommandScope::ReadOnlyVerify
            || !stop.same_channel(&rx)
            || *rx.borrow()
            || s.project == project
            || !s.data["rooms"].as_array().is_some_and(|rooms| {
                rooms
                    .iter()
                    .any(|r| r["id"] == id && current(&r["nativeRun"]))
            })
        {
            return Err("STALE_RUN");
        }
        Ok((s.project(), s.file.parent().ok_or("DATA_DIR")?.to_owned()))
    };
    let Ok((main, data)) = granted() else {
        return vec![];
    };
    let Ok(revision) = verification_stamp(project).await else {
        return vec![];
    };
    // Record ownership before allocation. On interruption or unsafe cleanup
    // retain this record and never adopt a saved path as a fresh checkout.
    let key = uuid();
    let expected = data.join("worktrees").join(&key);
    if granted().is_err()
        || update(shared, id, |room| {
            let n = &mut room["nativeRun"];
            if !current(n) || !n["steps"][index]["baselineWorktree"].is_null() {
                return Err("STALE_RUN");
            }
            n["steps"][index]["baselineWorktree"] = json!({
                "id":key, "path":expected, "base":parent["base"], "baselineOf":parent["id"]
            });
            Ok(())
        })
        .is_err()
    {
        return vec![];
    }
    let mut samples = vec![];
    let cleanup = match isolation::baseline(&main, &data, parent, &key).await {
        Err(error) => Err(error),
        Ok(tree) => {
            let root = isolation::pristine_baseline(&main, &data, &tree).await;
            if root.as_deref() == Ok(expected.as_path()) && expected != project && expected != main
            {
                samples = replay(&expected, project, &revision, requests, rx.clone(), || {
                    granted().map(drop)
                })
                .await
                .unwrap_or_default();
            }
            isolation::clean_baseline(&main, &data, &tree).await
        }
    };
    let saved = update(shared, id, |room| {
        let step = room["nativeRun"]["steps"]
            .as_array_mut()
            .and_then(|steps| steps.get_mut(index))
            .ok_or("STALE_RUN")?;
        if step["baselineWorktree"]["id"] != key {
            return Err("STALE_RUN");
        }
        if let Err(error) = cleanup {
            step["baselineWorktree"]["error"] = json!(error);
        } else {
            step.as_object_mut()
                .ok_or("INVALID_PLAN")?
                .shift_remove("baselineWorktree");
        }
        Ok(())
    });
    if samples.is_empty()
        || cleanup.is_err()
        || saved.is_err()
        || isolation::resume(&main, &data, parent).await.as_deref() != Ok(project)
        || verification_stamp(project).await.as_ref() != Ok(&revision)
        || granted().is_err()
    {
        return vec![];
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_reviews_share_one_bounded_comparison_budget() {
        let mut run = json!({});
        let request = |s: &str| (s.repeat(64), "npm test".to_owned(), false);
        assert_eq!(reserve(&mut run, vec![request("a")]), [request("a")]);
        assert_eq!(
            reserve(&mut run, vec![request("a"), request("b"), request("c")]),
            [request("b")]
        );
        assert!(reserve(&mut run, vec![request("c")]).is_empty());
    }

    #[test]
    fn only_distinct_executable_test_scopes_are_sampled() {
        let request = |id: &str, command: &str| (id.repeat(64), command.into(), false);
        let inputs = [
            request("1", "npm run build"),
            request("2", "pytest --collect-only"),
            request("3", "node --test ../other.mjs"),
            request("x", "npm test"),
            request("4", "node --test"),
            request("4", "node --test"),
            request("5", "npm test"),
            request("6", "go test ./..."),
        ];
        let selected = selected(&inputs);
        if Terminal::baseline_allowed("npm test") {
            assert_eq!(selected, [&inputs[4], &inputs[6]]);
        } else {
            assert!(selected.is_empty());
        }
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn samples_only_the_registered_base_with_a_live_read_only_grant() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let main = root.join("project");
        let data = root.join("data");
        fs::create_dir(&main).unwrap();
        let app = Studio::open(&data, &main, true, None).unwrap();
        let test = r#"import test from 'node:test';
            import assert from 'node:assert/strict';
            import fs from 'node:fs';
            test('read only', () => {
              assert.throws(() => fs.writeFileSync('unapproved', 'not allowed'));
              assert.equal(process.env.npm_config_offline, 'true');
            });
            test('original failure', () => assert.fail('original'));"#;
        fs::write(main.join("sample.mjs"), test).unwrap();
        fs::write(
            main.join("passing.mjs"),
            "import test from 'node:test'; test('original pass', () => {});",
        )
        .unwrap();
        for args in [
            vec!["init", "-q", "--initial-branch=main"],
            vec!["add", "sample.mjs", "passing.mjs"],
            vec![
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-qm",
                "fixture",
            ],
        ] {
            crate::tools::git_bytes(&main, &args, 4096).await.unwrap();
        }
        let batch = uuid();
        let parent = isolation::prepare(&main, &data, &batch).await.unwrap();
        let project = isolation::resume(&main, &data, &parent).await.unwrap();
        fs::write(
            project.join("sample.mjs"),
            test.replace("original failure", "edited failure"),
        )
        .unwrap();
        let grant = json!({"workspace":main,"fullAccess":false,"allowTestShell":true});
        let mut run = json!({"id":"live","classic":true,"isolated":true,"status":"running",
            "mode":"work","write":true,"requiresEdit":true,"batch":batch,"worktree":parent,
            "steps":[{"stepId":"review","role":"review","write":false,"status":"running","agent":"codex"}],
            "nativeAccess":grant});
        run["nativeAccess"]["isolated"] = json!(true);
        let (stop, rx) = watch::channel(false);
        {
            let mut s = app.lock().unwrap();
            s.data["rooms"] = json!([{"id":"room","name":"room","workspace":main,"messages":[],
                "tasks":[],"nativeRun":run,"nativeClassicAccess":grant}]);
            s.active.insert(
                "room".to_owned(),
                Live {
                    stop: stop.clone(),
                    partial: String::new(),
                    streams: Default::default(),
                },
            );
        }
        let command = "node --test sample.mjs".to_owned();
        let requests = [
            ("a".repeat(64), command, true),
            ("b".repeat(64), "node --test passing.mjs".into(), true),
        ];
        let execute = || sample(&app, "room", 0, &project, &run, &requests, rx.clone());
        let got = execute().await;
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, requests[0].0);
        assert_eq!(got[0].1["failed"], json!(["original failure"]));
        assert_eq!(got[0].1["passed"], json!(["read only"]));
        assert!(got[0].1["cases"].is_object());
        let restricted = got[0].2.as_ref().unwrap();
        assert_eq!(restricted["failed"], json!(["edited failure"]));
        assert_eq!(restricted["passed"], json!(["read only"]));
        assert_ne!(restricted["cases"]["failed"], got[0].1["cases"]["failed"]);
        assert_eq!(got[1].1["passed"], json!(["original pass"]));
        assert!(got[1].2.is_none());
        assert_eq!(run_record(&app, "room").unwrap(), run);
        assert_eq!(fs::read_dir(data.join("worktrees")).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(main.join("sample.mjs")).unwrap(), test);
        assert!(
            fs::read_to_string(project.join("sample.mjs"))
                .unwrap()
                .contains("edited")
        );
        app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"] = Value::Null;
        assert!(execute().await.is_empty());
        app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"] = grant;
        stop.send(true).unwrap();
        assert!(execute().await.is_empty());
        assert_eq!(run_record(&app, "room").unwrap(), run);
    }
}
