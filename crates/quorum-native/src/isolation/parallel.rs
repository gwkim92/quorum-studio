//! Build independent sibling checkouts from one snapshot. Combine them with
//! merge-tree first, then install one complete patch in the review checkout.
//! The source checkout and its staging area are never used as a merge buffer.
use super::*;

pub(crate) async fn prepare_shared(
    project: &Path,
    data: &Path,
    id: &str,
    room: &str,
) -> Result<Value> {
    once_more(|| shared_copy(project, data, id, room)).await
}

async fn shared_copy(project: &Path, data: &Path, id: &str, room: &str) -> Result<Value> {
    let root = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let git = Git::new(&root);
    let (branch, head) = git.checkout(false).await.inspect_err(|err| {
        eprintln!("quorum-native isolation: prepare_shared failed at checkout: {err}");
    })?;
    let state = git.status(false).await.inspect_err(|err| {
        eprintln!("quorum-native isolation: prepare_shared failed at status: {err}");
    })?;
    let (approved, omitted) = approved::baseline(git, data, &branch, &head, room, &state).await?;
    if state.is_empty() && omitted.is_empty() {
        return clean_copy(project, data, id).await;
    }
    // Only the room's reviewed additions can accompany tracked changes.
    // Never stage the user's index or commit this snapshot to their branch.
    let baseline = tree_mode(&root, &head, Some(&approved))
        .await
        .inspect_err(|err| {
            eprintln!("quorum-native isolation: prepare_shared failed at tree_mode: {err}");
        })?;
    if approved::additions(git, &head, &baseline).await? != approved {
        return Err(approved::CHANGED);
    }
    let commit = git
        .run(&[
            "commit-tree",
            &baseline,
            "-p",
            &head,
            "-m",
            "Quorum working copy snapshot",
        ])
        .await
        .inspect_err(|err| {
            eprintln!("quorum-native isolation: prepare_shared failed at commit-tree: {err}");
        })?;
    let mut record = create(&root, data, id, &branch, object(&commit)?)
        .await
        .inspect_err(|err| {
            eprintln!("quorum-native isolation: prepare_shared failed at create: {err}");
        })?;
    record["sourceHead"] = json!(head);
    record["approvalRoom"] = json!(room);
    if !omitted.is_empty() {
        record["excludedApproved"] = json!(omitted);
    }
    record["preexisting"] = json!(state.split_terminator('\0').count());
    Ok(record)
}

pub(crate) async fn fork(project: &Path, data: &Path, parent: &Value) -> Result<Value> {
    once_more(|| forked_copy(project, data, parent)).await
}

async fn forked_copy(project: &Path, data: &Path, parent: &Value) -> Result<Value> {
    let path = resume(project, data, parent).await?;
    let current = tree(&path, string(parent, "base")?).await?;
    let base = candidate(Git::new(&path), parent, &current).await?;
    let id = Uuid::new_v4().to_string();
    let mut record = create(project, data, &id, string(parent, "branch")?, &base).await?;
    record["parent"] = parent["id"].clone();
    Ok(record)
}

enum Patch<'a> {
    Apply,
    Verify,
    Publish(&'a approved::Publication),
}

async fn patch(path: &Path, base: &str, review: &str, mode: Patch<'_>) -> Result<bool> {
    let git = Git::new(path);
    let (status, patch) = git
        .exec(
            &[
                "diff",
                "--binary",
                "--full-index",
                "--no-renames",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                object(base)?,
                object(review)?,
                "--",
            ],
            None,
        )
        .await?;
    if status != 0 {
        return Err(FAILED);
    }
    if patch.is_empty() {
        return Ok(false);
    }
    let temp = tempfile::tempdir().map_err(|_| FAILED)?;
    let file = temp.path().join("changes.patch");
    fs::write(&file, patch).map_err(|_| FAILED)?;
    let file = file.to_str().ok_or(FAILED)?;
    let flags = ["apply", "--binary", "--whitespace=nowarn"];
    // Detect an already-applied patch after a crash without replaying it.
    if git
        .exec(
            &[flags.as_slice(), &["--check", "--reverse", "--", file]].concat(),
            None,
        )
        .await?
        .0
        == 0
    {
        if matches!(mode, Patch::Publish(p) if p.changes() && !p.replay) {
            return Err(approved::CHANGED);
        }
        return Ok(true);
    }
    if matches!(mode, Patch::Verify)
        || matches!(mode, Patch::Publish(p) if p.replay)
        || git
            .exec(&[flags.as_slice(), &["--check", "--", file]].concat(), None)
            .await?
            .0
            != 0
    {
        return Err(CONFLICT);
    }
    if let Patch::Publish(publication) = mode {
        publication.begin()?;
    }
    git.run(&[flags.as_slice(), &["--", file]].concat())
        .await
        .map_err(|_| CONFLICT)?;
    Ok(true)
}

