//! A test that a review runs is evidence, also when the host runs it. Bind it
//! to the files it ran on. If somebody else saved a file in the meantime, run
//! it once more. If a file of this run changed, the result does not count.
//! Whatever moves while a command runs belongs to that command.
use super::*;
use crate::{
    terminal::{checksum_digest, review_checksum},
    undo::{SourceState, Unreadable},
};
use std::{sync::Arc, time::Instant};
use workflow::{Ground, Moved, ReviewProofs, Stamp, Target};

pub(super) type Read = std::result::Result<Arc<SourceState>, Unreadable>;

pub(super) async fn read(root: &Path) -> Read {
    SourceState::read(root).await.map(Arc::new)
}

/// One execution, the checkout that it left, and what moved in the meantime
/// apart from files that are known to move by themselves.
pub(super) struct Call {
    pub(super) result: Result<Value>,
    pub(super) after: Read,
    pub(super) moved: Moved,
}

pub(crate) struct Checks<'a> {
    pub(crate) app: &'a Shared,
    pub(crate) room: &'a str,
    pub(crate) run_id: &'a str,
    pub(crate) index: usize,
    pub(crate) project: &'a Path,
    pub(crate) proofs: &'a ReviewProofs,
}

impl Checks<'_> {
    /// Run a command of the reviewer. A test also becomes evidence.
    pub(crate) async fn run(&self, args: &Value) -> Result<Value> {
        let target = match self.proofs.target(args, self.project) {
            Err("INVALID_INPUT") => {
                return Ok(
                    json!({"ok":false,"error":"INVALID_INPUT","checkIds":self.proofs.ids,
                    "message":"checkId가 필수 검사 목록에 없습니다. checkIds 중 하나를 지정하세요."}),
                );
            }
            target => target?,
        };
        let Some(target) = target else {
            if args.get("testDatabase").is_some() || args.get("caseCoverage").is_some() {
                return Err("PERMISSION_REQUIRED");
            }
            return self.inspect(args).await;
        };
        let outcome = self.evidence(&target).await;
        // A refusal, a failed launch and a timeout have no process report.
        // Keep the obligation even if the reviewer later omits the ID.
        if let Err(code) = outcome {
            self.proofs.unexecuted(target, code)?;
        }
        outcome
    }

    /// Repeat passed tests that ran before a file moved.
    pub(crate) async fn refresh(&self, now: &SourceState) {
        self.proofs.expire(now);
        for (target, files) in self.proofs.outdated(now) {
            self.proofs.note_repeat(&files);
            let again = self.execute(&target, read(self.project).await).await;
            if !again.is_ok_and(|again| green(&again)) {
                self.proofs.note_unsettled();
            }
        }
    }

    async fn terminal(&self, args: &Value) -> Result<Value> {
        let terminal = self.app.lock().map_err(|_| "STATE")?.terminal.clone();
        let Self {
            app,
            room,
            index,
            project,
            ..
        } = *self;
        terminal
            .agent_call(app, room, index, project, "quorum_run_command", args)
            .await
    }

    /// Run a command that may write. What moves in the project meanwhile
    /// belongs to the reviewer, wherever the command ran.
    pub(super) async fn call(&self, args: &Value, root: &Path, before: &Read) -> Call {
        let linked = root != self.project;
        let here = if linked {
            read(self.project).await
        } else {
            before.clone()
        };
        let result = self.terminal(args).await;
        let mut after = read(self.project).await;
        let moved = both(&here, &after).map(|(before, now)| self.proofs.changes(before, now));
        self.proofs.note_command(moved.as_ref());
        let mut moved = moved.unwrap_or_default();
        if linked {
            after = read(root).await;
            moved = both(before, &after)
                .map(|(before, now)| Moved::between(&Ground::default(), before, now))
                .unwrap_or_default();
        }
        Call {
            result,
            after,
            moved,
        }
    }

    // Git reads and checks without an ID. Only a file digest is remembered, so
    // the review fails if that file changes before the verdict.
    async fn inspect(&self, args: &Value) -> Result<Value> {
        let command = args["command"].as_str().unwrap_or_default().trim();
        // The host starts Git only to read. What moves meanwhile is the work of
        // somebody else.
        let reads = command.starts_with("git ") || review_checksum(command).is_some();
        let mut result = if reads {
            self.terminal(args).await?
        } else {
            let before = read(self.project).await;
            self.call(args, self.project, &before).await.result?
        };
        let report = take_report(&mut result);
        if let Some(hash) = report["sha256"].as_str() {
            let cwd = result["cwd"].as_str().ok_or("STATE")?;
            let command = result["command"].as_str().ok_or("STATE")?;
            if Path::new(cwd) == self.project {
                self.proofs.observe_file("", command, hash)?;
            } else if self.proofs.linked_roots.iter().any(|p| p == Path::new(cwd)) {
                self.proofs.observe_file(cwd, command, hash)?;
            }
        }
        Ok(result)
    }

    // The target was matched against the frozen scope of the review. The
    // permission behind it can end at any time.
    fn check_grant(&self, root: &Path) -> Result<()> {
        let s = self.app.lock().map_err(|_| "STATE")?;
        let (scope, _) = workflow::approval::review_grant(&s, self.room, self.index, self.project)?;
        let linked = || devtools::linked_test_roots(&s, self.room, self.index, self.project);
        if scope != devtools::CommandScope::ReadOnlyVerify
            || root != self.project && !linked()?.iter().any(|p| p == root)
        {
            return Err("PERMISSION_REQUIRED");
        }
        Ok(())
    }

    async fn evidence(&self, target: &Target) -> Result<Value> {
        let root = target.root(self.project);
        self.check_grant(root)?;
        if let Some(path) = target.command().and_then(review_checksum) {
            return self.file_digest(target, path).await;
        }
        if let Some(command) = target.command() {
            if workflow::lacks_script(root, command).await {
                return Ok(self.not_there(target, command));
            }
        }
        let now = read(root).await;
        let stamp = now.as_ref().ok().map(|now| self.proofs.stamp(target, now));
        if let Some(known) = self.proofs.reused(target, stamp.as_ref(), self.project) {
            // Reading the checkout took time. The permission must still be
            // there even though nothing is started.
            self.check_grant(root)?;
            return Ok(known);
        }
        self.execute(target, now).await
    }

    // Nothing ran, so nothing failed and nothing is proven.
    fn not_there(&self, target: &Target, command: &str) -> Value {
        let hindrance = workflow::Hindrance::of(command, workflow::NO_SCRIPT, 0);
        let reason = hindrance.map(|known| known.reason).unwrap_or_default();
        let judged = match self.proofs.misses(target, command) {
            true => {
                "작업 전에는 있었습니다. 사용자가 요청한 삭제가 아니라면 원인과 위치를 findings에 적고 FIX로 판정하세요."
            }
            false => {
                "테스트가 없는 것은 결함이 아닙니다. 코드로 확인할 수 있는 항목은 직접 읽고 inspection으로 판정하세요."
            }
        };
        json!({"command":command,"ok":false,"exitCode":null,"status":"not_run",
            "message":format!("{reason} 그래서 실행하지 않았습니다. {judged}")})
    }

    // Nobody can say which version of a file a check has seen that moved while
    // it ran. A file of this run is named. Any other one costs one repetition.
    async fn execute(&self, target: &Target, before: Read) -> Result<Value> {
        let (result, moved, after) = self.once(target, before).await?;
        if moved.is_empty() || !moved.own.is_empty() {
            return Ok(result);
        }
        self.proofs.note_repeat(&moved.all());
        let (again, ..) = self.once(target, after).await?;
        if green(&result) != green(&again) {
            self.proofs.note_unsettled();
        }
        Ok(again)
    }

    async fn once(&self, target: &Target, mut before: Read) -> Result<(Value, Moved, Read)> {
        let root = target.root(self.project);
        let mut args = target.args().clone();
        if args.get("caseCoverage").is_none() && self.proofs.needs_cases(target) {
            args["caseCoverage"] = json!(true);
        }
        let started = Instant::now();
        let mut call = self.call(&args, root, &before).await;
        self.retry_load(&args, root, &mut before, &mut call, started)
            .await?;
        let Call {
            result,
            after,
            moved,
        } = call;
        let mut result = result?;
        self.check_result(root, &result)?;
        let mut report = take_report(&mut result);
        if report.is_null() {
            report = json!({"format":"command"});
        }
        let stamp = |state: &Read| Some(self.proofs.stamp(target, state.as_ref().ok()?));
        let (start, mut end) = (stamp(&before), stamp(&after));
        if !moved.saved().is_empty() {
            // The test may have read a note before somebody saved it.
            end = end.zip(start.as_ref()).map(|(e, s)| e.measured_on(s));
        }
        self.proofs
            .record(target.clone(), start, end, &mut result, report)?;
        if let Some(verification) = result.get_mut("verification") {
            explain(&before, &after, &moved, verification);
        }
        Ok((result, moved, after))
    }

    fn check_result(&self, root: &Path, result: &Value) -> Result<()> {
        self.check_grant(root)?;
        if result["cwd"].as_str().map(Path::new) != Some(root) {
            return Err("STALE_RUN");
        }
        Ok(())
    }

    // One file, which Git may ignore. Bind the exact bytes that the host read,
    // never the output of a provider process, to a fresh read of that path.
    async fn file_digest(&self, target: &Target, path: &str) -> Result<Value> {
        let root = target.root(self.project);
        let mut result = self.terminal(target.args()).await?;
        self.check_result(root, &result)?;
        let report = take_report(&mut result);
        let before = report["sha256"].as_str().map(str::to_owned);
        let after = checksum_digest(root, root, path).await.ok();
        self.proofs.record(
            target.clone(),
            before.map(Stamp::exact),
            after.map(Stamp::exact),
            &mut result,
            report,
        )?;
        Ok(result)
    }
}

