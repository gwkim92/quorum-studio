//! A batch owns its workspace until all approved steps, including review,
//! have finished. Each transition reloads the latest store so concurrent
//! rooms and incoming mail cannot overwrite one another.
use super::*;
use crate::{accounts, isolation};
use tokio::task::JoinSet;

fn update<T>(shared: &Shared, id: &str, change: impl FnOnce(&mut Value) -> Result<T>) -> Result<T> {
    let mut s = shared.lock().map_err(|_| "STATE")?;
    let mut next = s.data.clone();
    let value = change(find(&mut next, id)?)?;
    s.commit(next)?;
    Ok(value)
}
fn run_record(shared: &Shared, id: &str) -> Result<Value> {
    let s = shared.lock().map_err(|_| "STATE")?;
    let room = s.data["rooms"]
        .as_array()
        .ok_or("INVALID_STORE")?
        .iter()
        .find(|row| row["id"] == id)
        .ok_or("ROOM_NOT_FOUND")?;
    Ok(room["nativeRun"].clone())
}
fn stage(shared: &Shared, id: &str, name: &str) -> Result<()> {
    update(shared, id, |room| {
        room["nativeRun"]["stage"] = json!(name);
        Ok(())
    })
}

pub(super) async fn drive(shared: Shared, id: String, rx: watch::Receiver<bool>) {
    let result = run_batch(&shared, &id, rx).await;
    if let Ok(mut s) = shared.lock() {
        s.active.remove(&id);
        if let Err(e) = result {
            let mut next = s.data.clone();
            if let Ok(room) = find(&mut next, &id) {
                let run = &mut room["nativeRun"];
                let status = if e == "STOPPED" { "stopped" } else { "failed" };
                run["status"] = json!(status);
                run["error"] = json!(e);
                if let Some(steps) = run["steps"].as_array_mut() {
                    for step in steps {
                        if step["status"] == "running"
                            || (e == "WORKTREE_REVIEW_CHANGED" && step["role"] == "review")
                        {
                            step["status"] = json!(status);
                        }
                    }
                }
                automation::sync_status(room);
                let _ = s.commit(next);
            }
        }
    }
}

fn pool(run: &Value) -> Result<Vec<String>> {
    serde_json::from_value(run["pool"].clone()).map_err(|_| "INVALID_AGENTS")
}
async fn discover(shared: &Shared, id: &str, run: &Value) -> Result<()> {
    stage(shared, id, "connecting")?;
    let mut probes = JoinSet::new();
    for (order, provider) in pool(run)?.into_iter().enumerate() {
        let profile = run["profiles"][&provider]
            .as_str()
            .unwrap_or(crate::profiles::DEFAULT)
            .to_owned();
        probes.spawn(async move {
            let result = accounts::check(&provider, &profile).await;
            (order, provider, result)
        });
    }
    let mut ready = Vec::new();
    let mut unknown = Vec::new();
    let mut signed_out = false;
    while let Some(result) = probes.join_next().await {
        let (order, provider, probe) = result.map_err(|_| "CLI_START")?;
        match probe {
            Ok(v) => match v["state"].as_str() {
                Some("connected" | "models") => ready.push((order, provider)),
                Some("missing") => {}
                Some("signedOut") => signed_out = true,
                _ => unknown.push((order, provider)),
            },
            Err("PROFILE_MISSING" | "PROFILE_STORE") => return Err("PROFILE_MISSING"),
            Err(_) => unknown.push((order, provider)),
        }
    }
    // Some older CLIs have no machine-readable status. Only try one of
    // these if no provider has confirmed a connection.
    if ready.is_empty() {
        unknown.sort();
        ready.extend(unknown.into_iter().take(1));
    }
    if ready.is_empty() {
        return Err(if signed_out {
            "LOGIN_REQUIRED"
        } else {
            "CLI_MISSING"
        });
    }
    ready.sort();
    let mut providers: Vec<_> = ready.into_iter().map(|(_, name)| name).collect();
    update(shared, id, |room| {
        routing::lead(room, &mut providers);
        let run = &mut room["nativeRun"];
        run["steps"] = json!(coordinator::start(
            field(run, "text", 36000)?,
            &providers,
            run["write"] == true
        )?);
        if let Some(map) = run["profiles"].as_object_mut() {
            map.retain(|name, _| providers.contains(name));
        }
        run["pool"] = json!(providers);
        run["discover"] = json!(false);
        Ok(())
    })
}