pub(super) async fn patch_source(
    project: &Path,
    data: &Path,
    record: &Value,
    base: &str,
    review: &str,
) -> Result<Value> {
    let git = Git::new(project);
    let (branch, head) = git.checkout(false).await?;
    if branch != record["branch"] || head != record["sourceHead"] {
        return Err(CHANGED);
    }
    let changed = if let Some(room) = record["approvalRoom"].as_str() {
        let publication = approved::Publication::check(git, data, room, record).await?;
        let changed = patch(project, base, review, Patch::Publish(&publication)).await?;
        publication.finish(git).await?;
        changed
    } else {
        // Old worktrees have no room grant. They cannot issue new approvals.
        patch(project, base, review, Patch::Apply).await?
    };
    Ok(json!({"head":head,"changed":changed,"patched":true,"retained":true}))
}

pub(crate) async fn combine(
    project: &Path,
    data: &Path,
    parent: &Value,
    records: &mut [Value],
) -> Result<()> {
    let path = resume(project, data, parent).await?;
    let git = Git::new(&path);
    let base = object(string(records.first().ok_or(CHANGED)?, "base")?)?.to_owned();
    let mut merged = base.clone();
    for record in records {
        if record["parent"] != parent["id"] || record["base"] != base {
            return Err(CHANGED);
        }
        let snapshot = seal(project, data, record).await?;
        let candidate = candidate(git, record, &snapshot).await?;
        merged = integrate(git, &merged, &candidate, "Combine independent Quorum tasks").await?;
        record["reviewTree"] = json!(snapshot);
        record["integrated"] = json!(true);
    }
    let current = tree(&path, string(parent, "base")?).await?;
    let final_tree = git.oid(&format!("{merged}^{{tree}}")).await?;
    if current == final_tree {
        return Ok(());
    }
    if current != git.oid(&format!("{base}^{{tree}}")).await? {
        return Err(CHANGED);
    }
    patch(&path, &base, &merged, Patch::Apply).await?;
    if tree(&path, string(parent, "base")?).await? != final_tree {
        return Err(CHANGED);
    }
    Ok(())
}

pub(crate) async fn changes(project: &Path, record: &Value) -> Result<Value> {
    let git = Git::new(project);
    let base = object(string(record, "base")?)?;
    let review = object(string(record, "reviewTree")?)?;
    let raw = git
        .run(&[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--name-status",
            "-z",
            base,
            review,
            "--",
        ])
        .await?;
    let mut parts = raw.split_terminator('\0');
    let mut files = Vec::new();
    while let Some(status) = parts.next() {
        let path = parts.next().filter(|p| safe(p)).ok_or(UNSAFE)?;
        let after = match status {
            "A" => "??",
            "D" => " D",
            _ => " M",
        };
        files.push(json!({"path":path,"before":"","after":after}));
    }
    Ok(
        json!({"kind":"git","files":files,"preexisting":record["preexisting"].as_u64().unwrap_or_default()}),
    )
}

// The supervisor calls this only after publication was durably recorded.
// A later change, an ignored file, or an independently staged edit keeps the
// checkout. A reverse check confirms that its patch reached the source.
pub(crate) async fn clean_fork(project: &Path, data: &Path, record: &Value) -> Result<()> {
    if record["integrated"] != true || !record["parent"].is_string() {
        return Err(CHANGED);
    }
    cleanup(project, data, record).await
}

pub(super) async fn applied(project: &Path, base: &str, review: &str) -> Result<()> {
    patch(project, base, review, Patch::Verify)
        .await
        .map(|_| ())
}
