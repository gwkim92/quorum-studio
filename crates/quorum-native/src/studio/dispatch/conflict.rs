//! Reassess a verified conflict in place. Do not re-enter execute_attempt:
//! it can run hooks, restore a session and issue a fresh publication grant.
use super::*;
use workflow::conflict::{self, Assessment};

pub(super) struct Turn<'a> {
    pub shared: &'a Shared,
    pub id: &'a str,
    pub project: &'a Path,
    pub index: usize,
    pub run: &'a Value,
    pub history: &'a str,
    pub stop: watch::Receiver<bool>,
}

pub(super) struct Scope {
    binding: String,
    related: Vec<PathBuf>,
    records: Option<PathBuf>,
    local_only: bool,
    touched: undo::Touched,
}

impl Scope {
    pub(super) fn new(binding: String, options: &agent::Options) -> Self {
        Self {
            binding,
            related: options.related_workspaces.clone(),
            records: options.records.clone(),
            local_only: !options.full_access && !options.host_access && options.resume.is_none(),
            touched: options.touched.clone(),
        }
    }

    fn current(&self, t: &Turn<'_>, room: &Value) -> bool {
        let n = &room["nativeRun"];
        let st = &n["steps"][t.index];
        n["status"] == "running"
            && n["stopping"] != true
            && n["id"] == t.run["id"]
            && st["status"] == "running"
            && conflict::eligible(n, st)
            && self.binding == conflict::binding(room, t.index)
            && !*t.stop.borrow()
    }

    fn access(&self, t: &Turn<'_>) -> Result<PathBuf> {
        let s = t.shared.lock().map_err(|_| "STATE")?;
        let room = s.data["rooms"]
            .as_array()
            .and_then(|r| r.iter().find(|r| r["id"] == t.id))
            .ok_or("ROOM_NOT_FOUND")?;
        let live = s.active.get(t.id).ok_or("STALE_RUN")?;
        if *t.stop.borrow() || !live.stop.subscribe().same_channel(&t.stop) {
            return Err("STOPPED");
        }
        if !self.current(t, room)
            || !s.edits
            || s.fault
            || s.remote_room(room)
            || room["workspace"].as_str() != s.project.to_str()
            || !classic::devtools::step_cwd_matches(&s, &room["nativeRun"], t.index, t.project)
            || self.related != classic::rooms::related_workspaces(room, &s.project)
        {
            return Err("TASK_BLOCKED");
        }
        Ok(s.project())
    }

    async fn invoke(
        &self,
        t: &Turn<'_>,
        report: &Value,
        edit: Option<&Assessment>,
    ) -> Result<agent::Answer> {
        let st = &t.run["steps"][t.index];
        let agent = field(st, "agent", 12)?;
        let write = edit.is_some();
        let mut prompt = conflict::prompt(t.run, st, t.history, report, edit);
        let mut options = agent::Options {
            isolate_gh: true,
            workspace_only: true,
            model: t.run["preferredModels"][agent].as_str().map(str::to_owned),
            effort: t.run["preferredEfforts"][agent].as_str().map(str::to_owned),
            records: self.records.clone(),
            no_web_search: true,
            touched: self.touched.clone(),
            ..Default::default()
        };
        let registered = self.access(t)?;
        if write {
            options.output_schema = conflict::writer_schema(t.run, st);
        } else {
            if agent == "anti" {
                // No interactive decisions or shell. The read gate rechecks
                // each ACP lookup against the currently approved related roots.
                options.gate =
                    classic::integrations::Gate::open(t.shared, t.id, t.index, t.project, false)?;
            } else {
                options.output_schema = Some(Assessment::schema());
            }
            if !self.related.is_empty() {
                prompt.push_str(&format!(
                    "\n읽기만 허용된 관련 폴더 {}",
                    classic::rooms::format_related_workspaces(&self.related)
                ));
                options.related_workspaces.clone_from(&self.related);
            }
        }
        let inputs = media::Inputs {
            dir: None,
            paths: vec![],
        };
        // Forward cancellation, without a saved CLI session, interactive gate,
        // shell grant, GitHub tool, external MCP, attachments or report relay.
        let (cancel, receiver) = watch::channel(false);
        let mut stop = t.stop.clone();
        if *stop.borrow() {
            return Err("STOPPED");
        }
        let call = agent::execute(
            agent,
            t.project,
            write,
            &prompt,
            agent::Resources {
                registered: &registered,
                options,
                inputs: &inputs,
                mcp: None,
                profile: t.run["profiles"][agent].as_str(),
            },
            receiver,
            |_| {},
        );
        tokio::pin!(call);
        let timeout = std::time::Duration::from_secs(if write { 900 } else { 300 });
        let progress = if write {
            "기존 변경을 유지하면서 작업 폴더에 대안을 적용하고 있습니다."
        } else {
            "현재 권한으로 진행할 다른 방법을 확인하고 있습니다."
        };
        output::partial(t.shared, t.id, t.index, progress);
        let result = tokio::select! {
            biased;
            _ = stop.changed() => Err("STOPPED"),
            answer = &mut call => Ok(answer),
            _ = tokio::time::sleep(timeout) => Err("TIMEOUT"),
        };
        output::partial(t.shared, t.id, t.index, "");
        match result {
            Ok(answer) => answer,
            Err(reason) => {
                // Signal, then wait for the process guard to reap the child.
                let _ = cancel.send(true);
                let _ = call.await;
                Err(reason)
            }
        }
    }

