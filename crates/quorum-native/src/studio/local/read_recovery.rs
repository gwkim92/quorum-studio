//! Retry only a failing read-only test invocation, never a task, shell script
//! from a message, or a previously accepted review. The normal grant, source
//! stamp and proof checks still decide whether the new result can be used.
use super::{
    checks::{Call, Read, read},
    *,
};
use std::time::{Duration, Instant};

fn loader_error(args: &Value, result: &Value) -> bool {
    let Some(command) = args["command"].as_str() else {
        return false;
    };
    if args.get("testDatabase").is_some()
        || result["command"] != command
        || result["ok"] != false
        || !matches!(result["exitCode"].as_i64(), Some(1..=125 | 128))
        || result["truncated"] != false
        || result["timedOut"] == true
        || result["aborted"] == true
        || !crate::terminal::review_test(command)
        || crate::terminal::requests_inventory(command)
    {
        return false;
    }
    let report = &result["_testExecution"];
    let text = format!(
        "{}\n{}",
        result["stdout"].as_str().unwrap_or(""),
        result["stderr"].as_str().unwrap_or("")
    )
    .to_ascii_lowercase();
    if [
        "assertionerror",
        "err_module_not_found",
        "syntaxerror:",
        "typeerror:",
        "referenceerror:",
        "err_assertion",
        "permission denied",
        "operation not permitted",
        "eacces",
        "eperm",
        "no space left",
        "cannot allocate memory",
    ]
    .iter()
    .any(|msg| text.contains(msg))
    {
        return false;
    }
    let io = text.contains("resource deadlock avoided")
        || text.contains("resource deadlock would occur")
        || text.contains("unknown system error -11") && text.contains("readfilehandle")
        || text.contains("mmap failed") && text.contains("temporarily unavailable");
    if !io {
        return false;
    }
    match report["format"].as_str() {
        // Node emits a synthetic failed test named after the file when its
        // loader stops before registering tests. Never retry mixed failures.
        Some("tap") => {
            let Some(failed) = report["failed"].as_array().filter(|list| !list.is_empty()) else {
                return false;
            };
            // Each synthetic failure must be a distinct explicit Node file
            // with its own loader stack and read error. One broken import
            // must never conceal an unrelated failing case.
            let mut files = std::collections::HashSet::new();
            let errors = text
                .lines()
                .filter(|line| {
                    line.contains("unknown system error -11")
                        || line.contains("resource deadlock avoided")
                        || line.contains("resource deadlock would occur")
                })
                .count();
            command.starts_with("node --test ")
                && report["skipped"].as_array().is_some_and(Vec::is_empty)
                && text.matches("readfilehandle").count() >= failed.len()
                && errors >= failed.len()
                && failed.iter().all(|entry| {
                    entry.as_str().is_some_and(|file| {
                        !file.starts_with('-')
                            && !file.contains(['*', '?', '[', ']'])
                            && matches!(
                                file.rsplit_once('.'),
                                Some((_, "js" | "mjs" | "cjs" | "ts" | "mts" | "cts"))
                            )
                            && command
                                .split_ascii_whitespace()
                                .skip(2)
                                .any(|part| part == file)
                            && files.insert(file)
                    })
                })
        }
        Some("incomplete" | "opaque") => {
            !text.contains("not ok ")
                && !text.contains("test failed")
                && (text.contains("mmap failed")
                    || text.contains("readfilehandle")
                    || text.contains("failed to read"))
        }
        _ => false,
    }
}

