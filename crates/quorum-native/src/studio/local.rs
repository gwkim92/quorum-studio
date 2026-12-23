//! The host exposes only approved, live tools for this exact work step.
//! The MCP client never supplies a project, sender, command grant or run ID.
mod github;
mod protocol;
mod read_recovery;
#[cfg(test)]
mod tests;
mod tfvars;
use crate::Result;
use crate::studio::{
    Shared,
    classic::{devtools, media, rooms, workflow},
};
pub(crate) use protocol::{Reports, apply_brief};
use serde_json::{Value, json};
use std::path::Path;
use std::path::PathBuf;

// A browser review is independent of the command grant. Recheck the actual
// local room and active turn, including immediately before returning evidence.
pub(crate) fn browser_run<'a>(
    s: &'a super::Studio,
    room: &str,
    project: &Path,
) -> Result<&'a Value> {
    let current = s.data["rooms"]
        .as_array()
        .and_then(|list| list.iter().find(|r| r["id"] == room))
        .ok_or("ROOM_NOT_FOUND")?;
    if !s.edits
        || s.fault
        || s.project != project
        || s.changing_checkout()
        || s.remote_room(current)
        || current["followup"]["status"] == "started"
        || s.active.get(room).is_none_or(|live| *live.stop.borrow())
        || !rooms::access(current, project, "computerUse")
    {
        return Err("PERMISSION_REQUIRED");
    }
    Ok(&current["nativeRun"])
}

fn memory_allowed(room: &Value, run: &Value, index: usize, project: &Path) -> bool {
    let step = &run["steps"][index];
    room["workspace"].as_str() == project.to_str()
        && room["autoSessionMemory"] != false
        && room["demo"] != true
        && room["followup"]["status"] != "started"
        && run["classic"] == true
        && (step["role"] == "decide"
            || (step["role"] == "work" && run["write"] == true && step["write"] != false))
        && [
            "mailId",
            "mailCall",
            "automationId",
            "followupId",
            "selectedWorktree",
        ]
        .iter()
        .all(|k| run[*k].is_null())
        && [
            "retry",
            "remote",
            "isolated",
            "demo",
            "computerUse",
            "transfer",
        ]
        .iter()
        .all(|k| run[*k] != true)
}