fn both<'a>(before: &'a Read, after: &'a Read) -> Option<(&'a SourceState, &'a SourceState)> {
    Some((before.as_ref().ok()?, after.as_ref().ok()?))
}

// Name the file that keeps a result from counting, so that the report and the
// user do not have to guess what happened.
fn explain(before: &Read, after: &Read, moved: &Moved, verification: &mut Value) {
    if let Some(entry) = before.as_ref().err().or(after.as_ref().err()) {
        verification["reason"] = json!("SOURCE_UNAVAILABLE");
        verification["path"] = json!(entry.path);
    } else if verification["reason"] == "SOURCE_NOT_STABLE" {
        let files = moved.own.iter().chain(&moved.others);
        verification["changedFiles"] = files.take(8).cloned().collect();
    }
}

// How the tests themselves ended, whatever moved in the meantime. With old
// failures only the host can say that this is no failure.
fn green(result: &Value) -> bool {
    result["ok"] == true || result["verification"]["complete"] == true
}

fn take_report(result: &mut Value) -> Value {
    result
        .as_object_mut()
        .and_then(|fields| fields.shift_remove("_testExecution"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, fs};

    const PASSES: &str = "import test from 'node:test'; test('total', () => {});";

    // A review of a run that changed cart.js, with permission to run tests.
    fn review() -> Option<(tempfile::TempDir, Shared, PathBuf, Local)> {
        crate::tools::locate("node").ok()?;
        let (tmp, app, project, mut run) = fixture();
        fs::write(project.join("cart.js"), "one").unwrap();
        fs::write(project.join("README.md"), "one").unwrap();
        let access = json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
        run["nativeAccess"] = access.clone();
        run["requiresEdit"] = json!(true);
        run["steps"] = json!([
            {"role":"work","write":true,"agent":"codex","stepId":"work","status":"done",
                "editedFiles":[{"path":"cart.js","status":"M"}]},
            {"role":"review","write":false,"agent":"claude","stepId":"review","status":"running",
                "dependsOn":["work"]}
        ]);
        let mut s = app.lock().unwrap();
        s.data["rooms"][0]["nativeClassicAccess"] = access;
        s.data["rooms"][0]["nativeRun"] = run.clone();
        drop(s);
        let local = Local::open(&app, "one", 1, &project, &run, false)
            .unwrap()
            .unwrap();
        assert!(local.review_shell);
        Some((tmp, app, project, local))
    }

    fn test_file(project: &Path, body: &str) -> Value {
        fs::write(project.join("cart.test.mjs"), body).unwrap();
        json!({"command":"node --test cart.test.mjs","checkId":"work"})
    }

    // Append a line to this file in every run.
    fn writes(file: &str) -> String {
        format!(
            "import fs from 'node:fs'; {PASSES}\nfs.appendFileSync(new URL('{file}', import.meta.url), 'run\\n');"
        )
    }

    fn runs(project: &Path, file: &str) -> usize {
        fs::read_to_string(project.join(file))
            .unwrap()
            .matches("run\n")
            .count()
    }

    async fn refresh(local: &Local, project: &Path) {
        let now = SourceState::read(project).await.unwrap();
        local.checks("one").refresh(&now).await;
    }

    // The evidence as the verdict sees it.
    async fn view(local: &Local, project: &Path) -> workflow::ProofView {
        let proofs = &local.reports.proofs;
        proofs.finish_review(project, "", &[]).await.unwrap()
    }

    #[tokio::test]
    async fn an_unknown_check_is_an_error_that_names_the_known_ones() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let mut args = test_file(&project, PASSES);
        args["checkId"] = json!("other");
        let refused = local
            .call("one", "quorum_run_command", &args)
            .await
            .unwrap();
        assert_eq!(refused["isError"], true, "{refused}");
        let text = refused["content"][0]["text"].as_str().unwrap();
        let told: Value = serde_json::from_str(text).unwrap();
        assert_eq!(told["checkIds"], json!(["work"]));
        // A test that fails is a result and no error of the call.
        let mut args = test_file(&project, "throw new Error('broken');");
        args["checkId"] = json!("work");
        let ran = local
            .call("one", "quorum_run_command", &args)
            .await
            .unwrap();
        assert!(ran["isError"].is_null(), "{ran}");
    }

    #[tokio::test]
    async fn a_list_of_tests_comes_without_a_verification() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        if crate::tools::locate("npm").is_err() {
            return;
        }
        let list = "console.log(JSON.stringify(['cart.test.mjs']));";
        fs::write(project.join("list.mjs"), list).unwrap();
        let scripts = json!({"scripts":{"test":"node list.mjs"}});
        fs::write(project.join("package.json"), scripts.to_string()).unwrap();
        let args = json!({"command":"npm test -- --list","checkId":"work"});
        let listed = local.checks("one").run(&args).await.unwrap();
        assert_eq!(listed["discovery"], true, "{listed}");
        assert!(listed.get("verification").is_none(), "{listed}");
    }

    #[tokio::test]
    async fn a_file_saved_by_others_only_repeats_the_test_once() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, &writes("server.log"));
        fs::write(project.join("server.log"), "").unwrap();
        let result = local.checks("one").run(&args).await.unwrap();
        assert_eq!(result["verification"]["complete"], true, "{result}");
        assert_eq!(runs(&project, "server.log"), 2);
        let view = view(&local, &project).await;
        assert!(!view.unsettled());
        assert_eq!(
            view.repeated_for().iter().collect::<Vec<_>>(),
            ["server.log"]
        );
        // The same request on the same files needs no third execution.
        let known = local.checks("one").run(&args).await.unwrap();
        assert_eq!(known["reused"], true, "{known}");
    }

    #[tokio::test]
    async fn a_change_to_a_file_of_the_run_is_named_and_proves_nothing() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, &writes("cart.js"));
        let result = local.checks("one").run(&args).await.unwrap();
        let verification = &result["verification"];
        assert_eq!(verification["complete"], false, "{result}");
        assert_eq!(verification["reason"], "SOURCE_NOT_STABLE");
        assert_eq!(verification["changedFiles"], json!(["cart.js"]));
        assert_eq!(runs(&project, "cart.js"), 1);
    }

    #[tokio::test]
    async fn a_passed_test_is_repeated_under_its_id_after_others_saved_a_file() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, PASSES);
        let first = local.checks("one").run(&args).await.unwrap();
        let id = first["verification"]["id"].as_str().unwrap();
        refresh(&local, &project).await;
        assert!(view(&local, &project).await.repeated_for().is_empty());
        fs::write(project.join("README.md"), "two").unwrap();
        refresh(&local, &project).await;
        let again = view(&local, &project).await;
        assert!(again.confirms("work", id, false) && !again.unsettled());
        assert_eq!(
            *again.repeated_for(),
            BTreeSet::from(["README.md".to_owned()])
        );

        // Nobody can blame the run for a test that others broke meanwhile.
        test_file(&project, "throw new Error('broken by somebody else');");
        refresh(&local, &project).await;
        assert!(view(&local, &project).await.unsettled());
    }

    #[tokio::test]
    async fn a_log_that_always_grows_costs_one_repetition() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, &writes("server.log"));
        fs::write(project.join("server.log"), "").unwrap();
        local.checks("one").run(&args).await.unwrap();
        fs::write(project.join("server.log"), "run\nrun\nmore").unwrap();
        refresh(&local, &project).await;
        assert_eq!(runs(&project, "server.log"), 2);
        fs::write(project.join("README.md"), "two").unwrap();
        refresh(&local, &project).await;
        assert!(runs(&project, "server.log") > 2);
        assert!(!view(&local, &project).await.unsettled());
    }

    #[tokio::test]
    async fn a_failure_that_disappears_with_an_edited_test_is_not_accepted() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, "throw new Error('real defect');");
        let red = local.checks("one").run(&args).await.unwrap();
        assert_eq!(red["verification"]["complete"], false);
        assert!(!view(&local, &project).await.unsettled());
        test_file(&project, PASSES);
        let green = local.checks("one").run(&args).await.unwrap();
        assert_eq!(green["verification"]["complete"], true, "{green}");
        assert!(view(&local, &project).await.unsettled());
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_read_is_named_in_the_answer() {
        let Some((_tmp, _app, project, local)) = review() else {
            return;
        };
        let args = test_file(&project, PASSES);
        let vendor = project.join("vendor/dist");
        fs::create_dir_all(&vendor).unwrap();
        fs::create_dir(project.join("vendor/.git")).unwrap();
        for i in 0..20_001 {
            fs::write(vendor.join(i.to_string()), "").unwrap();
        }
        let result = local.checks("one").run(&args).await.unwrap();
        assert_eq!(result["verification"]["reason"], "SOURCE_UNAVAILABLE");
        assert_eq!(result["verification"]["path"], "vendor/dist");
    }
}
