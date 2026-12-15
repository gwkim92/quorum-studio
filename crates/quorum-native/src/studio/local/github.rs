//! A selected GitHub account stays inside the host. Each tool call is tied
//! to the original local writer, the project's origin and a live turn.
use super::{Local, Result, Value, devtools, json, rooms, workflow};
use crate::{accounts, studio::classic::integrations::Gate};
use devtools::Topic;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::{Mutex, watch};

pub(super) const NAME: &str = "quorum_github";
const DENIED: &str = "PERMISSION_REQUIRED";
const INVALID: &str = "INVALID_INPUT";

pub(super) struct Grant {
    room: String,
    account: String,
    repo: String,
    authority: Authority,
    state: Mutex<Publication>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Authority {
    Manual,
    ReadOnly,
    Push,
    Publish,
    Merge,
}

#[derive(Debug, PartialEq, Eq)]
enum Approval {
    Confirm,
    Delegated,
}

impl Authority {
    // Only after direct_executor validates the live writer. The host pins
    // this scope at tool creation and rechecks it on every call.
    fn for_executor(run: &Value) -> Self {
        if run["requestedMode"].is_null() && run["action"].is_null() {
            return Self::Manual;
        }
        if run["requestedMode"] != "auto" || run["action"] != "direct" {
            return Self::ReadOnly;
        }
        match run["directAuthority"]["github"].as_str() {
            Some("push") => Self::Push,
            Some("publish") => Self::Publish,
            Some("merge") => Self::Merge,
            _ => Self::ReadOnly,
        }
    }

    fn publish(self) -> Result<Approval> {
        match self {
            Self::Manual => Ok(Approval::Confirm),
            Self::ReadOnly | Self::Push => Err(DENIED),
            Self::Publish | Self::Merge => Ok(Approval::Delegated),
        }
    }

    fn merge(self) -> Result<Approval> {
        match self {
            Self::Merge => Ok(Approval::Delegated),
            Self::Manual => Ok(Approval::Confirm),
            Self::ReadOnly | Self::Push | Self::Publish => Err(DENIED),
        }
    }
}

fn needs_local_checks(checks: u64, startup_failures: u64) -> bool {
    checks == 0 || startup_failures != 0
}

impl Approval {
    fn with_remote_checks(self, checks: u64, startup_failures: u64) -> Self {
        if needs_local_checks(checks, startup_failures) {
            Self::Confirm
        } else {
            self
        }
    }
}

#[derive(Default)]
struct Publication {
    published: Option<(Topic, Value)>,
    closed: bool,
}

impl Publication {
    fn reserve_push(&mut self, authority: Authority) -> Result<Approval> {
        if authority != Authority::Push || self.closed || self.published.is_some() {
            return Err(DENIED);
        }
        // Never retry a push after losing the remote response.
        self.closed = true;
        Ok(Approval::Delegated)
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Status {
        #[serde(default)]
        branch: String,
        pr: Option<u64>,
    },
    Fetch {
        branch: String,
        head: String,
    },
    Push {
        branch: String,
        head: String,
        base: String,
    },
    Publish {
        branch: String,
        head: String,
        base: String,
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default = "draft_default")]
        draft: bool,
    },
    Merge {
        branch: String,
        head: String,
        base: String,
        pr: u64,
        verification: String,
    },
}

fn draft_default() -> bool {
    true
}

pub(super) fn tool() -> Value {
    let branch = json!({"type":"string","maxLength":240});
    json!({
        "name":NAME,
        "description":"Access this project's GitHub origin with the selected room account. status: optionally branch and pr. After publish, query status with pr alone for mergePlan. fetch: branch + exact remote head SHA into local Git objects only (use the SHA, no ref updates). push: only for a branch-only delegation, supply branch, head, base without creating or updating a PR. publish: push a checked local topic branch at head SHA and open or reuse its PR; supply branch, head, base, title, body, draft (default true). merge: request normal merge of the ready PR published or reused this turn. Supply branch, head, base, pr and verification evidence. After required checks, call merge once. For in_tool approval this call opens the host confirmation and waits. Do not request approval in chat or via userAction. Send only fields for this action. No credentials, arbitrary endpoints, force or admin operations.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
            "action":{"type":"string","enum":["status","fetch","push","publish","merge"]},
            "branch":branch, "base":branch, "head":{"type":"string","pattern":"^[0-9a-f]{40}$"},
            "pr":{"type":"integer","minimum":1}, "title":{"type":"string","maxLength":160},
            "body":{"type":"string","maxLength":8000}, "draft":{"type":"boolean"},
            "verification":{"type":"string","maxLength":460}
        }},
        "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true}
    })
}