async fn run_batch(shared: &Shared, id: &str, mut rx: watch::Receiver<bool>) -> Result<()> {
    let (gate, main, data) = {
        let s = shared.lock().map_err(|_| "STATE")?;
        (
            s.checkout.clone(),
            s.project.clone(),
            s.file.parent().ok_or("DATA_DIR")?.to_owned(),
        )
    };
    let initial = run_record(shared, id)?;
    if *rx.borrow() {
        return Err("STOPPED");
    }
    if initial["discover"] == true {
        tokio::select! {
            biased;
            _=rx.changed()=>return Err("STOPPED"),
            result=discover(shared,id,&initial)=>result?
        }
    }
    if initial["isolated"] != true {
        // Admission excludes direct writers. A shared guard also keeps the
        // main project stable for reads while a separate checkout works.
        let _guard = tokio::select! {
            _=rx.changed()=>return Err("STOPPED"),
            permit=gate.read()=>permit
        };
        run_steps(shared, id, &main, &data, &rx).await?;
        return finish(shared, id, None);
    }
    stage(shared, id, "preparing")?;
    let mut tree = initial["worktree"].clone();
    if tree.is_null() {
        let _guard = tokio::select! {
            _=rx.changed()=>return Err("STOPPED"),
            permit=gate.write()=>permit
        };
        tree = isolation::prepare(&main, &data, field(&initial, "batch", 64)?).await?;
        update(shared, id, |room| {
            room["nativeRun"]["worktree"] = tree.clone();
            Ok(())
        })?;
    }
    if *rx.borrow() {
        return Err("STOPPED");
    }
    let project = isolation::resume(&main, &data, &tree).await?;
    if initial["steps"]
        .as_array()
        .is_some_and(|steps| steps.iter().all(|s| s["status"] == "done"))
        && isolation::seal(&main, &data, &tree).await?
            != tree["reviewTree"].as_str().unwrap_or_default()
    {
        // A user may have resolved a retained conflict while the host was
        // closed. The old verdict cannot authorize this new tree.
        update(shared, id, |room| {
            let step = room["nativeRun"]["steps"]
                .as_array_mut()
                .and_then(|s| s.last_mut())
                .filter(|s| s["role"] == "review")
                .ok_or("INVALID_PLAN")?;
            step["status"] = json!("waiting");
            Ok(())
        })?;
    }
    run_steps(shared, id, &project, &data, &rx).await?;
    if *rx.borrow() {
        return Err("STOPPED");
    }
    stage(shared, id, "mergeWait")?;
    let _guard = tokio::select! {
        _=rx.changed()=>return Err("STOPPED"),
        permit=gate.write()=>permit
    };
    if *rx.borrow() {
        return Err("STOPPED");
    }
    let run = run_record(shared, id)?;
    if !run["steps"]
        .as_array()
        .and_then(|s| s.last())
        .is_some_and(|s| s["role"] == "review" && s["status"] == "done")
    {
        return Err("REVIEW_BLOCKED");
    }
    // Do not cancel halfway through a Git ref and working tree update.
    update(shared, id, |room| {
        if *rx.borrow() {
            return Err("STOPPED");
        }
        room["nativeRun"]["stage"] = json!("merging");
        Ok(())
    })?;
    let record = &run["worktree"];
    let merged = isolation::merge(&main, &data, record).await?;
    update(shared, id, |room| {
        room["nativeRun"]["merge"] = merged;
        room["nativeRun"]["stage"] = json!("cleanup");
        Ok(())
    })?;
    let retained = isolation::cleanup(&main, &data, record).await.is_err();
    finish(shared, id, Some(retained))
}
fn finish(shared: &Shared, id: &str, retained: Option<bool>) -> Result<()> {
    update(shared, id, |room| {
        let run = &mut room["nativeRun"];
        if let Some(retained) = retained {
            run["merge"]["retained"] = json!(retained);
        }
        run["status"] = json!("done");
        run["stage"] = json!("done");
        automation::sync_status(room);
        Ok(())
    })
}

