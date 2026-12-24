//! Build independent sibling checkouts from one snapshot and combine them in
//! the checkout under review. The source checkout and its staging area are
//! never used as a merge buffer.
use super::*;
use crate::undo::Keeper;

/// Whether a part still works in a copy of its own. That ends once its changes
/// are in the copy of the run. It also ends when they did not fit: `overlaps`
/// names the files, and the part is done again on top of the others.
pub(crate) fn separate(record: &Value) -> bool {
    record.is_object() && record["integrated"] != true && record["overlaps"].is_null()
}

pub(crate) async fn fork(project: &Path, data: &Path, parent: &Value) -> Result<Value> {
    once_more(|| forked_copy(project, data, parent)).await
}

async fn forked_copy(project: &Path, data: &Path, parent: &Value) -> Result<Value> {
    let current = seal(project, data, parent).await?;
    let base = candidate(Git::new(project), parent, &current).await?;
    let start = json!({"branch":parent["branch"],"base":base});
    let id = Uuid::new_v4().to_string();
    let mut record = create(project, data, &id, &start, WORKTREE_TIMEOUT).await?;
    record["parent"] = parent["id"].clone();
    Ok(record)
}

/// Join the parts in the copy of the run, one after the other. Two of them may
/// have changed the same lines differently. The earlier one counts then, and
/// nothing of the later one gets in.
pub(crate) async fn combine(
    project: &Path,
    data: &Path,
    parent: &Value,
    records: &mut [Value],
) -> Result<()> {
    let path = resume(project, data, parent).await?;
    let git = Git::new(&path);
    let current = Capture::take(&path, object(string(parent, "base")?)?, Owner::Run).await?;
    let mut next = current.tree.clone();
    for record in records.iter_mut() {
        if record["parent"] != parent["id"] {
            return Err(MISSING);
        }
        let result = sealed(project, data, record).await?;
        let base = object(string(record, "base")?)?;
        let merged = landing::combined(git, base, &next, &result.tree).await?;
        record["reviewTree"] = json!(result.tree);
        let clashes = merged.clashes();
        if !clashes.is_empty() {
            record["overlaps"] = json!(clashes);
            continue;
        }
        next = merged.settled()?.to_owned();
        let mut stayed = result.left_out;
        stayed.extend(removal::ignored(data, record).await);
        record["stayed"] = json!(stayed);
        record["integrated"] = json!(true);
    }
    if arrival::renew(git, data, &current, &next).await? {
        Ok(())
    } else {
        Err(CHANGED)
    }
}

pub(crate) async fn changes(project: &Path, record: &Value) -> Result<Value> {
    let base = object(string(record, "base")?)?;
    let review = object(string(record, "reviewTree")?)?;
    let files: Vec<_> = delta(Git::new(project), base, review)
        .await?
        .into_iter()
        .map(|change| {
            let after = match change.status {
                'A' => "??",
                'D' => " D",
                _ => " M",
            };
            let mut row = json!({"path":change.path,"before":"","after":after});
            crate::file_rule::describe(&mut row, &change.path, !change.added());
            row
        })
        .collect();
    Ok(
        json!({"kind":"git","files":files,"preexisting":record["preexisting"].as_u64().unwrap_or_default()}),
    )
}

// The supervisor calls this only after publication was durably recorded. A
// later change or an independently staged edit keeps the checkout.
pub(crate) async fn clean_fork(project: &Path, data: &Path, record: &Value) -> Result<()> {
    if separate(record) || !record["parent"].is_string() {
        return Err(UNIQUE);
    }
    if record["integrated"] == true {
        return removal::take_down(project, data, record).await;
    }
    // The result has the later version of this part. The first one is kept
    // like a result that the user gave up.
    let keeper = Keeper::new(&data.join("part"));
    let folder = keeper.folder()?;
    let done = removal::discard(project, data, record, &folder, "part").await;
    // Only an empty folder goes.
    let _ = fs::remove_dir(&folder);
    keeper.expire();
    done
}
