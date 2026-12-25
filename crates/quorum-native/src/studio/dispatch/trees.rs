//! A wave owns a set of detached children until all of its writers have
//! succeeded. A failed or stopped wave is resumed in those same checkouts.
use super::*;

// Once per authorized checkout, including existing detached copies on retry.
// Parallel writers have separate npm directories, never links to the source.
#[derive(Default)]
pub(super) struct Checkouts(HashMap<PathBuf, Result<Option<isolation::dependencies::Lease>>>);

impl Checkouts {
    pub(super) async fn ensure(
        &mut self,
        shared: &Shared,
        id: &str,
        index: usize,
        path: &Path,
        rx: &watch::Receiver<bool>,
    ) -> Result<()> {
        if !path.join("package-lock.json").is_file() {
            return Ok(());
        }
        // Only run on a registered isolated tree with the same live grant
        // required to run a project check. Never trust a saved path alone.
        {
            let s = shared.lock().map_err(|_| "STATE")?;
            if path == s.project || classic::devtools::agent_grant(&s, id, index, path).is_err() {
                return Ok(());
            }
        }
        let first = !self.0.contains_key(path);
        if first {
            let result = isolation::dependencies::prepare(path, rx).await;
            if matches!(result, Err("STOPPED")) {
                return Err("STOPPED");
            }
            self.0.insert(path.to_owned(), result);
        }
        if let Some(Err(reason)) = self.0.get(path) {
            update(shared, id, |room| {
                let run = &mut room["nativeRun"];
                run["steps"][index]["dependencyNotice"] = json!(reason);
                if first {
                    let detail = match *reason {
                        "WORKTREE_CHANGED" => "잠금 파일이나 패키지 구성이 변경됐습니다.",
                        "WORKTREE_UNSAFE" => "패키지 경로 또는 잠금 파일을 확인할 수 없습니다.",
                        _ => "로컬 npm과 패키지 캐시를 확인해 주세요.",
                    };
                    let mut row = message(
                        "system",
                        &format!(
                            "작업 사본에서 npm 패키지를 준비하지 못했습니다. {detail} 가능한 검사는 계속합니다."
                        ),
                    );
                    row["runId"] = run["id"].clone();
                    room["messages"]
                        .as_array_mut()
                        .ok_or("INVALID_STORE")?
                        .push(row);
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(super) async fn release(self) {
        for lease in self.0.into_values().flatten().flatten() {
            lease.release().await;
        }
    }
}

pub(super) fn pending(step: &Value) -> bool {
    isolation::separate(&step["parallelTree"])
}

/// A part whose changes did not fit to those of another one.
fn repeated(step: &Value) -> bool {
    step["parallelTree"]["overlaps"].is_array()
}

pub(super) fn writers(run: &Value, ready: &[usize]) -> Option<Vec<usize>> {
    if run["classic"] != true
        || run["parallelWorktrees"] != true
        || run["isolated"] != true
        || run["write"] != true
        || run["computerUse"] == true
        || run["mcp"].is_string()
        || run["selectedWorktree"].is_string()
        || run["remote"] == true
    {
        return None;
    }
    let steps = run["steps"].as_array()?;
    let retry = steps.iter().any(pending);
    let writer = |index: usize| steps[index]["role"] == "work" && steps[index]["write"] == true;
    // It goes on in the copy of the run itself, with nobody beside it.
    let alone = |index: &&usize| writer(**index) && repeated(&steps[**index]);
    if let Some(&index) = ready.iter().find(alone) {
        return Some(vec![index]);
    }
    if !retry && !writer(*ready.first()?) {
        return None;
    }
    let mut selected = Vec::<usize>::new();
    for &index in ready {
        if writer(index)
            && (!retry || pending(&steps[index]))
            && !selected
                .iter()
                .any(|i| steps[*i]["agent"] == steps[index]["agent"])
        {
            selected.push(index);
        }
    }
    (!selected.is_empty()).then_some(selected)
}

pub(super) async fn allocate(
    shared: &Shared,
    id: &str,
    run: &Value,
    data: &Path,
    indices: &[usize],
) -> Result<HashMap<usize, PathBuf>> {
    let mut paths = HashMap::new();
    if run["isolated"] != true
        || run["parallelWorktrees"] != true
        || indices.is_empty()
        || run["steps"][indices[0]]["write"] != true
        || (indices.len() == 1 && !pending(&run["steps"][indices[0]]))
    {
        return Ok(paths);
    }
    let project = shared.lock().map_err(|_| "STATE")?.project();
    for &index in indices {
        let mut record = run["steps"][index]["parallelTree"].clone();
        if record.is_null() {
            record = isolation::fork(&project, data, &run["worktree"]).await?;
            update(shared, id, |room| {
                room["nativeRun"]["steps"][index]["parallelTree"] = record.clone();
                workflow::sync(room)
            })?;
        }
        if record["parent"] != run["batch"] {
            return Err("WORKTREE_GRANT");
        }
        paths.insert(index, isolation::resume(&project, data, &record).await?);
    }
    Ok(paths)
}

/// Join the parts of a wave once all of them are done. A part that does not
/// fit to the others waits for another turn on top of them.
pub(super) async fn flush(shared: &Shared, id: &str, data: &Path, run: &Value) -> Result<bool> {
    let mut indices = vec![];
    let mut records = vec![];
    for (index, step) in run["steps"]
        .as_array()
        .ok_or("INVALID_PLAN")?
        .iter()
        .enumerate()
        .filter(|(_, s)| pending(s))
    {
        if step["status"] != "done" {
            return Ok(false);
        }
        indices.push(index);
        records.push(step["parallelTree"].clone());
    }
    if indices.is_empty() {
        return Ok(false);
    }
    let project = shared.lock().map_err(|_| "STATE")?.project();
    isolation::combine(&project, data, &run["worktree"], &mut records).await?;
    update(shared, id, |room| {
        for (index, mut record) in indices.into_iter().zip(records) {
            if let Some(stayed) = record["stayed"].as_array().cloned() {
                copies::beyond::Names::from(stayed).keep(&mut record, "stayed");
            }
            let step = &mut room["nativeRun"]["steps"][index];
            step["parallelTree"] = record;
            if repeated(step) {
                copies::repeat(room, index)?;
            }
        }
        workflow::sync(room)
    })?;
    Ok(true)
}

/// Remove the folders of a published result. Returns whether its own copy has
/// to stay.
pub(super) async fn cleanup(
    shared: &Shared,
    id: &str,
    project: &Path,
    data: &Path,
    run: &Value,
) -> Result<bool> {
    for (index, step) in run["steps"]
        .as_array()
        .ok_or("INVALID_PLAN")?
        .iter()
        .enumerate()
    {
        let record = &step["parallelTree"];
        if record.is_object() && !pending(step) && record["removed"] != true {
            let (key, value) = match isolation::clean_fork(project, data, record).await {
                Ok(()) => ("removed", true),
                Err(reason) => (kept::UNIQUE, reason == "WORKTREE_UNIQUE"),
            };
            update(shared, id, |room| {
                room["nativeRun"]["steps"][index]["parallelTree"][key] = json!(value);
                workflow::sync(room)
            })?;
        }
    }
    let Err(reason) = isolation::cleanup(project, data, &run["worktree"]).await else {
        return Ok(false);
    };
    update(shared, id, |room| {
        room["nativeRun"]["worktree"][kept::UNIQUE] = json!(reason == "WORKTREE_UNIQUE");
        Ok(())
    })?;
    Ok(true)
}

// A removal can reach disk just before its status update. Only acknowledge
// absence at the exact native path; never follow a saved path or remove a
// checkout on startup. Existing, inaccessible and ambiguous copies stay held.
pub(super) fn reconcile(run: &mut Value, data: &Path) -> bool {
    let root = data.join("worktrees");
    let batch = run["batch"].clone();
    if !batch.is_string()
        || run["worktree"]["id"] != batch
        || !root.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return true;
    }
    let missing = |tree: &Value| {
        let Some(id) = tree["id"].as_str() else {
            return false;
        };
        if Uuid::parse_str(id).map(|v| v.to_string()).as_deref() != Ok(id) {
            return false;
        }
        let path = root.join(id);
        tree["path"].as_str() == path.to_str()
            && matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    };
    for step in run["steps"].as_array_mut().into_iter().flatten() {
        let tree = &step["parallelTree"];
        if !pending(step) && tree["parent"] == batch && tree["removed"] != true && missing(tree) {
            step["parallelTree"]["removed"] = json!(true);
        }
    }
    !missing(&run["worktree"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_reads_can_span_ready_writers_without_sharing_a_checkout_with_them() {
        let mut run = json!({"classic":true,"automatic":true,"write":true,"steps":[
          {"stepId":"inspect","role":"work","write":false,"agent":"claude","status":"waiting","dependsOn":[]},
          {"stepId":"edit","role":"work","write":true,"agent":"codex","status":"waiting","dependsOn":[]},
          {"stepId":"more","role":"work","write":false,"agent":"claude","status":"waiting","dependsOn":[]},
          {"stepId":"peer","role":"work","write":false,"agent":"anti","status":"waiting","dependsOn":[]},
          {"stepId":"after","role":"work","write":false,"agent":"codex","status":"waiting","dependsOn":["edit"]},
          {"stepId":"other","role":"work","write":true,"agent":"anti","status":"waiting","dependsOn":[]}]});
        assert_eq!(wave(&run).unwrap(), [0, 3]);
        run["steps"][0]["status"] = json!("done");
        run["steps"][3]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), [1]);
        run["isolated"] = json!(true);
        run["parallelWorktrees"] = json!(true);
        assert_eq!(wave(&run).unwrap(), [1, 5]);
        for (key, value) in [
            ("selectedWorktree", json!("existing")),
            ("mcp", json!("tool")),
            ("remote", json!(true)),
            ("computerUse", json!(true)),
            ("parallelWorktrees", json!(false)),
        ] {
            let mut restricted = run.clone();
            restricted[key] = value;
            assert_eq!(wave(&restricted).unwrap(), [1], "{key}");
        }
    }

    #[test]
    fn blocked_review_holds_writers_descendants_and_the_final_project_check() {
        let mut run = json!({"classic":true,"automatic":true,"write":true,"requiresEdit":true,"steps":[
          {"stepId":"edit","role":"work","write":true,"agent":"codex","status":"done","dependsOn":[]},
          {"stepId":"a","role":"review","approvalStep":true,"write":false,"agent":"claude","status":"failed",
            "error":"REVIEW_BLOCKED","pendingVerification":[{"check":"edit"}],"dependsOn":["edit"]},
          {"stepId":"repair1","role":"work","write":true,"agent":"codex","status":"waiting","dependsOn":["edit"]},
          {"stepId":"depends","role":"review","approvalStep":true,"write":false,"agent":"anti","status":"waiting","dependsOn":["a"]},
          {"stepId":"b","role":"review","approvalStep":true,"write":false,"agent":"claude","status":"waiting","dependsOn":["edit"]},
          {"stepId":"final","role":"review","approvalStep":true,"write":false,"agent":"anti","status":"waiting","dependsOn":["edit"]}]});
        assert_eq!(wave(&run).unwrap(), [4]);
        for (key, value) in [
            ("approvalStep", false),
            ("computerUse", true),
            ("write", true),
        ] {
            let mut restricted = run.clone();
            restricted["steps"][4][key] = json!(value);
            assert_eq!(wave(&restricted), Err("REVIEW_BLOCKED"), "{key}");
        }
        for (key, value) in [
            ("remote", json!(true)),
            ("mcp", json!("tool")),
            ("computerUse", json!(true)),
        ] {
            let mut restricted = run.clone();
            restricted[key] = value;
            assert_eq!(wave(&restricted), Err("REVIEW_BLOCKED"), "{key}");
        }
        run["steps"][4]["status"] = json!("done");
        assert_eq!(wave(&run), Err("REVIEW_BLOCKED"));
        // A new attempt resets only the unfinished steps.
        run["steps"][1]["status"] = json!("waiting");
        run["steps"][1]["error"] = Value::Null;
        assert_eq!(wave(&run).unwrap(), [1]);
        assert_eq!(run["steps"][1]["pendingVerification"][0]["check"], "edit");
    }

    #[test]
    fn the_last_check_on_an_isolated_tree_always_waits_for_peer_reviews() {
        let mut run = json!({"classic":true,"automatic":true,"isolated":true,"steps":[
          {"stepId":"peer","role":"review","approvalStep":true,"write":false,"agent":"codex","status":"waiting","dependsOn":[]},
          {"stepId":"final","role":"review","approvalStep":true,"write":false,"agent":"claude","status":"waiting","dependsOn":[]}]});
        assert_eq!(wave(&run).unwrap(), [0]);
        run["steps"][0]["status"] = json!("failed");
        run["steps"][0]["error"] = json!("REVIEW_BLOCKED");
        assert_eq!(wave(&run), Err("REVIEW_BLOCKED"));
        run["steps"][0]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), [1]);
    }

    #[tokio::test]
    async fn a_single_blocked_review_drains_an_independent_read_and_stays_failed() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let shared = Studio::open(data.path(), project.path(), false, None).unwrap();
        // The demo provider returns plain text, never a valid acceptance report.
        let run = json!({"id":"run","batch":"batch","status":"running","mode":"work","text":"inspect",
            "classic":true,"automatic":true,"demo":true,"requiresEdit":true,"write":false,
            "attachments":[],"pool":["codex"],"steps":[
              {"stepId":"check","role":"review","approvalStep":true,"write":false,"agent":"codex","status":"waiting","dependsOn":[]},
              {"stepId":"read","role":"work","approvalStep":true,"write":false,"agent":"codex","status":"waiting","dependsOn":[]},
              {"stepId":"final","role":"review","approvalStep":true,"write":false,"agent":"codex","status":"waiting","dependsOn":["check","read"]}]});
        shared.lock().unwrap().data["rooms"] = json!([{
            "id":"r","name":"test","demo":true,"messages":[],"tasks":[],"nativeRun":run
        }]);
        let (_tx, rx) = watch::channel(false);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_steps(
                &shared,
                "r",
                project.path(),
                data.path(),
                &rx,
                Until::Finished,
            ),
        )
        .await
        .unwrap();
        assert_eq!(result, Err("REVIEW_BLOCKED"));
        let state = shared.lock().unwrap();
        let room = &state.data["rooms"][0];
        let steps = &room["nativeRun"]["steps"];
        assert_eq!(steps[0]["status"], "failed");
        assert_eq!(steps[0]["error"], "REVIEW_BLOCKED");
        assert_eq!(steps[1]["status"], "done");
        assert_eq!(steps[2]["status"], "waiting");
        // The reviewer was asked once more for a report that can be read.
        assert_eq!(steps[0]["reportQuestion"]["answered"], true);
        assert_eq!(room["messages"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn independent_verifiers_share_a_wave_without_racing_repairs_or_final_checks() {
        let mut run = json!({"classic":true,"automatic":true,"steps":[
          {"stepId":"inspect","role":"work","write":false,"agent":"anti","status":"done","dependsOn":[]},
          {"stepId":"a","role":"review","approvalStep":true,"write":false,"agent":"codex","status":"waiting","dependsOn":["inspect"]},
          {"stepId":"b","role":"review","approvalStep":true,"write":false,"agent":"claude","status":"waiting","dependsOn":["inspect"]},
          {"stepId":"c","role":"review","approvalStep":true,"write":false,"agent":"anti","status":"waiting","dependsOn":["a"]}]});
        assert_eq!(wave(&run).unwrap(), vec![1, 2]);
        run["steps"][2]["agent"] = json!("codex");
        assert_eq!(wave(&run).unwrap(), vec![1]);
        run["steps"][2]["agent"] = json!("claude");
        // The coordinator can reserve an edit while the approved tasks are
        // all read-only. Without a writer the repair path cannot insert steps.
        run["requiresEdit"] = json!(true);
        run["write"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![1, 2]);
        run["steps"][0]["write"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![1, 2]);
        run["steps"][2]["browserRequired"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![1]);
        run["steps"][2]["browserRequired"] = json!(false);
        run["repaired"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![1, 2]);
        run["steps"][1]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), vec![2]);
        run["steps"][2]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), vec![3]);
    }

    fn peer_reviews() -> (Value, Value) {
        let run = json!({"id":"live","batch":"batch","mode":"work","status":"running",
            "classic":true,"automatic":true,"write":true,"requiresEdit":true,"steps":[
                {"stepId":"left","role":"work","agent":"codex","status":"done","write":true,"dependsOn":[]},
                {"stepId":"right","role":"work","agent":"claude","status":"done","write":true,"dependsOn":[]},
                {"stepId":"a","role":"review","agent":"claude","approvalStep":true,"status":"waiting","write":false,"dependsOn":["left"]},
                {"stepId":"b","role":"review","agent":"codex","approvalStep":true,"status":"waiting","write":false,"dependsOn":["right"]},
                {"stepId":"final","role":"review","agent":"anti","approvalStep":true,"status":"waiting","write":false,"dependsOn":["left","right","a","b"]}]});
        let mut room = json!({"nativeRun":run,"tasks":[],"messages":[]});
        let peers = wave(&run).unwrap();
        assert_eq!(peers, [2, 3]);
        for i in peers {
            room["nativeRun"]["steps"][i]["status"] = json!("running");
        }
        (run, room)
    }

    fn everyone() -> Vec<String> {
        workflow::enabled(&Value::Null)
    }

    fn finding(owner: &str) -> workflow::ReviewOutcome {
        workflow::ReviewOutcome::Fix(json!({"checks":[
            {"id":owner,"status":"failed","evidence":format!("{owner}.rs:42")}
        ]}))
    }

    #[test]
    fn concurrent_fixes_wait_for_all_live_indices_then_link_in_plan_order() {
        let (started, mut room) = peer_reviews();
        let original = room.clone();
        assert_eq!(
            finish_peer_reviews(
                &mut room,
                &started,
                BTreeMap::from([(3, finding("right"))]),
                &everyone()
            ),
            Err("STALE_RUN")
        );
        assert_eq!(room, original);
        let mut completed = BTreeMap::new();
        completed.insert(3, finding("right"));
        completed.insert(2, finding("left"));
        finish_peer_reviews(&mut room, &started, completed, &everyone()).unwrap();
        let run = &room["nativeRun"];
        let steps = &run["steps"];
        assert_eq!(run["repairCount"], 2);
        assert_eq!(steps[0], started["steps"][0]);
        assert_eq!(steps[1], started["steps"][1]);
        for (index, repair, reviewer, owner) in
            [(2, "repair1", "a", "left"), (4, "repair2", "b", "right")]
        {
            assert_eq!(steps[index]["stepId"], repair);
            assert_eq!(steps[index]["dependsOn"], json!([owner]));
            assert_eq!(steps[index]["reviewFeedback"]["checks"][0]["id"], owner);
            assert_eq!(steps[index + 1]["stepId"], reviewer);
            assert_eq!(steps[index + 1]["dependsOn"], json!([repair]));
        }
        assert_eq!(steps[6], started["steps"][4]);
        assert_eq!(wave(run).unwrap(), [2]); // No parallel writer grant.
    }

    #[test]
    fn peer_failure_and_cancel_prevent_delayed_writes_and_keep_pending_checks() {
        let (started, mut room) = peer_reviews();
        let pending = || BTreeMap::from([(2, finding("left"))]);
        let outstanding = json!([{"check":"left","command":"npm test"}]);
        room["nativeRun"]["steps"][2]["pendingVerification"] = outstanding.clone();
        room["nativeRun"]["steps"][3]["status"] = json!("failed");
        room["nativeRun"]["steps"][3]["error"] = json!("QUOTA_LIMIT");
        room["nativeRun"]["stopping"] = json!(true);
        assert_eq!(
            finish_peer_reviews(&mut room, &started, pending(), &everyone()),
            Err("STOPPED")
        );
        room["nativeRun"]["stopping"] = json!(false);
        finish_peer_reviews(&mut room, &started, pending(), &everyone()).unwrap();
        let run = &room["nativeRun"];
        assert_eq!(run["steps"].as_array().unwrap().len(), 5);
        assert!(run["repairCount"].is_null());
        assert_eq!(run["steps"][2]["pendingVerification"], outstanding);
        assert_eq!(run["steps"][2]["error"], "REVIEW_BLOCKED");
        assert_eq!(run["steps"][3]["error"], "QUOTA_LIMIT");
        assert_eq!(run["steps"][4]["status"], "waiting");
    }

    #[test]
    fn only_independent_granted_writers_can_share_a_wave() {
        let mut run = json!({"classic":true,"automatic":true,"isolated":true,"parallelWorktrees":true,"write":true,"steps":[
          {"stepId":"a","role":"work","write":true,"agent":"codex","status":"waiting","dependsOn":[]},
          {"stepId":"b","role":"work","write":true,"agent":"claude","status":"waiting","dependsOn":[]},
          {"stepId":"c","role":"work","write":true,"agent":"anti","status":"waiting","dependsOn":["a"]},
          {"stepId":"review","role":"review","write":false,"agent":"codex","status":"waiting","dependsOn":["a","b","c"]}]});
        assert_eq!(wave(&run).unwrap(), vec![0, 1]);
        run["steps"][0]["status"] = json!("done");
        run["steps"][0]["parallelTree"] = json!({});
        run["steps"][1]["parallelTree"] = json!({});
        assert_eq!(wave(&run).unwrap(), vec![1]);
        run["steps"][0]["status"] = json!("waiting");
        run["isolated"] = json!(false);
        assert_eq!(wave(&run).unwrap(), vec![0]);
        run["isolated"] = json!(true);
        run["computerUse"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![0]);
    }

    #[test]
    fn a_part_that_did_not_fit_goes_on_with_nobody_beside_it() {
        let mut run = json!({"classic":true,"automatic":true,"isolated":true,"parallelWorktrees":true,"write":true,"steps":[
          {"stepId":"a","role":"work","write":true,"agent":"codex","status":"waiting","dependsOn":[]},
          {"stepId":"b","role":"work","write":true,"agent":"claude","status":"waiting","dependsOn":[]},
          {"stepId":"review","role":"review","write":false,"agent":"codex","status":"waiting","dependsOn":["a","b"]}]});
        run["steps"][1]["parallelTree"] = json!({"overlaps":[{"path":"a.txt"}]});
        assert_eq!(wave(&run).unwrap(), vec![1]);
        run["steps"][1]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), vec![0]);
    }
}