impl Checks<'_> {
    pub(super) async fn retry_load(
        &self,
        args: &Value,
        root: &Path,
        before: &mut Read,
        call: &mut Call,
        started: Instant,
    ) -> Result<()> {
        let Ok(result) = &mut call.result else {
            return Ok(());
        };
        if result["cwd"].as_str().map(Path::new) != Some(root) || !loader_error(args, result) {
            return Ok(());
        }
        result["sourceReadError"] = json!(true);
        let limit = crate::terminal::time_limit(self.app, self.room, args)?;
        let limit = Duration::from_millis(limit);
        if limit.saturating_sub(started.elapsed()) < Duration::from_secs(2)
            || !self.proofs.reserve_read_retry()?
        {
            return Ok(());
        }
        let validate = || {
            let s = self.app.lock().map_err(|_| "STATE")?;
            let (scope, live) =
                workflow::approval::command_grant(&s, self.room, self.index, self.project, args)?;
            if scope != devtools::CommandScope::ReadOnlyVerify
                || !s.data["rooms"].as_array().is_some_and(|rooms| {
                    rooms
                        .iter()
                        .any(|r| r["id"] == self.room && r["nativeRun"]["id"] == self.run_id)
                })
                || (root != self.project
                    && !devtools::linked_test_roots(&s, self.room, self.index, self.project)?
                        .iter()
                        .any(|p| p == root))
            {
                return Err("STALE_RUN");
            }
            Ok(live)
        };
        let mut live = validate()?;
        tokio::select! {
            _ = live.changed() => return Err("STOPPED"),
            _ = tokio::time::sleep(Duration::from_millis(450))=> {}
        }
        validate()?;
        let Ok(fresh) = read(root).await else {
            return Ok(());
        };
        if before
            .as_ref()
            .is_ok_and(|old| old.revision() != fresh.revision())
        {
            return Ok(());
        }
        let seconds = limit.saturating_sub(started.elapsed()).as_secs();
        if seconds == 0 || !live.same_channel(&validate()?) {
            return Ok(());
        }
        let mut retry = args.clone();
        // The terminal refuses this option outside ReadOnlyVerify, even if
        // a different live grant was installed while the checkout was read.
        if retry.get("caseCoverage").is_none() {
            retry["caseCoverage"] = json!(false);
        }
        retry["timeoutMs"] = json!(seconds * 1000);
        if let Some(gate) = crate::studio::classic::integrations::Gate::open(
            self.app,
            self.room,
            self.index,
            self.project,
            false,
        )? {
            gate.trace(
                "executing",
                "파일 읽기 오류 복구",
                "같은 검증 명령을 한 번 다시 실행합니다.",
            );
        }
        *before = Ok(fresh);
        *call = self.call(&retry, root, before).await;
        if !live.same_channel(&validate()?) {
            return Err("STALE_RUN");
        }
        if let Ok(result) = &mut call.result {
            result["readRetry"] = json!(true);
            if loader_error(args, result) {
                result["sourceReadError"] = json!(true);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::SourceState;
    use std::sync::Arc;

    fn loader() -> (Value, Value) {
        let args = json!({"command":"node --test alpha.test.mjs beta.test.mjs", "checkId":"work"});
        let result = json!({
            "command":args["command"],"exitCode":1,"ok":false,"truncated":false,
            "stdout":"# Error: Unknown system error -11: read\n# at async readFileHandle (node:internal/fs/promises:550:24)",
            "_testExecution":{"format":"tap","failed":["alpha.test.mjs"],"passed":["beta"],"skipped":[]}
        });
        (args, result)
    }

    #[test]
    fn retries_only_correlated_file_loads() {
        let (args, failure) = loader();
        assert!(loader_error(&args, &failure));
        for (key, value) in [
            ("aborted", json!(true)),
            ("ok", json!(true)),
            ("truncated", json!(true)),
            ("exitCode", json!(127)),
            ("timedOut", json!(true)),
            ("command", json!("node --test")),
            ("stderr", json!("ERR_ASSERTION")),
            ("stderr", json!("Permission denied")),
            ("stdout", json!("dataless filename -11")),
            ("stdout", json!("mmap failed: cannot allocate memory")),
        ] {
            let mut changed = failure.clone();
            changed[key] = value;
            assert!(!loader_error(&args, &changed), "{key}");
        }
        for tests in [
            json!(["unrelated"]),
            json!(["alpha.test.mjs", "another"]),
            json!([]),
        ] {
            let mut changed = failure.clone();
            changed["_testExecution"]["failed"] = tests;
            assert!(!loader_error(&args, &changed));
        }
        let mut changed = failure.clone();
        changed["_testExecution"]["skipped"] = json!(["skipped"]);
        assert!(!loader_error(&args, &changed));
        let mut database = args.clone();
        database["testDatabase"] = json!({});
        assert!(!loader_error(&database, &failure));
        let mut failed = json!({"ok":false,"exitCode":1,"truncated":false,"command":"cargo test",
            "stderr":"Git: mmap failed: Resource deadlock avoided","_testExecution":{"format":"incomplete"}});
        assert!(loader_error(&json!({"command":"cargo test"}), &failed));
        failed["command"] = json!("npm run deploy");
        assert!(!loader_error(&json!({"command":"npm run deploy"}), &failed));
    }

    #[test]
    fn every_failed_node_entry_must_have_loader_evidence() {
        let (args, mut result) = loader();
        result["_testExecution"]["passed"] = json!([]);
        result["_testExecution"]["failed"] = json!(["beta.test.mjs", "alpha.test.mjs"]);
        assert!(!loader_error(&args, &result));
        result["stdout"] = json!(format!(
            "{}\n# Error: Resource deadlock avoided\n# at async readFileHandle (node:internal/fs/promises:550:24)",
            result["stdout"].as_str().unwrap()
        ));
        assert!(loader_error(&args, &result));
        for other in [
            "AssertionError",
            "SyntaxError: unexpected token",
            "Permission denied",
            "ERR_MODULE_NOT_FOUND",
        ] {
            result["stderr"] = json!(other);
            assert!(!loader_error(&args, &result));
        }
        result["stderr"] = json!("");
        for other in ["beta.test.mjs", "missing.test.js", "actual failure"] {
            result["_testExecution"]["failed"][1] = json!(other);
            assert!(!loader_error(&args, &result));
        }
    }

    #[tokio::test]
    async fn actual_retry_checks_scope_reruns_once_and_preserves_writes() {
        let (_tmp, app, project, mut run) = super::super::tests::fixture();
        let access = json!({"workspace":project,"fullAccess":true,"allowTestShell":false});
        run["nativeAccess"] = access.clone();
        run["requiresEdit"] = json!(true);
        run["steps"] = json!([
            {"role":"work","write":true,"agent":"codex","stepId":"work","status":"done"},
            {"role":"review","write":false,"agent":"claude","stepId":"review","status":"running","dependsOn":["work"]}
        ]);
        {
            let mut s = app.lock().unwrap();
            s.data["rooms"][0]["nativeClassicAccess"] = access.clone();
            s.data["rooms"][0]["nativeRun"] = run.clone();
        }
        let open = || {
            Local::open(&app, "one", 1, &project, &run, false)
                .unwrap()
                .unwrap()
        };
        let local = open();
        assert!(local.review_shell);
        let (args, mut failure) = loader();
        failure["cwd"] = json!(project);
        let mut before = read(&project).await;
        let call = |result: &Value| Call {
            result: Ok(result.clone()),
            after: Ok(Arc::new(SourceState::clone(before.as_ref().unwrap()))),
            moved: Default::default(),
        };
        let (mut stale, mut denied) = (call(&failure), call(&failure));
        let (mut restored, mut failed) = (call(&failure), call(&failure));
        std::fs::write(project.join("saved.txt"), "later").unwrap();
        // Never run the failed command on a new revision or after revocation.
        open()
            .checks("one")
            .retry_load(&args, &project, &mut before, &mut stale, Instant::now())
            .await
            .unwrap();
        let stale = stale.result.unwrap();
        before = read(&project).await;
        assert_eq!(stale["sourceReadError"], true);
        assert!(stale["readRetry"].is_null());
        let revoked = open();
        app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"] = Value::Null;
        assert_eq!(
            revoked
                .checks("one")
                .retry_load(&args, &project, &mut before, &mut denied, Instant::now())
                .await,
            Err("PERMISSION_REQUIRED")
        );
        app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"] = access;
        if crate::tools::locate("node").is_err() {
            return;
        }
        for name in ["alpha", "beta"] {
            std::fs::write(
                project.join(format!("{name}.test.mjs")),
                format!("import test from 'node:test';test('{name}',()=>{{}});"),
            )
            .unwrap();
        }
        before = read(&project).await;
        local
            .checks("one")
            .retry_load(&args, &project, &mut before, &mut restored, Instant::now())
            .await
            .unwrap();
        let restored = restored.result.unwrap();
        assert_eq!(restored["readRetry"], true, "{restored}");
        assert_eq!(restored["ok"], true, "{restored}");
        assert!(before.is_ok());
        assert!(restored["sourceReadError"].is_null());
        local
            .checks("one")
            .retry_load(&args, &project, &mut before, &mut failed, Instant::now())
            .await
            .unwrap();
        let failure = failed.result.unwrap();
        assert!(failure["readRetry"].is_null());
        assert_eq!(failure["sourceReadError"], true);
        assert_eq!(
            app.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0],
            run["steps"][0]
        );
    }
}
