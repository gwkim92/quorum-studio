//! Build independent sibling checkouts from one snapshot and combine them in
//! the checkout under review. The source checkout and its staging area are
//! never used as a merge buffer.
use super::*;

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
        next = merged.settled()?.to_owned();
        record["reviewTree"] = json!(result.tree);
        record["stayed"] = json!(result.left_out);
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
            if let Some(reason) = crate::file_rule::reason(&change.path, true) {
                reason.mark(&mut row);
            }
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
    if record["integrated"] != true || !record["parent"].is_string() {
        return Err(UNIQUE);
    }
    removal::take_down(project, data, record).await
}
