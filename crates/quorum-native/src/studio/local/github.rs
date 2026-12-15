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
    state: Mutex<Publication>,
}

#[derive(Default)]
struct Publication {
    published: Option<(Topic, Value)>,
    closed: bool,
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
        "description":"Access this project's GitHub origin with the selected room account. status: optionally branch and pr. fetch: branch + exact remote head SHA into local Git objects only (use the SHA, no ref updates). publish: push a checked local topic branch at head SHA and open or reuse its PR; supply branch, head, base, title, body, draft (default true). merge: only an approved ready PR published in this turn; supply branch, head, base, pr number and verification evidence. Send only fields for this action. No credentials, arbitrary endpoints, force or admin operations.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
            "action":{"type":"string","enum":["status","fetch","publish","merge"]},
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
    fn github_access(&self, room: &str) -> Result<(String, watch::Receiver<bool>)> {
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
        Ok((account.to_owned(), stop))
    }

    pub(crate) async fn bind_github(mut self, room: &str) -> Self {
        if let Ok((account, _)) = self.github_access(room) {
            // Take the repository snapshot before any model tools can run.
            if let Ok(repo) = devtools::github_origin(&self.project).await {
                self.github = Some(Arc::new(Grant {
                    room: room.into(),
                    account,
                    repo,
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
            "\nGitHub 대상은 {}이며 방에서 선택한 계정은 {}입니다. 일반 셸과 GitHub 인증은 분리되어 있습니다. 원격 조회·가져오기·PR 제출·병합에는 quorum_github를 사용하세요. 셸의 gh 인증, 계정 전환, 토큰 조회와 원격 쓰기 우회는 하지 마세요. status는 원격 기본 브랜치와 SHA를 반환합니다. fetch는 branch와 head(전체 SHA)를 받아 객체만 가져오므로 원격 추적 브랜치 대신 반환한 SHA를 사용하세요.\n이번 사용자 요청에서 원격 변경을 명시적으로 위임받은 경우에만 저장소 검사와 커밋 규칙을 확인하고 publish로 검증한 작업 브랜치와 PR을 제출하세요. 같은 저장소의 다른 작업 사본에 있는 브랜치도 가능합니다. 병합까지 위임받은 경우 draft=false로 제출하고 status에 pr 번호를 넣어 실제 검사를 확인하세요. 기존 열린 PR은 같은 branch와 head로 publish하면 재사용합니다. 필수 검사를 건너뛰지 마세요. 원격 검사가 시작되지 않았다면 사용자 허용 범위의 동등한 로컬 검사 근거가 있어야 합니다. 이번에 명시적으로 위임받은 병합만 merge에 정확한 PR 번호·branch·base·head·verification(검사 결과 한 줄)을 전달하세요. 응답 불명 시 status로 대조하고 외부 작업을 반복하지 마세요. 병합 후 배포는 병합된 SHA 기준으로 진행하세요.",self.repo,self.account));
    }

    async fn check(&self, local: &Local, room: &str) -> Result<watch::Receiver<bool>> {
        if self.room != room || devtools::github_origin(&local.project).await? != self.repo {
            return Err("GH_REMOTE");
        }
        let (account, stop) = local.github_access(room)?;
        if account != self.account {
            return Err("GH_ACCOUNT");
        }
        Ok(stop)
    }

    async fn approve(&self, local: &Local, room: &str, summary: &str) -> Result<()> {
        let gate =
            Gate::open(&local.app, room, local.index, &local.project, true)?.ok_or(DENIED)?;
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
                devtools::repository_status(root, account, repo, &branch, pr).await
            }
            Request::Fetch { branch, head } => {
                devtools::fetch_branch(root, account, repo, &branch, &head).await
            }
            Request::Publish {
                branch,
                head,
                base,
                title,
                body,
                draft,
            } => {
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
                self.approve(local, room, &summary).await?;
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
                let checks = if failures > 0 {
                    format!(
                        "원격 검사 {count}건 통과 · 시작 실패 {failures}건 (startup_failure) · 동등한 로컬 검사 통과 근거 확인 필요"
                    )
                } else if count == 0 {
                    "원격 검사 결과 없음".into()
                } else {
                    format!("원격 검사 {count}건 통과")
                };
                let summary = format!(
                    "GitHub PR 일반 병합 · {account} · {repo} #{pr} · {} → {} · {} · 기준 {current} · {checks} · 실행자 보고 {verification}",
                    topic.branch, topic.base, topic.head
                );
                state.closed = true;
                self.approve(local, room, &summary).await?;
                devtools::merge_topic(root, account, repo, &topic, &info).await
            }
        }
    }
}