fn topic(branch: &str, head: &str, base: &str) -> bool {
    devtools::valid_branch(branch)
        && branch.contains('/')
        && devtools::valid_branch(base)
        && branch != base
        && devtools::valid_oid(head)
}

impl Request {
    fn parse(args: &Value) -> Result<Self> {
        let req: Self = serde_json::from_value(args.clone()).map_err(|_| INVALID)?;
        let label = |s: &str, cap: usize| {
            !s.trim().is_empty() && s.chars().count() <= cap && !s.chars().any(char::is_control)
        };
        let valid = match &req {
            Self::Status { branch, pr } => {
                (branch.is_empty() || devtools::valid_branch(branch)) && *pr != Some(0)
            }
            Self::Fetch { branch, head } => {
                devtools::valid_branch(branch) && devtools::valid_oid(head)
            }
            Self::Push { branch, head, base } => topic(branch, head, base),
            Self::Publish {
                branch,
                head,
                base,
                title,
                body,
                ..
            } => {
                topic(branch, head, base)
                    && label(title, 160)
                    && body.chars().count() <= 8000
                    && !body.contains('\0')
                    && !rooms::contains_credential(title)
                    && !rooms::contains_credential(body)
            }
            Self::Merge {
                branch,
                head,
                base,
                pr,
                verification,
            } => {
                topic(branch, head, base)
                    && *pr > 0
                    && label(verification, 460)
                    && !rooms::contains_credential(verification)
            }
        };
        valid.then_some(req).ok_or(INVALID)
    }
}

impl Local {
    fn github_access(&self, room: &str) -> Result<(String, Authority, watch::Receiver<bool>)> {
        if self.continued
            || !self.room_gh
            || !self.direct
            || !self.shell
            || self.isolated
            || self.workspace_only
            || self.review_shell
        {
            return Err(DENIED);
        }
        let s = self.app.lock().map_err(|_| "STATE")?;
        let (scope, stop) = devtools::agent_grant(&s, room, self.index, &self.project)?;
        let r = s.data["rooms"]
            .as_array()
            .and_then(|list| list.iter().find(|r| r["id"] == room))
            .ok_or("ROOM_NOT_FOUND")?;
        let n = &r["nativeRun"];
        let account = r["ghAccount"]
            .as_str()
            .filter(|v| accounts::valid_gh(v))
            .ok_or("GH_ACCOUNT")?;
        if n["id"] != self.run_id
            || n["ghAccount"] != account
            || !workflow::direct_executor(
                n,
                &n["steps"][self.index],
                scope == devtools::CommandScope::Full,
            )
        {
            return Err(DENIED);
        }
        Ok((account.to_owned(), Authority::for_executor(n), stop))
    }

    pub(crate) async fn bind_github(mut self, room: &str) -> Self {
        if let Ok((account, authority, _)) = self.github_access(room) {
            // Take the repository snapshot before any model tools can run.
            if let Ok(repo) = devtools::github_origin(&self.project).await {
                self.github = Some(Arc::new(Grant {
                    room: room.into(),
                    account,
                    repo,
                    authority,
                    state: Mutex::default(),
                }));
            }
        }
        self
    }
}