#[derive(Clone)]
pub(crate) struct Local {
    pub(crate) browser: Option<crate::browser::Review>,
    app: Shared,
    delivery: Option<std::sync::Arc<quorum_process::child::watchdog::TurnWatch>>,
    project: PathBuf,
    run_id: String,
    index: usize,
    shell: bool,
    review_shell: bool,
    // The only checks of a review that has no permission of the room.
    approved: Vec<String>,
    host: bool,
    tfvars: Option<tfvars::Grant>,
    isolated: bool,
    workspace_only: bool,
    automatic_delivery: bool,
    room_gh: bool,
    github: Option<std::sync::Arc<github::Grant>>,
    reports: Reports,
    direct: bool,
    memory: bool,
    continued: bool,
    mail: bool,
    reply: Option<String>,
}
impl Local {
    pub(crate) fn open(
        app: &Shared,
        room: &str,
        index: usize,
        project: &Path,
        run: &Value,
        write: bool,
    ) -> Result<Option<Self>> {
        let s = app.lock().map_err(|_| "STATE")?;
        let data = s.data["rooms"].as_array().ok_or("INVALID_STORE")?;
        let current = data
            .iter()
            .find(|r| r["id"] == room)
            .ok_or("ROOM_NOT_FOUND")?;
        let isolated = run["isolated"] == true;
        if !devtools::step_cwd_matches(&s, run, index, project)
            || s.remote_room(current)
            || current["demo"] == true
            || run["demo"] == true
            || run["remote"] == true
            || run["automationId"].is_string()
            || run["computerUse"] == true
            || run["followupId"].is_string()
        {
            return Ok(None);
        }
        let reply = run["mailId"].as_str().map(str::to_owned);
        let direct = write && run["classic"] == true && reply.is_none();
        let review = !write
            && run["classic"] == true
            && reply.is_none()
            && run["steps"][index]["role"] == "review";
        let grant = if direct || review {
            devtools::agent_grant(&s, room, index, project).ok()
        } else {
            None
        };
        let host = matches!(grant, Some((devtools::CommandScope::HostRetry, _)));
        let approved = if review && grant.is_none() {
            workflow::approval::approved(&s, room, index, project).to_vec()
        } else {
            Vec::new()
        };
        let any_check = approved.is_empty();
        let review_shell = !any_check
            || review && matches!(grant, Some((devtools::CommandScope::ReadOnlyVerify, _)));
        if isolated && ((!write && !review_shell) || run["classic"] != true || reply.is_some()) {
            return Ok(None);
        }
        let deciding = run["classic"] == true && run["steps"][index]["role"] == "decide";
        let reviewing = run["classic"] == true
            && run["requiresEdit"] == true
            && !write
            && run["steps"][index]["role"] == "review"
            && run["steps"][index]["agent"] == "anti";
        let browser = if review && run["steps"][index]["browserRequired"] == true {
            crate::browser::Review::open(app, &s, room, index, project, run)?
        } else {
            None
        };
        let shell = (direct && grant.is_some()) || review_shell;
        if (run["retry"] == true || isolated) && !reviewing && !shell && browser.is_none() {
            return Ok(None);
        }
        // Renewed and isolated grants stay limited to the step's verification tools.
        let direct = direct && !isolated && run["retry"] != true;
        let memory =
            !isolated && (direct || deciding) && memory_allowed(current, run, index, project);
        let workspace_only = workflow::workspace_only(run, &run["steps"][index]);
        let mail = direct
            && !host
            && run["requestedMode"] != "auto"
            && !workspace_only
            && data.iter().any(|r| {
                r["id"] != room
                    && r["demo"] != true
                    && r["workspace"] == current["workspace"]
                    && !s.remote_room(r)
            });
        if !(shell
            || deciding
            || reviewing
            || browser.is_some()
            || direct
            || write && reply.is_some())
        {
            return Ok(None);
        }
        let mut reports = if deciding {
            Reports::new(Some(run))
        } else if reviewing {
            Reports::for_review(run, &run["steps"][index])
        } else {
            Reports::default()
        };
        if review_shell && run["requiresEdit"] == true {
            reports.proofs = workflow::ReviewProofs::new(run, &run["steps"][index]);
            if let Some(cache) = s.review_caches.get(room) {
                reports.proofs.cache = cache.clone();
            }
        }
        if review_shell && any_check {
            reports.proofs.linked_roots = devtools::linked_test_roots(&s, room, index, project)?;
        }
        Ok(Some(Self {
            browser,
            app: app.clone(),
            delivery: None,
            project: project.into(),
            run_id: run["id"].as_str().ok_or("STALE_RUN")?.into(),
            index,
            shell,
            review_shell,
            approved,
            host,
            tfvars: grant.and_then(|(scope, live)| {
                tfvars::Grant::open(current, run, index, &s.project, scope, live)
            }),
            isolated,
            workspace_only,
            automatic_delivery: run["requestedMode"] == "auto" && run["action"] == "direct",
            github: None,
            room_gh: shell
                && any_check
                && !host
                && !isolated
                && !workspace_only
                && current["ghAccount"]
                    .as_str()
                    .is_some_and(crate::accounts::valid_gh),
            reports,
            direct,
            memory,
            continued: false,
            mail,
            reply,
        }))
    }
    pub(crate) fn continued(mut self, v: bool) -> Self {
        self.continued = v;
        self
    }
    pub(crate) fn watch_delivery(
        mut self,
        watch: std::sync::Arc<quorum_process::child::watchdog::TurnWatch>,
    ) -> Self {
        self.delivery = Some(watch);
        self
    }
    pub(crate) fn reports(&self) -> Reports {
        self.reports.clone()
    }
    pub(crate) fn instructions(&self, prompt: &mut String) {
        if let Some(browser) = &self.browser {
            browser.instructions(prompt);
        }
        if self.memory {
            prompt.push_str("\n이 방에서 확정한 결정이나 제약은 quorum_save_memory로 같은 방의 참여자에게 공유할 수 있습니다. 인증 정보나 개인정보는 기록하지 마세요.");
        }
        let any_check = self.approved.is_empty();
        if !any_check {
            prompt.push_str(&workflow::approval::guidance(&self.approved));
        }
        if self.reports.proofs.targeted() {
            prompt.push_str("\n이번 보정에서는 quorum_run_command로 지정된 checkId의 누락된 검사만 실행하세요. 직접 셸을 사용하거나 완료한 검사까지 다시 실행하지 마세요.");
        } else if self.review_shell && any_check {
            prompt.push_str("\n검증 단계에서는 quorum_run_command로 읽기 전용 git diff/status/log/show 조회와 프로젝트 테스트·빌드·타입 검사(예: git status --short, git diff --stat, npm test, node --test, cargo test, pytest 등)를 직접 실행해 근거를 확인하세요. 증거 파일의 SHA-256은 quorum_run_command로 shasum -a 256 FILE 또는 sha256sum FILE을 요청하세요. 프로젝트 기준 경로로 일반 파일 하나(최대 8 MiB)를 지정하면 호스트가 직접 계산합니다. 격리 작업 사본에서는 프로젝트에 등록된 check:*, verify:*, lint:* 정적 검사를 npm run <이름>으로 요청할 수 있습니다. 파일 쓰기나 하위 프로세스가 필요한 검사는 이 경로에서 실행할 수 없습니다.");
        } else if self.workspace_only && self.shell {
            prompt.push_str(
                "\n자동 모드에서는 테스트·빌드·타입 검사와 읽기 전용 Git 조회, 허용된 정적 검사만 실행하세요. 일반 파일 읽기와 검색은 내장 읽기/검색 도구를 사용하세요.",
            );
        }
        if any_check && !self.reports.proofs.ids.is_empty() {
            prompt.push_str("\nquorum_run_command로 테스트를 실행할 때 checkId에 필수 검사 ID를 지정하세요. 하나뿐이면 생략할 수 있습니다. discovery=true인 목록 조회는 실행한 테스트 수에 포함하지 마세요. 미완료 명령을 다시 실행한 경우 그 명령에서 받은 verification.id를 제출하세요. 미실행·건너뜀이 있으면 프로젝트의 테스트 코드, CI 설정, 마이그레이션에서 전제 조건을 확인하고 같은 명령으로 직접 재검증하세요. PostgreSQL이 필요하면 quorum_run_command의 testDatabase에 engine=postgres, major, 테스트용 포트 환경 변수 이름 portVariable(별도 이름이 없으면 PGPORT), 필요한 roles 배열을 지정하세요. 각 역할에는 name, login, connectionLimit을 넣고 SET ROLE 대상과 마이그레이션에 필요한 역할을 포함하세요. 호스트가 명령마다 임시 DB를 만들고 PGHOST, PGPORT, PGDATABASE, PGUSER, PGPASSWORD를 설정하며 요청한 임시 역할로 전환할 수 있게 합니다. 테스트가 직접 initdb와 pg_ctl을 사용하면 binVariable에 프로젝트가 읽는 PostgreSQL 실행 폴더 환경 변수 이름을 추가하세요. 포트와 실행 폴더가 모두 필요한 묶음은 한 번의 호출에 함께 지정하세요. 호스트가 설치된 버전의 실제 경로를 제공합니다. 경로·접속 URL·비밀번호·기존 DB는 사용하지 마세요.");
            prompt.push_str("\nNode 검사에서 환경에 따라 건너뛰는 사례가 있으면 목록 조회와 reporter 지정 명령을 제외한 원래 테스트와 별도 실행 모두에 caseCoverage=true를 사용하세요. 검증 결과에 skippedFiles가 있으면 해당 파일과 CI 설정을 읽고 별도 환경에서 그 테스트를 직접 실행하세요. 일반 검사에 DB 접속 변수를 일괄 주입하지 마세요. 테스트가 자체 서버를 띄우면 testDatabase에 urlOnly=true와 필요한 binVariables를 함께 지정하여 공용 PG 변수를 생략할 수 있습니다. CI에서만 실행하는 DB 검사는 프로젝트에 선언된 절차에 따라 별도로 실행하세요. testDatabase에서 urlVariables는 DATABASE_URL 등의 변수명, testFlags는 로컬 DB 테스트 활성화 변수명 목록, migrationScript는 선행 초기화 npm 스크립트명입니다. CI의 고정 테스트 계정이 필요하면 fixtureFrom에 PostgreSQL 서비스가 선언된 .github/workflows/ 파일 경로를 지정하세요. 역할 생성이 필수인 경우에만 createRole=true를 사용하세요. URL과 비밀번호는 전달하지 마세요. 같은 테스트를 가져오는 상위 파일과 하위 파일의 동시 실행을 피하세요. verification.coverage.complete=true이면 같은 작업 사본에서 필요한 사례를 별도로 통과한 증거입니다. 이때도 해당 verification.id를 제출하세요. 미해결 실패는 계속 보고하세요.");
        }
        if self.review_shell && any_check || self.workspace_only && self.shell {
            prompt.push_str("\n연결된 저장소에서는 quorum_run_command의 cwd에 해당 저장소 루트의 절대 경로를 지정하세요. 읽기 전용 Git 조회(예: git ls-files -- terraform/dev scripts/)와 허용된 정적 검사(예: bash -n scripts/check.sh, tofu fmt -check terraform/dev/main.tf)가 가능합니다. Git 조회에는 git -C <경로>도 사용할 수 있습니다.");
        }
        if !self.reports.proofs.linked_roots.is_empty() {
            prompt.push_str("\n이 방에서는 연결된 저장소의 테스트도 직접 실행할 수 있습니다. 변경된 저장소 루트를 cwd로, 해당 필수 검사 ID를 checkId로 지정하고 테스트 명령과 별도로 전달하세요. 미실행 또는 건너뛴 검사는 같은 저장소에서 누락된 실행 조건을 확인하고 재검증하세요. 주 프로젝트의 결과로 대신할 수 없습니다.");
        }
        if self.tfvars.is_some() {
            prompt.push_str(tfvars::INSTRUCTIONS);
        }
        if let Some(grant) = self.github.as_ref().filter(|_| !self.continued) {
            grant.instructions(prompt);
        } else if self.room_gh {
            prompt.push_str("\n사용자가 GitHub 조회를 요청한 경우에만 quorum_run_command에서 gh pr list, gh issue list, gh run list 또는 list 대신 view와 숫자 ID를 사용하세요. 추가 옵션 없이 현재 프로젝트의 origin을 방 계정으로 조회합니다. 계정 전환이나 토큰 출력은 금지합니다.");
        }
        if self.reports.reviewing() {
            prompt.push_str("\n검토 결과는 quorum_submit_review 도구로 제출하거나 위 형식의 JSON 객체 한 개로 반환하세요.");
        }
    }
    pub(crate) fn tools(&self) -> Value {
        let mut tools = if self.shell {
            crate::terminal::agent_tools()
        } else {
            vec![]
        };
        if self.host || self.isolated || self.workspace_only || self.review_shell {
            tools.retain(|t| t["name"] == "quorum_run_command");
            if self.review_shell {
                for check in &mut tools {
                    check["description"] = json!(
                        "Run a read-only Git inspection or a workspace check. For a SHA-256 digest use shasum -a 256 FILE or sha256sum FILE (one regular workspace file up to 8 MiB). In a linked repository use an absolute root cwd for Git or supported static checks. git -C selects a linked repository for Git only."
                    );
                    if !self.reports.proofs.linked_roots.is_empty() {
                        check["inputSchema"]["properties"]["cwd"]["description"] = json!(
                            "For tests in an approved linked repository use its exact absolute root. Omit for the primary checkout. Repeat the same cwd on recheck."
                        );
                    }
                    check["inputSchema"]["properties"]["command"]["maxLength"] = json!(300);
                    if !self.reports.proofs.ids.is_empty() {
                        let properties = &mut check["inputSchema"]["properties"];
                        properties["checkId"] = json!({"type":"string","enum": self.reports.proofs.ids,
                            "description":"Required for test commands when multiple check IDs are assigned."});
                        properties["caseCoverage"] = json!({"type":"boolean",
                            "description":"For Node tests including npm test, bind skipped tests to actual file and case identities across environments. Use true for suites with conditional cases, omit for discovery and explicit reporters."});
                        properties["testDatabase"] = json!({
                            "type":"object","additionalProperties":false,
                            "description":"Disposable PostgreSQL for one test command. Use PGPORT or the project test port variable. Include roles required by migrations and SET ROLE. For tests that start their own clusters, also set binVariable.",
                            "required":["engine","major","portVariable","roles"],"properties":{
                                "engine":{"type":"string","enum":["postgres"]},
                                "major":{"type":"integer","minimum":10,"maximum":99},
                                "portVariable":{"type":"string"},
                                "binVariable":{"type":"string","description":"Optional test environment variable name for the host-resolved binary directory, e.g. APP_PG17_BIN or TEST_PG_BIN. No paths or URLs."},
                                "binVariables":{"type":"array","maxItems":16,"items":{"type":"string"},"description":"Additional PostgreSQL binary directory aliases required by tests."},
                                "urlVariables":{"type":"array","maxItems":16,"items":{"type":"string"},"description":"Test connection variable names only, e.g. DATABASE_URL. Never provide a URL."},
                                "testFlags":{"type":"array","maxItems":16,"items":{"type":"string"},"description":"Local DB test switches to enable, e.g. RUN_DB_TESTS and ALLOW_LOCAL_DB."},
                                "fixtureFrom":{"type":"string","description":"Relative workflow YAML with a literal loopback DATABASE_URL and matching disposable PostgreSQL service. Only if CI requires fixed test credentials."},
                                "urlOnly":{"type":"boolean","description":"Do not set standard PG variables. Use with urlVariables for CI or binary aliases alone for projects running their own databases."},
                                "createRole":{"type":"boolean","description":"Enable fixture role creation in this disposable cluster on supported PostgreSQL versions. Never grants superuser."},
                                "migrationScript":{"type":"string","description":"Package script name such as db:migrate. Runs offline on the same temporary database before this test only. Requires DATABASE_URL."},
                                "roles":{"type":"array","items":{"type":"object","additionalProperties":false,
                                    "required":["name","login","connectionLimit"],"properties":{
                                        "name":{"type":"string"},"login":{"type":"boolean"},
                                        "connectionLimit":{"type":"integer"}
                                    }}}
                            }
                        });
                    }
                    check["annotations"] = json!({
                        "readOnlyHint": true,
                        "destructiveHint": false,
                        "idempotentHint": true,
                        "openWorldHint": false
                    });
                    if !self.approved.is_empty() {
                        workflow::approval::narrow(check, &self.approved);
                    }
                }
            } else if self.workspace_only {
                for check in &mut tools {
                    check["description"] = json!(
                        "Run approved project checks for exit code and duration, or read-only Git inspections for output. Linked repositories support read-only Git and approved static checks via cwd, or Git via git -C."
                    );
                    if !self.reports.proofs.linked_roots.is_empty() {
                        check["inputSchema"]["properties"]["cwd"]["description"] = json!(
                            "For tests in an approved linked repository use its exact absolute root. Omit for the primary checkout. Repeat the same cwd on recheck."
                        );
                    }
                    check["inputSchema"]["properties"]["command"]["maxLength"] = json!(300);
                    check["annotations"] = json!({
                        "readOnlyHint": true,
                        "destructiveHint": false,
                        "idempotentHint": true,
                        "openWorldHint": false
                    });
                }
            }
        }
        if self.github.is_some() && !self.continued {
            tools.push(github::tool());
        }
        if self.tfvars.is_some() {
            tools.push(tfvars::tool());
        }
        if self.mail || self.reply.is_some() {
            let ops = if self.mail {
                json!(["list", "read", "wait", "send"])
            } else {
                json!(["attach"])
            };
            tools.push(json!({"name":"quorum_session_mail","description":"Communicate with another session in the same project. Use the latest revision. Attach files only to a running reply.",
                "inputSchema":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
                "action":{"type":"string","enum":ops},"to":{"type":"string"},"id":{"type":"string"},"rev":{"type":"string"},
                "kind":{"type":"string","enum":["message","question","task","reply","result"]},"text":{"type":"string","maxLength":4000},
                "paths":{"type":"array","maxItems":6,"items":{"type":"string"}}}}}));
        }
        if self.reports.deciding() || self.reports.reviewing() || self.direct {
            tools.extend(protocol::tools(&self.reports));
        }
        if self.host {
            // Foreground work keeps reporting and memory. This grant cannot
            // request a browser or turn into a reusable room capability.
            for tool in tools
                .iter_mut()
                .filter(|t| t["name"] == "quorum_request_permission")
            {
                tool["inputSchema"]["properties"]["capability"]["enum"] = json!(["userAction"]);
            }
        }
        if self.memory {
            tools.push(protocol::memory_tool());
        }
        if let Some(browser) = &self.browser {
            tools.extend(browser.tools());
        }
        Value::Array(tools)
    }
    pub(crate) async fn call(&self, room: &str, name: &str, args: &Value) -> Result<Value> {
        if self.reports.summary_only() {
            return Err("PERMISSION_REQUIRED");
        }
        if let Some(watch) = &self.delivery {
            watch.tool_started();
        }
        if name.starts_with("quorum_browser_") {
            return self
                .browser
                .as_ref()
                .ok_or("PERMISSION_REQUIRED")?
                .invoke(room, name, args)
                .await;
        }
        let terminal = {
            let mut s = self.app.lock().map_err(|_| "STATE")?;
            let current = s.data["rooms"]
                .as_array()
                .and_then(|list| list.iter().find(|r| r["id"] == room))
                .ok_or("ROOM_NOT_FOUND")?;
            let n = &current["nativeRun"];
            if !crate::studio::classic::devtools::step_cwd_matches(&s, n, self.index, &self.project)
                || n["id"] != self.run_id
                || n["status"] != "running"
                || n["steps"][self.index]["status"] != "running"
                || n["stopping"] == true
                || s.remote_room(current)
            {
                return Err("STALE_RUN");
            }
            if (self.isolated || self.review_shell)
                && name != "quorum_run_command"
                && name != tfvars::NAME
                && !(self.reports.reviewing() && name == "quorum_submit_review")
            {
                return Err("PERMISSION_REQUIRED");
            }
            if name == protocol::MEMORY {
                if !self.memory
                    || s.fault
                    || s.active.get(room).is_none_or(|live| *live.stop.borrow())
                    || !memory_allowed(current, n, self.index, &self.project)
                {
                    return Err("PERMISSION_REQUIRED");
                }
                let mut next = s.data.clone();
                rooms::remember_agent_note(super::find(&mut next, room)?, self.index, args)?;
                s.commit(next)?;
                return Ok(json!({"content":[{"type":"text","text":"{\"ok\":true}"}]}));
            }
            s.terminal.clone()
        };
        let data = if name == github::NAME {
            self.github
                .as_ref()
                .ok_or("PERMISSION_REQUIRED")?
                .call(self, room, args)
                .await?
        } else if name == tfvars::NAME {
            self.tfvars
                .as_ref()
                .ok_or("PERMISSION_REQUIRED")?
                .inspect(self, room, args)
                .await?
        } else if name == "quorum_session_mail" && (self.mail || self.reply.is_some()) {
            media::mail_tool(
                &self.app,
                room,
                self.reply.as_deref(),
                args,
                &self.run_id,
                self.index,
            )
            .await?
        } else if self.shell
            && crate::terminal::agent_tools()
                .iter()
                .any(|t| t["name"] == name)
        {
            // What was not offered is no check that this review still owes.
            if !self.approved.is_empty() && !workflow::approval::covers(&self.approved, args) {
                return Err("PERMISSION_REQUIRED");
            }
            let proofs = &self.reports.proofs;
            let target = if self.review_shell {
                proofs.target(args, &self.project)?
            } else {
                None
            };
            if target.is_none()
                && (args.get("testDatabase").is_some() || args.get("caseCoverage").is_some())
            {
                return Err("PERMISSION_REQUIRED");
            }
            let file = args["command"]
                .as_str()
                .and_then(crate::terminal::review_checksum);
            // Never fingerprint a path supplied by a model. Resolve the
            // frozen review scope and recheck its live grant before each read.
            let ensure_live = |root: &Path| -> Result<()> {
                if root != self.project {
                    let s = self.app.lock().map_err(|_| "STATE")?;
                    if !devtools::linked_test_roots(&s, room, self.index, &self.project)?
                        .iter()
                        .any(|p| p == root)
                    {
                        return Err("PERMISSION_REQUIRED");
                    }
                }
                Ok(())
            };
            let mut before = if let Some(check) = target.as_ref().filter(|_| file.is_none()) {
                let root = check.root(&self.project);
                if let Err(error) = ensure_live(root) {
                    proofs.unexecuted(check.clone(), args)?;
                    return Err(error);
                }
                crate::undo::verification_stamp(root).await.ok()
            } else {
                None
            };
            if let Some(reused) = target
                .as_ref()
                .and_then(|check| proofs.reused(check, before.as_deref(), &self.project))
            {
                // The checkout read can yield. Require the live grant again
                // even though no second command will be launched.
                let s = self.app.lock().map_err(|_| "STATE")?;
                let (scope, _) =
                    workflow::approval::command_grant(&s, room, self.index, &self.project, args)?;
                if scope != devtools::CommandScope::ReadOnlyVerify {
                    return Err("PERMISSION_REQUIRED");
                }
                if let Some(root) = target.as_ref().map(|check| check.root(&self.project)) {
                    if root != self.project
                        && !devtools::linked_test_roots(&s, room, self.index, &self.project)?
                            .iter()
                            .any(|p| p == root)
                    {
                        return Err("PERMISSION_REQUIRED");
                    }
                }
                return Ok(json!({"content":[{"type":"text","text":reused.to_string()}]}));
            }
            let mut with_cases;
            let args = if args.get("caseCoverage").is_none()
                && target.as_ref().is_some_and(|t| {
                    proofs.needs_cases(t, args["command"].as_str().unwrap_or_default())
                }) {
                with_cases = args.clone();
                with_cases["caseCoverage"] = json!(true);
                &with_cases
            } else {
                args
            };
            let started = std::time::Instant::now();
            let response = terminal
                .agent_call(&self.app, room, self.index, &self.project, name, args)
                .await;
            // Rejection, launch failure and timeout have no process report.
            // Keep the obligation even if the reviewer later omits the ID.
            let mut result = match response {
                Ok(result) => result,
                Err(error) => {
                    if let Some(check) = target {
                        proofs.unexecuted(check, args)?;
                    }
                    return Err(error);
                }
            };
            if let Some(check) = target.as_ref() {
                if let Err(error) = self
                    .retry_load(
                        room,
                        args,
                        check.root(&self.project),
                        &mut before,
                        &mut result,
                        started,
                    )
                    .await
                {
                    proofs.unexecuted(check.clone(), args)?;
                    return Err(error);
                }
            }
            let report = result
                .as_object_mut()
                .and_then(|o| o.remove("_testExecution"));
            if let Some(check) = target {
                let root = check.root(&self.project);
                if let Err(error) = ensure_live(root) {
                    proofs.unexecuted(check, args)?;
                    return Err(error);
                }
                if result["cwd"].as_str().map(Path::new) != Some(root) {
                    proofs.unexecuted(check, args)?;
                    return Err("STALE_RUN");
                }
                let report = report.unwrap_or_else(|| json!({"format":"command"}));
                // A native checksum observes one file, which may be ignored by
                // Git. Bind the exact bytes returned by the host, never stdout
                // from a provider process, to a fresh read of that same path.
                let (before, after) = if let Some(path) = file {
                    (
                        report["sha256"].as_str().map(str::to_owned),
                        crate::terminal::checksum_digest(root, root, path)
                            .await
                            .ok(),
                    )
                } else {
                    (before, crate::undo::verification_stamp(root).await.ok())
                };
                proofs.record(check, before, after, &mut result, report)?;
            } else if let Some(hash) = report.as_ref().and_then(|r| r["sha256"].as_str()) {
                let cwd = result["cwd"].as_str().ok_or("STATE")?;
                let command = result["command"].as_str().ok_or("STATE")?;
                if Path::new(cwd) == self.project {
                    proofs.observe_file("", command, hash)?;
                } else if proofs.linked_roots.iter().any(|p| p == Path::new(cwd)) {
                    proofs.observe_file(cwd, command, hash)?;
                }
            }
            result
        } else if (self.reports.deciding() || self.reports.reviewing() || self.direct)
            && protocol::allowed(self.reports.deciding(), self.reports.reviewing(), name)
        {
            if name == "quorum_request_permission" {
                let key = args["capability"].as_str().ok_or("INVALID_INPUT")?;
                if (self.workspace_only && matches!(key, "fullAccess" | "computerUse"))
                    || key != "userAction"
                        && (self.host || self.continued || self.automatic_delivery)
                {
                    return Err("PERMISSION_REQUIRED");
                }
                let why = protocol::why(args)?;
                let gate = crate::studio::classic::integrations::Gate::open(
                    &self.app,
                    room,
                    self.index,
                    &self.project,
                    true,
                )?
                .ok_or("PERMISSION_REQUIRED")?;
                if key != "userAction" {
                    self.reports.submit(name, args)?;
                }
                if let Some(watch) = &self.delivery {
                    watch.pause(true);
                }
                let decision = gate.capability(key, why, protocol::check(args)?).await;
                if let Some(watch) = &self.delivery {
                    watch.pause(false);
                }
                let approved = decision?;
                if approved && key != "userAction" {
                    self.reports.approve(key)?;
                }
                json!({"approved":approved,"restart":key!="userAction" && approved,"blocked":!approved})
            } else {
                self.reports.submit(name, args)?
            }
        } else {
            return Err("PERMISSION_REQUIRED");
        };
        let text = data.to_string();
        if text.len() > 1024 * 1024 {
            return Err("OUTPUT_LIMIT");
        }
        Ok(json!({"content":[{"type":"text","text":text}]}))
    }
}