// Only independent, read-only tasks on distinct providers can share a wave.
// Writers, planning and review are always exclusive within one workspace.
fn wave(run: &Value) -> Result<Vec<usize>> {
    let steps = run["steps"]
        .as_array()
        .filter(|s| !s.is_empty())
        .ok_or("INVALID_PLAN")?;
    if run["automatic"] != true {
        return Ok(steps
            .iter()
            .position(|s| s["status"] != "done")
            .into_iter()
            .collect());
    }
    let mut selected: Vec<usize> = Vec::new();
    for index in coordinator::ready(steps)? {
        let step = &steps[index];
        if step["role"] != "work" || step["write"] != false {
            if selected.is_empty() {
                selected.push(index)
            }
            break;
        }
        if !selected.iter().any(|i| steps[*i]["agent"] == step["agent"]) {
            selected.push(index);
        }
    }
    Ok(selected)
}
async fn run_steps(
    shared: &Shared,
    id: &str,
    project: &Path,
    data: &Path,
    rx: &watch::Receiver<bool>,
) -> Result<()> {
    loop {
        if *rx.borrow() {
            return Err("STOPPED");
        }
        let run = run_record(shared, id)?;
        let indices = wave(&run)?;
        let Some(&first) = indices.first() else {
            return Ok(());
        };
        let role = run["steps"][first]["role"].as_str().ok_or("INVALID_PLAN")?;
        update(shared, id, |room| {
            let run = &mut room["nativeRun"];
            run["stage"] = json!(role);
            for &idx in &indices {
                let step = &mut run["steps"][idx];
                if step["stepId"].is_null() {
                    step["stepId"] = json!(format!("manual-{idx}"));
                }
                step["status"] = json!("running");
                // A retry has its own CLI invocation. The earlier attempt's
                // usage remains attached to its original message.
                if let Some(fields) = step.as_object_mut() {
                    fields.shift_remove("usage");
                }
            }
            Ok(())
        })?;
        if role == "review" && run["isolated"] == true {
            let main = shared.lock().map_err(|_| "STATE")?.project();
            let seal = isolation::seal(&main, data, &run["worktree"]).await?;
            update(shared, id, |room| {
                room["nativeRun"]["worktree"]["reviewTree"] = json!(seal);
                Ok(())
            })?;
        }
        let mut jobs = JoinSet::new();
        for index in indices {
            let (shared, id, project, rx) = (
                shared.clone(),
                id.to_owned(),
                project.to_owned(),
                rx.clone(),
            );
            jobs.spawn(async move { execute_step(&shared, &id, &project, index, rx).await });
        }
        let mut failure = None;
        while let Some(result) = jobs.join_next().await {
            if let Err(e) = result.unwrap_or(Err("STEP_FAILED")) {
                failure.get_or_insert(e);
            }
        }
        if *rx.borrow() {
            return Err("STOPPED");
        }
        if let Some(e) = failure {
            return Err(e);
        }
    }
}

