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

fn pending(step: &Value) -> bool {
    step["parallelTree"].is_object() && step["parallelTree"]["integrated"] != true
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
        for (index, record) in indices.into_iter().zip(records) {
            room["nativeRun"]["steps"][index]["parallelTree"] = record;
        }
        workflow::sync(room)
    })?;
    Ok(true)
}

pub(super) async fn cleanup(
    shared: &Shared,
    id: &str,
    project: &Path,
    data: &Path,
    run: &Value,
) -> Result<()> {
    for (index, step) in run["steps"]
        .as_array()
        .ok_or("INVALID_PLAN")?
        .iter()
        .enumerate()
    {
        let record = &step["parallelTree"];
        if record["integrated"] == true
            && record["removed"] != true
            && isolation::clean_fork(project, data, record).await.is_ok()
        {
            update(shared, id, |room| {
                room["nativeRun"]["steps"][index]["parallelTree"]["removed"] = json!(true);
                workflow::sync(room)
            })?;
        }
    }
    Ok(())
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
        if tree["integrated"] == true
            && tree["parent"] == batch
            && tree["removed"] != true
            && missing(tree)
        {
            step["parallelTree"]["removed"] = json!(true);
        }
    }
    !missing(&run["worktree"])
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(wave(&run).unwrap(), vec![1]);
        run["repaired"] = json!(true);
        assert_eq!(wave(&run).unwrap(), vec![1, 2]);
        run["steps"][1]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), vec![2]);
        run["steps"][2]["status"] = json!("done");
        assert_eq!(wave(&run).unwrap(), vec![3]);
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
}