impl Grant {
    pub(super) fn instructions(&self, prompt: &mut String) {
        prompt.push_str(&format!(
            "\nGitHub 대상은 {}이며 방에서 선택한 계정은 {}입니다. 일반 셸과 GitHub 인증은 분리되어 있습니다. 원격 조회·가져오기·PR 제출·병합에는 quorum_github를 사용하세요. 셸의 gh 인증, 계정 전환, 토큰 조회와 원격 쓰기 우회는 하지 마세요. status는 원격 기본 브랜치와 SHA를 반환합니다. fetch는 branch와 head(전체 SHA)를 받아 객체만 가져오므로 원격 추적 브랜치 대신 반환한 SHA를 사용하세요.",
            self.repo, self.account
        ));
        if self.authority == Authority::ReadOnly {
            prompt.push_str(
                "\n이번 요청은 status와 fetch만 허용합니다. 브랜치 전송, PR 제출과 병합은 하지 마세요.",
            );
            return;
        }
        if self.authority == Authority::Push {
            prompt.push_str("\n이번 요청에서 허용한 원격 변경은 작업 브랜치 전송 한 번뿐입니다. 저장소 검사와 커밋 규칙을 확인하고 quorum_github의 push에 branch, head(전체 SHA), base만 전달하세요. 열린 PR에 연결된 브랜치는 전송할 수 없습니다. PR 제출·수정·병합은 하지 마세요. 응답이 불분명하면 status로 확인하고 전송을 반복하지 마세요.");
            return;
        }
        prompt.push_str("\n이번 사용자가 원격 변경을 요청했거나 위임한 배포에 필수인 경우에만 저장소 검사와 커밋 규칙을 확인하고 publish로 검증한 작업 브랜치와 PR을 한 번 제출하세요. 같은 저장소의 다른 작업 사본에 있는 브랜치도 가능합니다. 기존 열린 PR은 같은 branch와 head로 publish하면 재사용합니다. 응답 불명 시 status로 대조하고 외부 작업을 반복하지 마세요.");
        if self.authority == Authority::Publish {
            prompt.push_str(" 이번 요청은 PR 제출까지만 허용합니다. 병합은 하지 마세요.");
            return;
        }
        prompt.push_str("\n병합을 위임받았거나 맡긴 배포에 프로젝트가 허용한 일반 병합이 필수라면 draft=false로 제출하거나 같은 PR을 재사용하세요. status에 pr 번호만 넣어 실제 검사와 mergePlan을 확인하세요. mergePlan이 없으면 병합하지 말고 검사 실패·진행 중·대상 변경 등 원인을 확인하세요.
mergePlan.verification이 equivalent_local이면 원격 검사 결과가 없거나 일부가 시작되지 않았습니다. 같은 커밋에 대해 허용된 동등한 로컬 검사가 모두 통과해야 합니다. 실제 실패를 대체하거나 필수 검사를 건너뛰지 마세요.
검증을 마치면 merge에 정확한 pr·branch·base·head와 verification(원격 검사 상태와 로컬 통과 근거를 구분한 한 줄)을 전달해 한 번 일반 병합하세요. mergePlan.approval이 in_tool이면 이 호출이 승인 카드를 열고 응답을 기다립니다. 채팅이나 userAction으로 따로 묻거나 카드 요청 전에 작업을 보류하지 마세요. 거절·만료 시 재요청하지 마세요. 배포도 요청받았다면 병합된 SHA를 기준으로 진행하세요.");
    }

    // Preview only the live turn's published PR. Reuse the merge checks, but
    // never reserve a write or treat this snapshot as approval for a later call.
    fn merge_plan(&self, status: &Value) -> Option<Value> {
        let authority = self.authority.merge().ok()?;
        let state = self.state.try_lock().ok()?;
        if state.closed {
            return None;
        }
        let (topic, _) = state.published.as_ref()?;
        let info = devtools::inspect_merge_status(&self.repo, topic, status).ok()?;
        let checks = info["checks"].as_u64()?;
        let failures = info["startupFailures"].as_u64()?;
        let approval = authority.with_remote_checks(checks, failures);
        Some(json!({
            "action": "merge",
            "verification": if needs_local_checks(checks, failures) { "equivalent_local" } else { "remote" },
            "approval": if approval == Approval::Confirm { "in_tool" } else { "delegated" }
        }))
    }

    async fn check(&self, local: &Local, room: &str) -> Result<watch::Receiver<bool>> {
        if self.room != room || devtools::github_origin(&local.project).await? != self.repo {
            return Err("GH_REMOTE");
        }
        let (account, authority, stop) = local.github_access(room)?;
        if account != self.account {
            return Err("GH_ACCOUNT");
        }
        if authority != self.authority {
            return Err(DENIED);
        }
        Ok(stop)
    }

    async fn approve(
        &self,
        local: &Local,
        room: &str,
        approval: Approval,
        summary: &str,
    ) -> Result<()> {
        let gate =
            Gate::open(&local.app, room, local.index, &local.project, true)?.ok_or(DENIED)?;
        if approval == Approval::Delegated {
            if !gate.interactive() || gate.gh_account()?.as_deref() != Some(self.account.as_str()) {
                return Err(DENIED);
            }
            self.check(local, room).await?;
            gate.trace("approval", "사용자 요청으로 GitHub 작업 허용", &self.repo);
            return Ok(());
        }
        if let Some(watch) = &local.delivery {
            watch.pause(true);
        }
        let approved = gate.github_approval(summary).await;
        if let Some(watch) = &local.delivery {
            watch.pause(false);
        }
        if !approved? {
            return Err(DENIED);
        }
        self.check(local, room).await?;
        Ok(())
    }

    pub(super) async fn call(&self, local: &Local, room: &str, args: &Value) -> Result<Value> {
        let request = Request::parse(args)?;
        let mut stop = self.check(local, room).await?;
        let result = tokio::select! {
            biased;
            _=stop.changed()=>return Err("STALE_RUN"),
            v=self.execute(local,room,request)=>v?,
        };
        self.check(local, room).await?;
        Ok(result)
    }

    async fn execute(&self, local: &Local, room: &str, request: Request) -> Result<Value> {
        let root = &local.project;
        let account = &self.account;
        let repo = &self.repo;
        match request {
            Request::Status { branch, pr } => {
                let mut status =
                    devtools::repository_status(root, account, repo, &branch, pr).await?;
                if let Some(plan) = pr.and_then(|_| self.merge_plan(&status)) {
                    status["mergePlan"] = plan;
                }
                Ok(status)
            }
            Request::Fetch { branch, head } => {
                devtools::fetch_branch(root, account, repo, &branch, &head).await
            }
            Request::Push { branch, head, base } => {
                let approval = self
                    .state
                    .try_lock()
                    .map_err(|_| "CUSTOM_BUSY")?
                    .reserve_push(self.authority)?;
                self.approve(local, room, approval, "GitHub 작업 브랜치 전송")
                    .await?;
                devtools::push_topic(root, account, repo, &branch, &head, &base).await
            }
            Request::Publish {
                branch,
                head,
                base,
                title,
                body,
                draft,
            } => {
                let approval = self.authority.publish()?;
                let mut state = self.state.try_lock().map_err(|_| "CUSTOM_BUSY")?;
                if let Some((prev, result)) = &state.published {
                    if prev.branch == branch && prev.head == head && prev.base == base {
                        return Ok(result.clone());
                    }
                    return Err("GH_BRANCH");
                }
                if state.closed {
                    return Err(DENIED);
                }
                state.closed = true;
                let kind = if draft { "초안 PR" } else { "PR" };
                let summary = format!(
                    "GitHub 브랜치 전송 및 {kind} · {account} · {repo} · {branch} → {base} · {head} · {title}\n{body}"
                );
                self.approve(local, room, approval, &summary).await?;
                let result = devtools::publish_topic(
                    root, account, repo, &branch, &head, &base, &title, &body, draft,
                )
                .await?;
                let pr = result["number"].as_u64().ok_or("GH_URL")?;
                state.published = Some((
                    Topic {
                        branch,
                        head,
                        base,
                        pr,
                    },
                    result.clone(),
                ));
                state.closed = false;
                Ok(result)
            }
            Request::Merge {
                branch,
                head,
                base,
                pr,
                verification,
            } => {
                let approval = self.authority.merge()?;
                let mut state = self.state.try_lock().map_err(|_| "CUSTOM_BUSY")?;
                let topic = Topic {
                    branch,
                    head,
                    base,
                    pr,
                };
                if state.closed
                    || !state
                        .published
                        .as_ref()
                        .is_some_and(|(prev, _)| *prev == topic)
                {
                    return Err(DENIED);
                }
                let info = devtools::inspect_merge(root, account, repo, &topic).await?;
                let current = info["baseHead"]
                    .as_str()
                    .filter(|s| devtools::valid_oid(s))
                    .ok_or("GH_MERGE_STALE")?;
                let count = info["checks"].as_u64().ok_or("GH_MERGE_STALE")?;
                let failures = info["startupFailures"].as_u64().ok_or("GH_MERGE_STALE")?;
                let approval = approval.with_remote_checks(count, failures);
                let checks = if failures > 0 {
                    format!(
                        "원격 검사 {count}건 통과 · 시작 실패 {failures}건 (startup_failure) · 동등한 로컬 검사 통과 근거 확인 필요"
                    )
                } else if count == 0 {
                    "원격 검사 결과 없음 · 동등한 로컬 검사 통과 근거 확인 필요".into()
                } else {
                    format!("원격 검사 {count}건 통과")
                };
                let summary = format!(
                    "GitHub PR 일반 병합 · {account} · {repo} #{pr} · {} → {} · {} · 기준 {current} · {checks} · 실행자 보고 {verification}",
                    topic.branch, topic.base, topic.head
                );
                state.closed = true;
                self.approve(local, room, approval, &summary).await?;
                devtools::merge_topic(root, account, repo, &topic, &info).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn automatic(scope: &str) -> Value {
        json!({"requestedMode":"auto","action":"direct","directAuthority":{"github":scope}})
    }

    #[test]
    fn only_explicit_auto_github_delegation_replaces_a_prompt() {
        let manual = Authority::for_executor(&json!({"mode":"work"}));
        assert_eq!(manual.publish(), Ok(Approval::Confirm));
        assert_eq!(
            manual.merge().unwrap().with_remote_checks(1, 0),
            Approval::Confirm
        );
        for run in [
            automatic("none"),
            automatic("admin"),
            json!({"requestedMode":"auto","action":"direct"}),
            json!({"requestedMode":"auto","action":"work","directAuthority":{"github":"merge"}}),
            json!({"requestedMode":"work","action":"direct","directAuthority":{"github":"merge"}}),
        ] {
            let authority = Authority::for_executor(&run);
            assert_eq!(authority.publish(), Err(DENIED));
            assert_eq!(authority.merge(), Err(DENIED));
        }
        let publish = Authority::for_executor(&automatic("publish"));
        assert_eq!(publish.publish(), Ok(Approval::Delegated));
        assert_eq!(publish.merge(), Err(DENIED));
    }

    #[test]
    fn delegated_merge_needs_passing_remote_checks_or_separate_confirmation() {
        let merge = Authority::for_executor(&automatic("merge"));
        assert_eq!(merge.publish(), Ok(Approval::Delegated));
        assert_eq!(
            merge.merge().unwrap().with_remote_checks(2, 0),
            Approval::Delegated
        );
        for (checks, failures) in [(0, 0), (0, 1), (2, 1)] {
            assert_eq!(
                merge.merge().unwrap().with_remote_checks(checks, failures),
                Approval::Confirm
            );
        }
    }

    #[test]
    fn branch_only_push_is_single_use_and_excludes_pull_requests() {
        let mut state = Publication::default();
        for scope in [
            Authority::Manual,
            Authority::ReadOnly,
            Authority::Publish,
            Authority::Merge,
        ] {
            assert_eq!(state.reserve_push(scope), Err(DENIED));
        }
        let push = Authority::for_executor(&automatic("push"));
        assert_eq!(push.publish(), Err(DENIED));
        assert_eq!(push.merge(), Err(DENIED));
        assert_eq!(state.reserve_push(push), Ok(Approval::Delegated));
        assert_eq!(state.reserve_push(push), Err(DENIED));
    }

    #[test]
    fn push_accepts_only_a_topic_with_its_exact_head_and_base() {
        let args =
            json!({"action":"push","branch":"fiture/topic","head":"a".repeat(40),"base":"main"});
        assert!(matches!(Request::parse(&args), Ok(Request::Push { .. })));
        for (key, value) in [
            ("branch", json!("main")),
            ("base", json!("fiture/topic")),
            ("head", json!("abc")),
            ("title", json!("PR")),
            ("draft", json!(false)),
            ("pr", json!(1)),
            ("force", json!(true)),
        ] {
            let mut invalid = args.clone();
            invalid[key] = value;
            assert!(matches!(Request::parse(&invalid), Err(INVALID)), "{key}");
        }
    }
}