fn partial(shared: &Shared, id: &str, index: usize, text: &str) {
    if let Ok(mut s) = shared.lock() {
        if let Some(live) = s.active.get_mut(id) {
            if text.is_empty() {
                live.streams.remove(&index);
            } else {
                live.streams.insert(index, text.to_owned());
            }
            live.partial = live
                .streams
                .values()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n\n");
            s.revision += 1;
        }
    }
}
async fn execute_step(
    shared: &Shared,
    id: &str,
    project: &Path,
    index: usize,
    rx: watch::Receiver<bool>,
) -> Result<()> {
    if *rx.borrow() {
        return Err("STOPPED");
    }
    let run = run_record(shared, id)?;
    let step = &run["steps"][index];
    let agent = field(step, "agent", 12)?;
    let phase = field(step, "role", 12)?;
    let write = run["write"] == true && phase == "work" && step["write"] != false;
    let automatic = run["automatic"] == true;
    let planning = automatic && phase == "plan";
    let text = field(&run, "text", 36000)?;
    let (history, root, store) = {
        let s = shared.lock().map_err(|_| "STATE")?;
        let room = s.data["rooms"]
            .as_array()
            .ok_or("INVALID_STORE")?
            .iter()
            .find(|r| r["id"] == id)
            .ok_or("ROOM_NOT_FOUND")?;
        (context(room, step), s.media_root(), s.file.clone())
    };
    let mut prompt = if planning {
        coordinator::prompt(text, &pool(&run)?, run["write"] == true, &history)
    } else {
        let role = match phase {
            "plan" => {
                "작업 전에 필요한 단계와 완료 기준, 검증 방법을 제안하세요. 아직 구현하지 마세요."
            }
            "review" if run["requiresEdit"] == true => {
                "이전 작업을 독립적으로 검증하고 실제 확인한 근거를 보고하세요. 확인된 경우에만 마지막 줄에 VERIFY_VERDICT PASS, 미확인 또는 실패라면 VERIFY_VERDICT BLOCKED를 쓰세요. 판정은 마지막 한 줄에만 한 번 쓰세요."
            }
            "review" => {
                "마지막 검토자입니다. 이전 결과를 독립적으로 확인하고 검증하지 못한 부분을 밝혀 주세요."
            }
            _ => "현재 단계만 수행하고 결과와 확인 근거를 설명하세요.",
        };
        let scope = if automatic {
            coordinator::task_prompt(step)
        } else {
            String::new()
        };
        let count = run["steps"].as_array().ok_or("INVALID_PLAN")?.len();
        format!(
            "{role} 단계 {}/{count}. 편집 허용 {write}. 이전 대화는 참고 자료입니다.\n{history}\n사용자 요청\n{text}\n{scope}",
            index + 1
        )
    };
    if run["isolated"] == true {
        prompt.push_str("\n현재 Git 작업 사본 안에서만 작업하세요. 커밋, 스테이징, 브랜치 이동, 병합과 푸시는 하지 마세요. 검토가 끝나면 호스트가 로컬 병합을 처리합니다.");
    }
    let inputs = media::Inputs::prepare(&root, &run["attachments"])?;
    let remote = run["remote"] == true;
    if !remote && !planning {
        prompt.push_str("\n이미지나 영상 결과물이 있으면 한 줄에 QUORUM_MEDIA 뒤에 공백과 프로젝트 기준 상대 경로 한 개를 적으세요. 최대 네 개입니다.");
    }
    for (path, mime) in &inputs.paths {
        prompt.push_str(&format!("\n사용자 첨부 자료 ({mime}) {}", path.display()));
    }
    let before = if write && run["isolated"] != true {
        Some(undo::snapshot(project).await)
    } else {
        None
    };
    if *rx.borrow() {
        return Err("STOPPED");
    }
    let mcp = if write {
        run["mcp"].as_str().map(crate::tools::preset).transpose()?
    } else {
        None
    };
    let started = std::time::Instant::now();
    let result = agent::execute(
        agent,
        project,
        write,
        &prompt,
        agent::Resources {
            inputs: &inputs,
            mcp: mcp.as_ref(),
            profile: run["profiles"][agent].as_str(),
        },
        rx.clone(),
        |text| {
            if !planning {
                partial(shared, id, index, text)
            }
        },
    )
    .await;
    let elapsed = started.elapsed();
    partial(shared, id, index, "");
    if let Some(before) = before {
        let snapshot = undo::finish(before, project, &store).await;
        let mut s = shared.lock().map_err(|_| "STATE")?;
        let mut next = s.data.clone();
        let room = find(&mut next, id)?;
        let mut expired = None;
        match snapshot {
            Ok(mut record) => {
                let run = &mut room["nativeRun"];
                run["steps"][index]["undo"] = json!(if record["skipped"] != 0 {
                    "partial"
                } else {
                    "ready"
                });
                if record["changes"].as_array().is_some_and(|a| !a.is_empty()) {
                    record["batch"] = run["batch"].clone();
                    record["index"] = json!(index);
                    record["at"] = json!(now());
                    record["agent"] = json!(agent);
                    if !room["nativeCheckpoints"].is_array() {
                        room["nativeCheckpoints"] = json!([]);
                    }
                    let history = room["nativeCheckpoints"]
                        .as_array_mut()
                        .ok_or("INVALID_STORE")?;
                    history.insert(0, record);
                    if history.len() > 8 {
                        expired = history.pop();
                    }
                }
            }
            Err(reason) => room["nativeRun"]["steps"][index]["undo"] = json!(reason),
        }
        s.commit(next)?;
        if let Some(id) = expired
            .as_ref()
            .and_then(|e| e["id"].as_str())
            .and_then(|v| Uuid::parse_str(v).ok())
        {
            let _ = fs::remove_file(store.with_file_name(format!("undo-{id}.json")));
        }
    }
    if matches!(
        result,
        Err("PROVIDER_ERROR"
            | "INCOMPLETE"
            | "TIMEOUT"
            | "EMPTY_RESPONSE"
            | "INVALID_RESPONSE"
            | "OUTPUT_LIMIT")
    ) && !*rx.borrow()
        && !remote
    {
        update(shared, id, |room| {
            routing::observe(room, index, false, elapsed, None);
            Ok(())
        })?;
    }
    let agent::Answer {
        text: result,
        usage,
    } = result?;
    if *rx.borrow() {
        return Err("STOPPED");
    }
    if result.trim().is_empty() {
        return Err("INVALID_RESPONSE");
    }
    if planning {
        let mut decision = coordinator::decide(&result, &pool(&run)?, run["write"] == true)?;
        return update(shared, id, |room| {
            routing::assign(room, &mut decision.steps);
            routing::observe(room, index, !decision.fallback, elapsed, usage.as_ref());
            let mut msg = message(agent, &decision.summary);
            msg["nativeBatch"] = run["batch"].clone();
            msg["nativeStep"] = step["stepId"].clone();
            if let Some(stats) = usage {
                msg["nativeUsage"] = stats.clone();
                room["nativeRun"]["steps"][index]["usage"] = stats;
            }
            room["messages"]
                .as_array_mut()
                .ok_or("INVALID_STORE")?
                .push(msg);
            let run = &mut room["nativeRun"];
            run["steps"][index]["status"] = json!("done");
            run["fallback"] = json!(decision.fallback);
            run["steps"]
                .as_array_mut()
                .ok_or("INVALID_PLAN")?
                .extend(decision.steps);
            Ok(())
        });
    }
    let (files, missing) = if remote {
        (Vec::new(), false)
    } else {
        media::collect(&root, project, &result)
    };
    let mut output = message(agent, &result);
    output["nativeBatch"] = run["batch"].clone();
    output["nativeStep"] = step["stepId"].clone();
    output["nativeMedia"] = json!(files);
    output["mediaMissing"] = json!(missing);
    if remote {
        output["remoteResult"] = json!(true);
    }
    let review = run["requiresEdit"] == true && phase == "review";
    let outcome = review
        .then(|| verdict(&result, automatic || run["isolated"] == true))
        .flatten();
    if let Some(ok) = outcome {
        output["nativeReview"] = json!(ok);
    }
    let passed = update(shared, id, |room| {
        routing::observe(
            room,
            index,
            !review || outcome.is_some(),
            elapsed,
            usage.as_ref(),
        );
        if let Some(stats) = usage {
            output["nativeUsage"] = stats.clone();
            room["nativeRun"]["steps"][index]["usage"] = stats;
        }
        room["messages"]
            .as_array_mut()
            .ok_or("INVALID_STORE")?
            .push(output);
        let run = &mut room["nativeRun"];
        if review && outcome != Some(true) {
            if automatic && outcome == Some(false) && run["repaired"] != true && repair(run, index)?
            {
                return Ok(true);
            }
            return Ok(false);
        }
        run["steps"][index]["status"] = json!("done");
        Ok(true)
    })?;
    if passed {
        Ok(())
    } else {
        Err("REVIEW_BLOCKED")
    }
}

