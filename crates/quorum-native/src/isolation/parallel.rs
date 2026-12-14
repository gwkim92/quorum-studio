//! Build independent sibling checkouts from one snapshot. Combine them with
//! merge-tree first, then install one complete patch in the review checkout.
//! The source checkout and its staging area are never used as a merge buffer.
use super::*;

pub(crate) async fn prepare_shared(project: &Path, data: &Path, id: &str) -> Result<Value> {
    let root = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    let git = Git::new(&root);
    let (branch, head) = git.checkout(false).await.inspect_err(|err| {
        eprintln!("quorum-native isolation: prepare_shared failed at checkout: {err}");
    })?;
    let state = git.status(false).await.inspect_err(|err| {
        eprintln!("quorum-native isolation: prepare_shared failed at status: {err}");
    })?;
    if state.is_empty() {
        return prepare(project, data, id).await;
    }
    // Existing untracked files are kept out of scratch checkouts. Never stage
    // the user's index or introduce these snapshots into the branch history.
    let baseline = tree_mode(&root, &head, true).await.inspect_err(|err| {
        eprintln!("quorum-native isolation: prepare_shared failed at tree_mode: {err}");
    })?;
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
    record["preexisting"] = json!(state.split_terminator('\0').count());
    Ok(record)
}

pub(crate) async fn fork(project: &Path, data: &Path, parent: &Value) -> Result<Value> {
    let path = resume(project, data, parent).await?;
    let current = tree(&path, string(parent, "base")?).await?;
    let base = candidate(Git::new(&path), parent, &current).await?;
    let id = Uuid::new_v4().to_string();
    let mut record = create(project, data, &id, string(parent, "branch")?, &base).await?;
    record["parent"] = parent["id"].clone();
    Ok(record)
}

async fn patch(path: &Path, base: &str, review: &str, apply: bool) -> Result<bool> {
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
        return Ok(true);
    }
    if !apply
        || git
            .exec(&[flags.as_slice(), &["--check", "--", file]].concat(), None)
            .await?
            .0
            != 0
    {
        return Err(CONFLICT);
    }
    git.run(&[flags.as_slice(), &["--", file]].concat())
        .await
        .map_err(|_| CONFLICT)?;
    Ok(true)
}

pub(super) async fn patch_source(
    project: &Path,
    record: &Value,
    base: &str,
    review: &str,
) -> Result<Value> {
    let git = Git::new(project);
    let (branch, head) = git.checkout(false).await?;
    if branch != record["branch"] || head != record["sourceHead"] {
        return Err(CHANGED);
    }
    let changed = patch(project, base, review, true).await?;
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
    patch(&path, &base, &merged, true).await?;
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
    patch(project, base, review, false).await.map(|_| ())
}