    pub(super) async fn resolve(
        self,
        t: Turn<'_>,
        report: Value,
        before: Option<&Result<undo::Snapshot>>,
    ) -> Option<Resolution> {
        self.access(&t).ok()?;
        let step = &t.run["steps"][t.index];
        let agent = field(step, "agent", 12).ok()?;
        let editable = self.local_only
            && conflict::may_edit(t.run, &report)
            && (t.run["isolated"] == true
                || before.is_some_and(|s| s.as_ref().is_ok_and(undo::Snapshot::complete))
                || t.project
                    .join(".git")
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        let stamp = if editable {
            undo::verification_stamp(t.project).await.ok()
        } else {
            None
        };
        // If interrupted during reassessment, keep the first writer's report.
        update(t.shared, t.id, |room| {
            if !self.current(&t, room) {
                return Err("STALE_RUN");
            }
            interrupted::checkpoint(
                room,
                t.index,
                report["message"].as_str().ok_or("INVALID_RESPONSE")?,
            );
            Ok(())
        })
        .ok()?;
        let mut rows = Vec::new();
        let inspection = self.invoke(&t, &report, None).await;
        self.access(&t).ok()?;
        let assessment = inspection
            .as_ref()
            .ok()
            .and_then(|a| Assessment::parse(&a.text));
        let mut review = match &assessment {
            Some(a) => message(agent, &a.report(&report)),
            None => issue(
                agent,
                inspection
                    .as_ref()
                    .err()
                    .copied()
                    .unwrap_or("INVALID_RESPONSE"),
                Attempt::Inspection,
                &report,
            ),
        };
        review["conflictReview"] = json!(true);
        if let Ok(answer) = inspection {
            review["nativeUsage"] = json!(answer.usage);
        }
        rows.push(review);
        if let (Some(a), Some(initial)) = (assessment.filter(Assessment::proposes_edit), stamp) {
            if undo::verification_stamp(t.project).await.as_ref() == Ok(&initial) {
                let attempt = self.invoke(&t, &report, Some(&a)).await;
                let changed = undo::verification_stamp(t.project)
                    .await
                    .ok()
                    .map(|now| now != initial);
                let status = attempt
                    .as_ref()
                    .map_err(|e| *e)
                    .and_then(|answer| conflict::alternative_result(&answer.text, changed))
                    .and_then(|_| self.access(&t).map(|_| ()));
                let mut output = match status {
                    Ok(()) => message(agent, &attempt.as_ref().ok()?.text),
                    Err(reason) => issue(agent, reason, Attempt::Edit(changed), &report),
                };
                output["conflictAlternative"] = json!(true);
                if let Ok(answer) = attempt {
                    output["nativeUsage"] = json!(answer.usage);
                }
                rows.push(output);
            } else {
                rows.push(issue(
                    agent,
                    "WORKSPACE_CHANGED",
                    Attempt::Inspection,
                    &report,
                ));
            }
        }
        Some(Resolution {
            binding: self.binding,
            report,
            rows,
        })
    }
}

enum Attempt {
    Inspection,
    Edit(Option<bool>),
}

fn issue(agent: &str, reason: &str, attempt: Attempt, report: &Value) -> Value {
    let detail = match attempt {
        Attempt::Inspection if reason == "WORKSPACE_CHANGED" => {
            "검토 중에 작업 폴더가 바뀌어 대안을 실행하지 않았습니다."
        }
        Attempt::Inspection => "대안을 확인하지 못해 기존 작업을 보류했습니다.",
        Attempt::Edit(Some(true)) => {
            "대안 실행 중 파일이 바뀌었습니다. 완료를 확인할 수 없어 추가 실행을 멈췄습니다. 변경 내용을 확인해 주세요."
        }
        Attempt::Edit(Some(false)) => {
            "대안 실행 결과를 확인할 수 없습니다. 확인한 파일에는 변경이 없습니다."
        }
        Attempt::Edit(None) => {
            "대안 실행 후 파일 상태를 확인할 수 없어 추가 실행을 멈췄습니다. 변경 내용을 확인해 주세요."
        }
    };
    message(agent,&json!({"message":format!("{detail} ({reason})"),"status":"blocked","reason":"conflict","need":report["need"]}).to_string())
}

pub(super) struct Resolution {
    binding: String,
    report: Value,
    rows: Vec<Value>,
}

impl Resolution {
    pub(super) fn record(self, room: &mut Value, index: usize, raw: &str) -> Result<()> {
        // Commit the original, assessment and any correction atomically.
        if conflict::blocked(raw).as_ref() != Some(&self.report)
            || conflict::binding(room, index) != self.binding
        {
            return Ok(());
        }
        for mut row in self.rows {
            let step = &mut room["nativeRun"]["steps"][index];
            row["nativeStep"] = step["stepId"].clone();
            if row["conflictAlternative"] == true {
                let fields = step.as_object_mut().ok_or("INVALID_STORE")?;
                fields.shift_remove("blockedReason");
                fields.shift_remove("blockedNeed");
            }
            workflow::record_output(room, index, row)?;
        }
        Ok(())
    }
}