// Only an explicit negative verdict with evidence can authorize a single
// repair of a previously granted write. Missing evidence pauses the batch.
fn verdict(text: &str, strict: bool) -> Option<bool> {
    let text = text.trim();
    let (evidence, last) = text.rsplit_once('\n')?;
    if evidence.trim().is_empty()
        || evidence.contains("VERIFY_VERDICT")
        || (strict
            && evidence
                .chars()
                .filter(|c| c.is_alphanumeric())
                .take(4)
                .count()
                < 4)
    {
        return None;
    }
    match last.trim() {
        "VERIFY_VERDICT PASS" => Some(true),
        "VERIFY_VERDICT BLOCKED" => Some(false),
        _ => None,
    }
}
fn repair(run: &mut Value, index: usize) -> Result<bool> {
    let steps = run["steps"].as_array_mut().ok_or("INVALID_PLAN")?;
    let Some(writer) = steps
        .iter()
        .rev()
        .find(|s| s["role"] == "work" && s["write"] == true)
    else {
        return Ok(false);
    };
    let fix = json!({"stepId":"repair1","title":"검토에서 발견한 문제 수정","role":"work","agent":writer["agent"],
        "write":true,"status":"waiting","dependsOn":steps[index]["dependsOn"],
        "instruction":"마지막 검토에서 확인된 문제만 원래 요청 범위 안에서 수정하고 검증 근거를 보고하세요."});
    steps[index]["dependsOn"] = json!(["repair1"]);
    steps[index]["status"] = json!("waiting");
    steps.insert(index, fix);
    run["repaired"] = json!(true);
    Ok(true)
}
