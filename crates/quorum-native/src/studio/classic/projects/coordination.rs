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
    run["write"] == true || matches!(text(&run["mode"]), "work" | "team" | "ship" | "heal-ci")
}
fn last_write(r: &Value) -> &Value {
    let run = current(r);
    if writing(run) {
        return run;
    }
    arr(&r["history"])
        .iter()
        .rev()
        .find(|x| writing(x))
        .unwrap_or(&Value::Null)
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
    if run["worktree"].is_string() || run["merge"]["retained"] == true {
        return "별도 사본 확인 필요";
    }
    if num(&run["projectRevision"]) != rev {
        return "이전 프로젝트 기준";
    }
    for t in selected_steps(r, run) {
        if t["pendingIntegration"] == true || t["worktree"].is_string() {
            return "작업 사본 반영 필요";
        }
        if t["status"] != "done" && t["recoveredByHandoff"] != true {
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
    if run["verification"]["ok"] == false
        || (!command.is_empty()
            && (run["verification"]["ok"] != true || run["verification"]["command"] != command))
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
