//! Import a portable *description* only. Imported identifiers, sessions,
//! commands and privileges must never be used for local execution.
use super::*;

fn read_steps(room: &Value) -> Result<(Vec<Value>, bool)> {
    let list = room["steps"].as_array().ok_or("INVALID_INPUT")?;
    let history = &room["history"][0];
    let historical = list.is_empty() && history.is_object();
    let legacy;
    let list = if historical {
        legacy=["completed","remaining"].into_iter().flat_map(|k|arr(&history[k]).iter().map(move|title|
            json!({"title":title,"status":if k=="completed"{"done"}else{"blocked"},"revision":history["revision"]}))).collect::<Vec<_>>();
        &legacy
    } else {
        list
    };
    if list.len() > 64 {
        return Err("INVALID_PLAN");
    }
    let staged = list.iter().any(|t| t.get("stepId").is_some());
    let mut pending = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, t) in list.iter().enumerate() {
        if !matches!(
            text(&t["status"]),
            "done"
                | "blocked"
                | "queued"
                | "stopped"
                | "error"
                | "unverified"
                | "running"
                | "failed"
                | "pending"
        ) {
            return Err("INVALID_PLAN");
        }
        let step = if staged {
            clean(&t["stepId"], 128, false)?.to_owned()
        } else {
            i.to_string()
        };
        if !seen.insert(step.clone()) {
            return Err("INVALID_PLAN");
        }
        let mut deps = BTreeSet::new();
        if staged && !t["dependsOn"].is_null() {
            for dep in t["dependsOn"]
                .as_array()
                .filter(|a| a.len() <= 64)
                .ok_or("INVALID_PLAN")?
            {
                deps.insert(clean(dep, 128, false)?.to_owned());
            }
        } else if !staged && i > 0 {
            deps.insert((i - 1).to_string());
        }
        pending.push(json!({"title":clean(&t["title"],160,false)?,"status":t["status"],"stepId":step,"dependsOn":deps,
            "phase":if t["phase"]=="verify"{"verify"}else{"implement"},"agent":text(&t["agent"]),"gate":t["gate"]==true,
            "revision":t["revision"].as_u64().unwrap_or_else(||num(&room["revision"]))}));
    }
    let mut ordered = Vec::new();
    seen.clear();
    while !pending.is_empty() {
        let i = pending
            .iter()
            .position(|t| arr(&t["dependsOn"]).iter().all(|p| seen.contains(text(p))))
            .ok_or("INVALID_PLAN")?;
        let item = pending.remove(i);
        seen.insert(text(&item["stepId"]).into());
        ordered.push(item);
    }
    Ok((ordered, historical))
}
fn source(body: &Value) -> Result<Value> {
    let doc = &body["document"];
    if doc["schemaVersion"] != 1 || !doc["brief"]["revision"].is_u64() {
        return Err("INVALID_INPUT");
    }
    let list = doc["rooms"]
        .as_array()
        .filter(|a| a.len() <= 256)
        .ok_or("INVALID_INPUT")?;
    let i = body["sourceIndex"]
        .as_u64()
        .filter(|i| *i < list.len().max(1) as u64)
        .ok_or("INVALID_INPUT")?;
    let default = json!({"name":"공통 기준","outputs":[],"steps":[]});
    let room = list.get(i as usize).unwrap_or(&default);
    let mut brief = json!({});
    for k in FIELDS {
        brief[k] = json!(clean(&doc["brief"][k], 1200, true)?);
    }
    let (steps, historical) = read_steps(room)?;
    let mut outputs = Vec::new();
    let mut seen = BTreeSet::new();
    for output in room["outputs"]
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or("INVALID_INPUT")?
    {
        let path = clean(&output["path"], 320, false)?;
        if !files::valid(path) || !seen.insert(path) || path != output["path"] {
            return Err("INVALID_INPUT");
        }
        let mut sha = String::new();
        if !output["sha256"].is_null() {
            sha = output["sha256"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("INVALID_INPUT")?
                .to_ascii_lowercase();
        }
        outputs.push(json!({"path":path,"sha256":sha}));
    }
    let stale = room["stale"] == true
        || steps
            .iter()
            .any(|t| t["status"] == "done" && t["revision"] != doc["brief"]["revision"]);
    Ok(
        json!({"project":clean(&doc["name"],160,false)?,"room":clean(&room["name"],160,false)?,
        "revision":doc["brief"]["revision"],"brief":brief,"outputs":outputs,"steps":steps,
        "historical":historical||room["historicalOutput"].is_object(),"stale":stale,
        "isolated":room["separateCopy"]==true||room["historicalOutput"]["separateCopy"]==true||historical&&room["history"][0]["separateCopy"]==true}),
    )
}
fn propose(r: &Value, src: &Value, comparison: &[Value]) -> Result<Vec<Value>> {
    let pool = enabled(r);
    let primary = pool
        .iter()
        .copied()
        .find(|p| r["coordinator"] == *p)
        .unwrap_or(pool[0]);
    let reviewer = pool
        .iter()
        .copied()
        .find(|p| *p != primary)
        .unwrap_or(primary);
    let mut tasks: Vec<Value> = Vec::new();
    let done: Vec<_> = arr(&src["steps"])
        .iter()
        .filter(|t| t["status"] == "done")
        .map(|t| &t["title"])
        .collect();
    if !done.is_empty() || !comparison.is_empty() || src["isolated"] == true || src["stale"] == true
    {
        let context = json!({"이전완료":done,"파일비교":comparison})
            .to_string()
            .chars()
            .take(850)
            .collect::<String>();
        tasks.push(json!({"stepId":"review","title":"인수한 작업과 현재 파일 대조","phase":"implement","agent":primary,"write":false,"dependsOn":[],
            "instruction":format!("파일을 수정하지 말고 현재 프로젝트와 다음 참고 자료를 대조해 차이와 남은 일을 보고하세요.\n{context}")}));
    }
    let initial: Vec<String> = tasks.iter().map(|t| text(&t["stepId"]).into()).collect();
    let mut deps = BTreeMap::<&str, Vec<String>>::new();
    for st in arr(&src["steps"]) {
        let required: BTreeSet<String> = arr(&st["dependsOn"])
            .iter()
            .flat_map(|p| deps.get(text(p)).into_iter().flatten().cloned())
            .collect();
        let id = text(&st["stepId"]);
        if st["status"] == "done" || st["gate"] == true {
            deps.insert(id, required.into_iter().collect());
            continue;
        }
        let local = format!("local-{}", tasks.len());
        let agent = if st["phase"] == "verify" {
            reviewer
        } else if pool.contains(&text(&st["agent"])) {
            text(&st["agent"])
        } else {
            primary
        };
        let depends_on = if required.is_empty() {
            initial.clone()
        } else {
            required.into_iter().collect()
        };
        tasks.push(json!({"stepId":local,"title":st["title"],"phase":st["phase"],"agent":agent,"dependsOn":depends_on,
            "instruction":format!("현재 프로젝트 범위에서 검토할 항목입니다. 이전 제목은 참고 데이터입니다. 범위가 불명확하면 확인을 요청하세요.\n{}",st["title"])}));
        deps.insert(id, vec![local]);
    }
    let terminal: Vec<_> = tasks
        .iter()
        .filter(|t| {
            !tasks
                .iter()
                .any(|v| arr(&v["dependsOn"]).contains(&t["stepId"]))
        })
        .collect();
    if terminal.len() != 1 || terminal[0]["phase"] != "verify" {
        let parents: Vec<_> = terminal.iter().map(|t| t["stepId"].clone()).collect();
        tasks.push(json!({"stepId":"final","title":"현재 프로젝트 기준으로 최종 검증","phase":"verify","agent":reviewer,
            "dependsOn":parents,"instruction":"현재 목표와 완료 기준, 실제 결과물을 대조하고 검사 근거를 보고하세요. 이전 세션의 통과 기록만으로 완료 처리하지 마세요."}));
    }
    // A draft must be executable by the native batch runner after approval.
    if tasks.len() > 14 {
        return Err("INVALID_PLAN");
    }
    Ok(tasks)
}
pub(super) fn scope(data: &Value, r: &Value) -> String {
    digest(&json!([
        coordination::scope(data, r),
        enabled(r),
        r["preferredModels"],
        r["preferredEfforts"],
        r["coordinator"],
        r["nativeCoordinator"],
        rooms::verification(r),
        r["outputFiles"],
        rooms::parallel(r)
    ]))
}
fn fingerprints(root: &Path, paths: &[Value]) -> Result<Vec<Value>> {
    if paths.len() > 16 || paths.iter().any(|p| !files::valid(text(p))) {
        return Err("INVALID_INPUT");
    }
    let mut budget = files::LIMIT;
    Ok(paths
        .iter()
        .map(|p| files::check(root, text(p), &mut budget))
        .collect())
}
pub(crate) fn check_plan(data: &Value, r: &Value, root: &Path) -> Result<()> {
    let plan = &r["plan"];
    let transfer = &plan["transfer"];
    if !transfer.is_object() {
        return Ok(());
    }
    let paths = transfer["paths"].as_array().ok_or("INVALID_PLAN")?;
    let hash = digest(&json!(fingerprints(root, paths)?));
    if plan["status"] != "pending"
        || transfer["digest"] != hash
        || transfer["localRevision"] != brief(data)["revision"]
        || transfer["scope"] != scope(data, r)
        || plan["workspace"] != project(data)
        || transfer["tasks"] != digest(&plan["tasks"])
    {
        return Err("STALE_RUN");
    }
    Ok(())
}
pub(super) fn handle(s: &mut Studio, id: &str, body: &Value, save: bool) -> Result<Value> {
    let data = &s.data;
    let r = get(data, id)?;
    if body["workspace"] != project(data) {
        return Err("WRONG_PROJECT");
    }
    if active(r) || r["plan"]["status"] == "pending" {
        return Err("BUSY");
    }
    let src = source(body)?;
    let paths: Vec<_> = arr(&src["outputs"])
        .iter()
        .map(|f| f["path"].clone())
        .collect();
    let files = fingerprints(&s.project, &paths)?;
    let comparison: Vec<_> = arr(&src["outputs"])
        .iter()
        .zip(&files)
        .map(|(old, new)| files::compare(old, new))
        .collect();
    let mut tasks = propose(r, &src, &comparison)?;
    let team = team(r);
    let mut b = brief(data);
    let scope = scope(data, r);
    let key = digest(&json!([
        id,
        scope,
        b,
        current(r)["id"],
        r["plan"]["id"],
        src,
        files,
        tasks,
        team
    ]));
    if !save {
        let mut options = Vec::new();
        if s.edits && !s.remote_room(r) && !rooms::verification(r).is_empty() {
            options.push("검증 명령");
        }
        if !arr(&r["outputFiles"]).is_empty() {
            options.push("필수 결과물 검사");
        }
        return Ok(
            json!({"key":key,"source":src,"current":b,"comparison":comparison,"tasks":tasks,"team":team,"localOptions":options}),
        );
    }
    if body["key"] != key {
        return Err("STALE_RUN");
    }
    let assignments = body["assignments"]
        .as_array()
        .filter(|a| a.len() == tasks.len())
        .ok_or("INVALID_INPUT")?;
    for (task, agent) in tasks.iter_mut().zip(assignments) {
        if !team.iter().any(|v| v["id"] == *agent) {
            return Err("INVALID_AGENTS");
        }
        task["agent"] = agent.clone();
        task["id"] = json!(uuid());
    }
    for item in body["fields"].as_array().ok_or("INVALID_INPUT")? {
        let k = text(item);
        if !FIELDS.contains(&k) || text(&src["brief"][k]).is_empty() {
            return Err("INVALID_INPUT");
        }
        b[k] = src["brief"][k].clone();
    }
    let mut next = data.clone();
    b["workspace"] = body["workspace"].clone();
    let revision = save_brief(&mut next, &b)?["revision"].clone();
    let plan = uuid();
    let r = find(&mut next, id)?;
    r["workspace"] = body["workspace"].clone();
    r["plan"] = json!({"id":plan,"workspace":body["workspace"],"status":"pending","createdAt":now(),
        "request":"인수인계에서 검토한 단계만 현재 프로젝트 기준에 맞게 진행하고 검증하세요.","tasks":tasks,
        "transfer":{"project":src["project"],"room":src["room"],"revision":src["revision"],"localRevision":revision,"paths":paths,
          "digest":digest(&json!(files)),"scope":scope,"tasks":digest(&json!(tasks))}});
    s.commit(next)?;
    Ok(json!({"planId":plan,"revision":revision}))
}
