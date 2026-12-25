//! A dependency consumes a specific completed write and its file hashes.
//! A later successful upstream write invalidates its old dependants.
use super::*;

fn policy(r: &Value) -> String {
    let paths: BTreeSet<_> = arr(&r["outputFiles"]).iter().map(text).collect();
    digest(&json!([rooms::verification(r), paths]))
}
fn settings(r: &Value) -> Value {
    json!([
        r["id"],
        r["name"],
        arr(&r["prerequisites"]),
        r["protectOutputs"] == true,
        policy(r)
    ])
}
pub(super) fn version(data: &Value) -> String {
    digest(&json!([
        project(data),
        members(data).map(settings).collect::<Vec<_>>()
    ]))
}
fn sources(r: &Value) -> impl Iterator<Item = &str> {
    arr(&r["prerequisites"]).iter().map(text)
}
fn closure<'a>(data: &'a Value, r: &'a Value) -> BTreeMap<&'a str, &'a Value> {
    let mut visited = BTreeMap::new();
    let mut queue = vec![r];
    while let Some(item) = queue.pop() {
        if visited.insert(text(&item["id"]), item).is_none() {
            queue.extend(sources(item).filter_map(|id| get(data, id).ok()));
        }
    }
    visited
}
pub(super) fn scope(data: &Value, r: &Value) -> String {
    digest(&json!([
        project(data),
        closure(data, r)
            .into_values()
            .map(settings)
            .collect::<Vec<_>>()
    ]))
}
pub(super) fn save(data: &mut Value, id: &str, body: &Value) -> Result<()> {
    if body["version"] != version(data) {
        return Err("STALE_RUN");
    }
    let list = body["prerequisites"]
        .as_array()
        .filter(|v| v.len() <= 16)
        .ok_or("INVALID_INPUT")?;
    let mut seen = BTreeSet::new();
    for item in list {
        let key = item.as_str().ok_or("INVALID_INPUT")?;
        let peer = get(data, key)?;
        if peer["workspace"] == "" {
            return Err("WRONG_PROJECT");
        }
        if !seen.insert(key) || closure(data, peer).contains_key(id) {
            return Err("INVALID_INPUT");
        }
    }
    if !body["protectOutputs"].is_boolean() {
        return Err("INVALID_INPUT");
    }
    if members(data).any(|r| active(r) && closure(data, r).contains_key(id)) {
        return Err("BUSY");
    }
    let r = find(data, id)?;
    r["prerequisites"] = json!(list);
    r["protectOutputs"] = body["protectOutputs"].clone();
    Ok(())
}
fn writing(run: &Value) -> bool {
    run["write"] == true
        || (run["write"].is_null() && matches!(text(&run["mode"]), "work" | "team" | "ship"))
}
fn last_write(r: &Value) -> &Value {
    // A read-only CI observation cannot become a new output. A pending,
    // failed or unknown check must not expose an older successful write
    // either. A pass supersedes only earlier observations of the same
    // repository, branch and commit. Never guess the target of legacy data.
    let mut confirmed = BTreeSet::new();
    for run in std::iter::once(current(r)).chain(arr(&r["history"]).iter().rev()) {
        if writing(run) {
            return run;
        }
        if run["mode"] == "heal-ci" {
            let Some(target) = run["ciTarget"]
                .as_str()
                .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return run;
            };
            if run["status"] != "done" {
                return run;
            }
            if run["ciStatus"] == "passing" {
                confirmed.insert(target);
            } else if !confirmed.contains(target) {
                return run;
            }
        }
    }
    &Value::Null
}
fn invalid(r: &Value, run: &Value, rev: u64) -> &'static str {
    match text(&r["followup"]["status"]) {
        "waiting" => return "후속 작업 예약 대기",
        "held" => return "후속 작업 재승인 필요",
        _ => {}
    }
    if !run["id"].is_string() {
        return "완료된 작업 없음";
    }
    if matches!(text(&run["status"]), "running" | "stopping") {
        return "작업 중";
    }
    if run["awaitingReply"] == true {
        return "답변 대기";
    }
    if run["status"] != "done" {
        return "선행 작업 미완료";
    }
    if super::super::workflow::holds_others(r, run) {
        return "선행 작업 검토 필요";
    }
    if run["mode"] == "heal-ci" && run["write"] != true {
        return "CI 필수 검사 확인 필요";
    }
    if run["worktree"].is_string() || run["merge"]["retained"] == true {
        return "별도 사본 확인 필요";
    }
    if num(&run["projectRevision"]) != rev {
        return "이전 프로젝트 기준";
    }
    // The user took the result with everything that its review and its check
    // left open. Where its files are and what they are based on still counts.
    let accepted = super::super::workflow::end_state(r, run) == Some("accepted");
    for t in selected_steps(r, run) {
        if t["pendingIntegration"] == true || t["worktree"].is_string() {
            return "작업 사본 반영 필요";
        }
        let settled = t["recoveredByHandoff"] == true || accepted && t["role"] == "review";
        if t["status"] != "done" && !settled {
            return "미완료 단계 있음";
        }
        if t["status"] == "done" && revision(t, run) != rev {
            return "이전 기준의 완료 단계 포함";
        }
    }
    if run["outputPolicy"].is_string() && run["outputPolicy"] != policy(r) {
        return "검증 설정 변경";
    }
    let command = rooms::verification(r);
    // The Actions failure predates the local repair. A worker's reply is
    // not evidence that CI passed or that any output was produced.
    if run["mode"] == "heal-ci"
        && (run["ciStatus"] != "failed"
            || (command.is_empty()
                && (arr(&r["outputFiles"]).is_empty() || run["quality"]["ok"] != true)))
    {
        return "CI 수정 결과 검증 필요";
    }
    if !accepted
        && (run["verification"]["ok"] == false
            || (!command.is_empty()
                && super::super::workflow::needs_check(run)
                && (super::super::workflow::verification_status(&run["verification"])
                    != Some("passed")
                    || run["verification"]["command"] != command
                    || run["verification"]["runId"] != run["id"])))
    {
        return "검증 명령 확인 필요";
    }
    if run["quality"]["ok"] == false
        || arr(&r["outputFiles"]).iter().any(|path| {
            !arr(&run["quality"]["files"])
                .iter()
                .any(|f| f["path"] == *path && f["sha256"].is_string() && f["error"].is_null())
        })
    {
        return "필수 결과물 검사 필요";
    }
    ""
}
#[derive(Default)]
struct Inputs {
    hashes: BTreeMap<String, String>,
    done: BTreeMap<String, Value>,
    visiting: BTreeSet<String>,
}
impl Inputs {
    fn visit(&mut self, data: &Value, id: &str, rev: u64) -> Value {
        if let Some(row) = self.done.get(id) {
            return row.clone();
        }
        let Ok(r) = get(data, id) else {
            return json!({"id":id,"name":"삭제되거나 이동한 세션","reason":"연결 해제 필요"});
        };
        if r["workspace"] == "" {
            return json!({"id":id,"name":"삭제되거나 이동한 세션","reason":"연결 해제 필요"});
        }
        let name = clean_line(&r["name"]);
        if self.visiting.len() > 128 || !self.visiting.insert(id.into()) {
            return json!({"id":id,"name":name,"reason":"순환 연결"});
        }
        let run = last_write(r);
        let mut reason = invalid(r, run, rev).to_owned();
        if reason.is_empty() {
            let prior = arr(&run["inputRuns"]);
            for source in sources(r) {
                let parent = self.visit(data, source, rev);
                if !text(&parent["reason"]).is_empty() {
                    reason = format!("{} · {}", text(&parent["name"]), text(&parent["reason"]))
                        .chars()
                        .take(240)
                        .collect();
                    break;
                }
                if !prior
                    .iter()
                    .any(|x| x["id"] == source && x["runId"] == parent["runId"])
                {
                    reason = "선행 결과 갱신 · 다시 실행 필요".into();
                    break;
                }
            }
            if reason.is_empty() && prior.len() != sources(r).count() {
                reason = "선행 관계 변경".into();
            }
        }
        if reason.is_empty() {
            for f in arr(&run["quality"]["files"]) {
                let path = text(&f["path"]);
                let hash = text(&f["sha256"]);
                if !files::valid(path) || !f["error"].is_null() || hash.len() != 64 {
                    reason = "결과물 검사 필요".into();
                    break;
                }
                if self
                    .hashes
                    .insert(path.into(), hash.into())
                    .is_some_and(|old| old != hash)
                {
                    reason = "선행 결과물 간 해시 불일치".into();
                    break;
                }
            }
        }
        self.visiting.remove(id);
        let row = json!({"id":id,"name":name,"reason":reason,"runId":run["id"],"reserved":matches!(text(&r["followup"]["status"]),"waiting"|"held")});
        self.done.insert(id.into(), row.clone());
        row
    }
}
pub(super) fn evaluate(data: &Value, r: &Value) -> (Value, BTreeMap<String, String>) {
    let rev = num(&brief(data)["revision"]);
    let id = text(&r["id"]);
    let mut inputs = Inputs::default();
    inputs.visiting.insert(id.into());
    let required: Vec<_> = sources(r).map(|k| inputs.visit(data, k, rev)).collect();
    let mut blocked = required
        .iter()
        .find(|row| !text(&row["reason"]).is_empty())
        .map(|row| format!("{} · {}", text(&row["name"]), text(&row["reason"])))
        .unwrap_or_default();
    let mut conflicts = Vec::new();
    let outputs: BTreeSet<_> = arr(&r["outputFiles"])
        .iter()
        .map(|p| text(p).to_lowercase())
        .collect();
    for peer in members(data).filter(|peer| peer["id"] != id) {
        let busy = active(peer) && writing(current(peer));
        let paths: Vec<_> = arr(&peer["outputFiles"])
            .iter()
            .filter(|p| outputs.contains(&text(p).to_lowercase()))
            .collect();
        if !paths.is_empty() {
            let protected = peer["protectOutputs"] == true || r["protectOutputs"] == true;
            if busy && protected && blocked.is_empty() {
                blocked = format!(
                    "{} 작업 중 · 같은 결과물 {}",
                    clean_line(&peer["name"]),
                    text(paths[0])
                );
            }
            conflicts.push(json!({"id":peer["id"],"name":clean_line(&peer["name"]),"busy":busy,"protectedPair":protected,"paths":paths}));
        }
        if busy && blocked.is_empty() && closure(data, peer).contains_key(id) {
            blocked = format!(
                "{}에서 이 세션의 결과를 사용 중입니다.",
                clean_line(&peer["name"])
            );
        }
    }
    if inputs.hashes.len() > 128 {
        blocked = "선행 결과물 128개 초과 · 연결을 줄여 주세요.".into();
    }
    (
        json!({"id":id,"required":required,"conflicts":conflicts,"blocked":blocked,"files":inputs.hashes.len(),"protectOutputs":r["protectOutputs"]==true}),
        inputs.hashes,
    )
}
pub(super) fn overview(data: &Value) -> Value {
    json!({"version":version(data),"states":members(data).map(|r|evaluate(data,r).0).collect::<Vec<_>>()})
}
pub(crate) fn admission(data: &Value, id: &str, root: &Path, write: bool) -> Result<Value> {
    let r = get(data, id)?;
    if r["workspace"] == "" && write {
        return Err("WRONG_PROJECT");
    }
    let b = if r["workspace"] == "" {
        brief_fields(&r["privateBrief"])
    } else {
        brief(data)
    };
    let mut pin = json!({"brief":b,"inputRuns":[],"count":0,"outputPolicy":policy(r)});
    if write {
        let (state, hashes) = evaluate(data, r);
        if !text(&state["blocked"]).is_empty() {
            return Err("PREREQUISITES_BLOCKED");
        }
        let mut budget = files::LIMIT;
        for (path, hash) in &hashes {
            if files::check(root, path, &mut budget)["sha256"] != *hash {
                return Err("OUTPUT_CHANGED");
            }
        }
        pin["inputRuns"] = json!(
            arr(&state["required"])
                .iter()
                .map(|r| json!({"id":r["id"],"runId":r["runId"]}))
                .collect::<Vec<_>>()
        );
        pin["count"] = json!(hashes.len());
    }
    Ok(pin)
}
pub(crate) fn pin(run: &mut Value, pin: Value) {
    let old = num(&run["projectRevision"]);
    if let Some(steps) = run["steps"].as_array_mut() {
        for st in steps
            .iter_mut()
            .filter(|v| v.is_object() && v["status"] == "done" && v["projectRevision"].is_null())
        {
            st["projectRevision"] = json!(old);
        }
    }
    run["projectRevision"] = pin["brief"]["revision"].clone();
    if num(&run["projectRevision"]) > 0 && run["remote"] != true && !run["automationId"].is_string()
    {
        run["projectBrief"] = pin["brief"].clone();
    }
    run["inputRuns"] = pin["inputRuns"].clone();
    run["outputPolicy"] = pin["outputPolicy"].clone();
}
pub(crate) fn finish(root: &Path, r: &mut Value) {
    let paths = arr(&r["outputFiles"]);
    if paths.is_empty() || r["nativeRun"]["write"] != true {
        return;
    }
    let mut budget = files::LIMIT;
    let files: Vec<_> = paths
        .iter()
        .take(16)
        .map(|p| files::check(root, text(p), &mut budget))
        .collect();
    let ok = files.len() == paths.len() && files.iter().all(|f| f["sha256"].is_string());
    r["nativeRun"]["quality"] = json!({"ok":ok,"at":now(),"files":files});
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::classic::workflow;

    #[test]
    fn heal_ci_observations_never_replace_work_or_expose_an_older_pass_while_pending() {
        let mut r = json!({
            "history":[{"id":"original","status":"done","mode":"work","write":true}],
            "nativeRun":{"id":"check","status":"done","mode":"heal-ci","write":false}
        });
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["nativeRun"]["ciStatus"] = json!("pending");
        r["nativeRun"]["ciTarget"] = json!("a".repeat(64));
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        let check = r["nativeRun"].clone();
        r["history"].as_array_mut().unwrap().push(check);
        r["nativeRun"] = json!({"id":"later","status":"done","mode":"discuss","write":false});
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["nativeRun"] = json!({"id":"checked","status":"done","mode":"heal-ci","write":false,"ciStatus":"passing"});
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["nativeRun"]["ciTarget"] = json!("a".repeat(64));
        assert_eq!(last_write(&r)["id"], "original");
        assert_eq!(invalid(&r, last_write(&r), 0), "");
        r["history"] = json!([]);
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
    }

    #[test]
    fn an_unproven_result_is_no_finished_dependency_until_the_user_accepts_it() {
        let run = json!({"id":"work","status":"done","mode":"work","write":true,
            "outcome":{"state":"unverified"},"outputPolicy":"now",
            "steps":[{"role":"work","status":"done"},{"role":"review","status":"failed"}],
            "verification":{"command":"npm test","ok":false,"runId":"work","exitCode":1},
            "quality":{"ok":true,"files":[{"path":"report.txt","sha256":"a".repeat(64)}]}});
        let mut room = json!({"history":[run],"nativeRun":{"id":"later","status":"done","mode":"discuss","write":false},
            "verifyCommand":"npm test","nativeClassicVerify":"npm test","outputFiles":["report.txt"]});
        room["history"][0]["outputPolicy"] = json!(policy(&room));
        let reason = |room: &Value| invalid(room, last_write(room), 0);
        assert_eq!(reason(&room), "선행 작업 검토 필요");
        room["history"][0]["outcome"]["state"] = json!("accepted");
        assert_eq!(reason(&room), "", "the user knew what was open");

        // The click was about the review and the check, and about nothing else.
        for (path, value, why) in [
            ("/steps/0/status", json!("waiting"), "미완료 단계 있음"),
            ("/steps/0/worktree", json!("/copy"), "작업 사본 반영 필요"),
            (
                "/steps/0/projectRevision",
                json!(1),
                "이전 기준의 완료 단계 포함",
            ),
            ("/projectRevision", json!(1), "이전 프로젝트 기준"),
            ("/worktree", json!("/copy"), "별도 사본 확인 필요"),
            ("/outputPolicy", json!("other"), "검증 설정 변경"),
            (
                "/quality/files/0/error",
                json!("missing"),
                "필수 결과물 검사 필요",
            ),
        ] {
            let mut other = room.clone();
            let (parent, key) = path.rsplit_once('/').unwrap();
            let run = &mut other["history"][0];
            let parent = if parent.is_empty() {
                Some(run)
            } else {
                run.pointer_mut(parent)
            };
            parent.unwrap()[key] = value;
            assert_eq!(reason(&other), why, "{path}");
        }
        // Without that click the same run is not finished.
        room["history"][0]["outcome"]["state"] = json!("done");
        assert_eq!(reason(&room), "미완료 단계 있음");
    }

    #[test]
    fn the_latest_run_is_judged_like_an_archived_one() {
        let mut room = json!({"nativeRun":{"id":"work","classic":true,"status":"done","mode":"work",
            "write":true,"steps":[{"role":"work","write":true,"status":"done"},
                {"role":"review","status":"done"}]}});
        assert_eq!(invalid(&room, last_write(&room), 0), "");
        for (proof, why) in [
            ("verified", ""),
            ("unverified", "선행 작업 검토 필요"),
            ("failed", "선행 작업 검토 필요"),
        ] {
            room["nativeRun"]["proof"] = json!({"status":proof});
            assert_eq!(invalid(&room, last_write(&room), 0), why, "{proof}");
        }
        // A passed review whose tests have no result, or changed with the work,
        // lets the next session go on. The run in the history says so itself.
        room["nativeRun"]["proof"] = json!({"status":"unverified","reviewed":true});
        assert_eq!(invalid(&room, last_write(&room), 0), "");
        room["nativeRun"]["proof"] = json!({"status":"unverified","reviewed":false});
        room["nativeRun"]["accepted"] = json!({"code":null});
        assert_eq!(invalid(&room, last_write(&room), 0), "");
        let mut earlier = json!({"history":[{"id":"work","status":"done","mode":"work","write":true,
            "outcome":{"state":"unverified","reviewed":true}}]});
        assert_eq!(invalid(&earlier, last_write(&earlier), 0), "");
        for told in [
            json!({"state":"unverified"}),
            json!({"state":"needs_fix","reviewed":false}),
        ] {
            earlier["history"][0]["outcome"] = told;
            let why = invalid(&earlier, last_write(&earlier), 0);
            assert_eq!(why, "선행 작업 검토 필요");
        }
        // The command from the settings has a rule of its own.
        earlier["history"][0]["outcome"] = json!({"state":"unverified","reviewed":true});
        earlier["verifyCommand"] = json!("npm test");
        earlier["nativeClassicVerify"] = json!("npm test");
        earlier["history"][0]["outputPolicy"] = json!(policy(&earlier));
        assert_eq!(
            invalid(&earlier, last_write(&earlier), 0),
            "검증 명령 확인 필요"
        );
        // It does not run for documents, so nobody waits for it either.
        earlier["history"][0]["outcome"] = json!({"state":"done","documents":true});
        assert_eq!(invalid(&earlier, last_write(&earlier), 0), "");
        room["verifyCommand"] = json!("npm test");
        room["nativeClassicVerify"] = json!("npm test");
        room["nativeRun"]["proof"] = Value::Null;
        room["nativeRun"]["accepted"] = Value::Null;
        room["nativeRun"]["outputPolicy"] = json!(policy(&room));
        room["nativeRun"]["recordsEdits"] = json!(true);
        for (path, why) in [("README.md", ""), ("cart.js", "검증 명령 확인 필요")] {
            room["nativeRun"]["steps"] = json!([{"role":"work","write":true,"status":"done",
                "editedFiles":[{"path":path,"status":"M"}]}]);
            assert_eq!(invalid(&room, last_write(&room), 0), why, "{path}");
        }
    }

    #[test]
    fn heal_ci_only_a_pass_for_the_exact_archived_target_supersedes_a_pending_check() {
        let target = json!({"repo":"fixture/project","branch":"feature/a","head":"a".repeat(40)});
        let check = |id: &str, status: &str, ci: &Value| {
            json!({"id":id,"classic":true,"mode":"heal-ci","write":false,"status":"done",
                "ciStatus":status,"ciTarget":workflow::ci_target(ci).unwrap(),"ci":ci})
        };
        let mut room = json!({
            "history":[{"id":"work","status":"done","mode":"work","write":true}],
            "nativeRun":check("pending","pending",&target)
        });
        workflow::archive(&mut room).unwrap();
        assert!(room["history"][1]["ci"].is_null());
        for (field, other) in [
            ("repo", json!("fixture/other")),
            ("branch", json!("feature/b")),
            ("head", json!("b".repeat(40))),
        ] {
            let mut different = target.clone();
            different[field] = other;
            room["nativeRun"] = check(field, "passing", &different);
            assert_eq!(last_write(&room)["id"], "pending", "{field}");
            assert!(!invalid(&room, last_write(&room), 0).is_empty());
            workflow::archive(&mut room).unwrap();
            different[field] = Value::Null;
            assert!(workflow::ci_target(&different).is_err());
        }
        room["nativeRun"] = check("matched", "passing", &target);
        assert_eq!(last_write(&room)["id"], "work");
        assert_eq!(invalid(&room, last_write(&room), 0), "");
        room["history"][1]["ciTarget"] = Value::Null;
        assert_eq!(last_write(&room)["id"], "pending");
    }

    #[test]
    fn heal_ci_repair_needs_configured_verification_or_checked_output() {
        let mut r = json!({"workspace":"/project","nativeRun":{
            "id":"repair","status":"done","mode":"heal-ci","write":true,"ciStatus":"failed"
        }});
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["verifyCommand"] = json!("npm test");
        r["nativeClassicVerify"] = json!("npm test");
        r["nativeRun"]["verification"] =
            json!({"command":"npm run lint","ok":true,"runId":"repair","exitCode":0});
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["nativeRun"]["verification"]["command"] = json!("npm test");
        assert_eq!(invalid(&r, last_write(&r), 0), "");
        r["verifyCommand"] = json!("");
        r["outputFiles"] = json!(["report.txt"]);
        r["nativeRun"]["quality"] = json!({"ok":true,"files":[]});
        assert!(!invalid(&r, last_write(&r), 0).is_empty());
        r["nativeRun"]["quality"]["files"] = json!([{"path":"report.txt","sha256":"a".repeat(64)}]);
        assert_eq!(invalid(&r, last_write(&r), 0), "");
    }
}
