//! GitHub reads for a host-pinned owner/repo. Only fixed requests and
//! validated results cross the room boundary. Never surface CLI diagnostics.
use super::{Result, Value, ci, git, json, publish, rooms};
use crate::{accounts, tools};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tokio::process::Command;

const READ: &str = "GH_READ";
const BRANCH: &str = "GH_BRANCH";
const UNSAFE: &str = "WORKTREE_UNSAFE";

fn trusted(root: &Path, tool: &str) -> Result<PathBuf> {
    let path = tools::locate(tool)?;
    if path.starts_with(root) || path.canonicalize().map_err(|_| UNSAFE)?.starts_with(root) {
        return Err(UNSAFE);
    }
    Ok(path)
}

// The host account lookup is the only process that needs the real gh config.
async fn selected(root: &Path, account: &str, tool: &str) -> Result<Command> {
    if !accounts::valid_gh(account) {
        return Err("GH_ACCOUNT");
    }
    let gh = trusted(root, "gh")?;
    let mut cmd = Command::new(trusted(root, tool)?);
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C")
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("QUORUM_GH", gh);
    accounts::bind_gh(&mut cmd, account).await?;
    Ok(cmd)
}

pub(super) async fn gh_json(
    root: &Path,
    account: &str,
    args: &[&str],
    error: &'static str,
) -> Result<Value> {
    let private = tempfile::tempdir().map_err(|_| error)?;
    let mut cmd = selected(root, account, "gh").await?;
    cmd.env("HOME", private.path())
        .env("GH_CONFIG_DIR", private.path());
    let token = cmd
        .as_std()
        .get_envs()
        .find(|(key, _)| *key == "GH_TOKEN")
        .and_then(|(_, value)| value?.to_str())
        .ok_or("GH_ACCOUNT")?
        .to_owned();
    let raw = publish::exec(private.path(), cmd, args, error).await?;
    serde_json::from_str(&raw.replace(&token, "[redacted]")).map_err(|_| error)
}

// Only run in freshly initialized private bare metadata. Git must never
// consult the checkout's local config with a selected token in scope.
pub(super) async fn network_git(root: &Path, account: &str) -> Result<Command> {
    let mut cmd = selected(root, account, "git").await?;
    cmd.env("GIT_ALLOW_PROTOCOL", "https")
        .args(git::OPTIONS)
        .args([
            "-c",
            "protocol.https.allow=always",
            "-c",
            "http.followRedirects=false",
            "-c",
            "credential.helper=",
            "-c",
            r#"credential.https://github.com.helper=!"$QUORUM_GH" auth git-credential"#,
        ]);
    Ok(cmd)
}

pub(super) async fn object_dir(root: &Path) -> Result<PathBuf> {
    trusted(root, "git")?;
    git::check(root).await?;
    let dirs = git::git(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    )
    .await?;
    let (admin, common) = dirs.split_once('\n').ok_or(UNSAFE)?;
    let (admin, common) = (Path::new(admin), Path::new(common));
    if (admin != root.join(".git") || admin != common)
        && (admin.parent() != Some(common.join("worktrees").as_path())
            || common.file_name().is_none_or(|n| n != ".git"))
    {
        return Err(UNSAFE);
    }
    let objects = common.join("objects");
    for dir in [&objects, &objects.join("pack"), &objects.join("info")] {
        if !dir.is_dir() || dir.canonicalize().ok().as_ref() != Some(dir) {
            return Err(UNSAFE);
        }
    }
    for name in ["alternates", "http-alternates"] {
        if !matches!(objects.join("info").join(name).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(UNSAFE);
        }
    }
    Ok(objects)
}

pub(super) fn validate_repo(repo: &str) -> Result<()> {
    if publish::github_repo(&format!("https://github.com/{repo}")) != Some(repo)
        || rooms::contains_credential(repo)
    {
        return Err("GH_REMOTE");
    }
    Ok(())
}

pub(crate) fn valid_branch(name: &str) -> bool {
    git::valid_ref(name)
        && !name.eq_ignore_ascii_case("HEAD")
        && !name.starts_with("refs/")
        && !rooms::contains_credential(name)
}

pub(crate) fn valid_oid(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && s.bytes().any(|b| b != b'0')
}

fn oid(v: &Value) -> Result<&str> {
    v.as_str().filter(|s| valid_oid(s)).ok_or(READ)
}

async fn branch_info(root: &Path, account: &str, repo: &str, name: &str) -> Result<(String, bool)> {
    if !valid_branch(name) {
        return Err(BRANCH);
    }
    let path = format!("repos/{repo}/branches/{}", name.replace('/', "%2F"));
    let branch = gh_json(root, account, &["api", &path], BRANCH).await?;
    if branch["name"] != name {
        return Err(BRANCH);
    }
    Ok((
        oid(&branch["commit"]["sha"])?.to_owned(),
        branch["protected"].as_bool().ok_or(READ)?,
    ))
}

const QUERY: &str = r#"query($owner:String!,$name:String!,$number:Int!){
  repository(owner:$owner,name:$name){
    nameWithOwner
    pullRequest(number:$number){
      number state mergeable mergeStateStatus isDraft isCrossRepository
      headRefName headRefOid baseRefName baseRefOid mergeCommit{oid} reviewDecision
      commits(last:1){nodes{commit{oid statusCheckRollup{
        contexts(first:100){pageInfo{hasNextPage} nodes{
          ... on CheckRun{name status conclusion detailsUrl}
          ... on StatusContext{context state targetUrl}
        }}
      }}}}
    }
  }
}"#;

fn allowed<'a>(v: &'a Value, choices: &[&str]) -> Result<&'a str> {
    v.as_str().filter(|s| choices.contains(s)).ok_or(READ)
}

fn check_url<'a>(repo: &str, raw: &'a Value) -> &'a str {
    let url = raw.as_str().unwrap_or_default();
    let prefix = format!("https://github.com/{repo}/actions/runs/");
    let Some((host, path)) = url.split_at_checked(prefix.len()) else {
        return "";
    };
    let numeric =
        |s: &str| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().is_ok_and(|n| n > 0);
    if host.eq_ignore_ascii_case(&prefix)
        && match path.split('/').collect::<Vec<_>>().as_slice() {
            [run] => numeric(run),
            [run, "job", job] => numeric(run) && numeric(job),
            _ => false,
        }
    {
        return url;
    }
    ""
}

fn check(repo: &str, item: &Value) -> Result<Value> {
    let (name, status, conclusion, url) = if item.get("context").is_some() {
        let state = allowed(
            &item["state"],
            &["ERROR", "EXPECTED", "FAILURE", "PENDING", "SUCCESS"],
        )?;
        let pending = matches!(state, "EXPECTED" | "PENDING");
        (
            &item["context"],
            if pending { "PENDING" } else { "COMPLETED" },
            if pending { "" } else { state },
            &item["targetUrl"],
        )
    } else {
        let status = allowed(
            &item["status"],
            &[
                "COMPLETED",
                "PENDING",
                "QUEUED",
                "REQUESTED",
                "WAITING",
                "IN_PROGRESS",
            ],
        )?;
        let result = if status == "COMPLETED" {
            allowed(
                &item["conclusion"],
                &[
                    "ACTION_REQUIRED",
                    "CANCELLED",
                    "FAILURE",
                    "NEUTRAL",
                    "SKIPPED",
                    "STALE",
                    "STARTUP_FAILURE",
                    "SUCCESS",
                    "TIMED_OUT",
                ],
            )?
        } else {
            ""
        };
        (&item["name"], status, result, &item["detailsUrl"])
    };
    let name = ci::safe_text(name.as_str().ok_or(READ)?, 100);
    Ok(json!({"name":name, "status":status, "conclusion":conclusion, "url":check_url(repo,url)}))
}

fn pull_request(repo: &str, number: u64, response: &Value) -> Result<Value> {
    let repository = &response["data"]["repository"];
    let p = &repository["pullRequest"];
    let [last] = p["commits"]["nodes"].as_array().ok_or(READ)?.as_slice() else {
        return Err(READ);
    };
    let commit = &last["commit"];
    let head = oid(&p["headRefOid"])?;
    if response.get("errors").is_some()
        || !repository["nameWithOwner"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repo))
        || p["number"] != number
        || oid(&commit["oid"])? != head
        || !["headRefName", "baseRefName"]
            .iter()
            .all(|&k| p[k].as_str().is_some_and(valid_branch))
    {
        return Err(READ);
    }
    let (checks, truncated) = match commit.get("statusCheckRollup").ok_or(READ)? {
        Value::Null => (vec![], false),
        rollup => {
            let contexts = &rollup["contexts"];
            let nodes = contexts["nodes"]
                .as_array()
                .filter(|nodes| nodes.len() <= 100)
                .ok_or(READ)?;
            (
                nodes
                    .iter()
                    .map(|item| check(repo, item))
                    .collect::<Result<Vec<_>>>()?,
                contexts["pageInfo"]["hasNextPage"].as_bool().ok_or(READ)?,
            )
        }
    };
    let review = match p.get("reviewDecision").ok_or(READ)? {
        Value::Null => "",
        v => allowed(v, &["APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED"])?,
    };
    let merge = match p.get("mergeCommit").ok_or(READ)? {
        Value::Null => Value::Null,
        v => json!({"oid":oid(&v["oid"])?}),
    };
    Ok(json!({
        "number":number,"repo":repo,"url":format!("https://github.com/{repo}/pull/{number}"),
        "state":allowed(&p["state"], &["OPEN","CLOSED","MERGED"])?,
        "mergeable":allowed(&p["mergeable"], &["MERGEABLE","CONFLICTING","UNKNOWN"])?,
        "mergeStateStatus":allowed(&p["mergeStateStatus"], &["BEHIND","BLOCKED","CLEAN","DIRTY","DRAFT","HAS_HOOKS","UNKNOWN","UNSTABLE"])?,
        "isDraft":p["isDraft"].as_bool().ok_or(READ)?,"isCrossRepository":p["isCrossRepository"].as_bool().ok_or(READ)?,
        "headRefName":p["headRefName"],"headRefOid":head,"checkedHead":head,
        "baseRefName":p["baseRefName"],"baseRefOid":oid(&p["baseRefOid"])?,
        "mergeCommit":merge,"reviewDecision":review,"statusCheckRollup":checks,"checksTruncated":truncated
    }))
}

// A workflow can fail before GitHub creates a check run. Keep those results
// distinct from both a pending run and a commit with no Actions activity.
fn latest_runs(repo: &str, head: &str, branch: &str, response: &Value) -> Result<Vec<Value>> {
    let rows = response["workflow_runs"].as_array().ok_or(READ)?;
    if response.get("errors").is_some()
        || rows.len() > 100
        || response["total_count"].as_u64() != Some(rows.len() as u64)
    {
        return Err(READ);
    }
    let mut latest = BTreeMap::new();
    let mut identities = BTreeMap::new();
    let mut numbers = BTreeMap::new();
    let mut attempts = BTreeMap::new();
    for run in rows {
        if run["head_sha"] != head
            || run.get("repository").is_some_and(|r| {
                r["full_name"]
                    .as_str()
                    .is_none_or(|s| !s.eq_ignore_ascii_case(repo))
            })
        {
            return Err(READ);
        }
        if run["head_branch"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(READ)?
            != branch
        {
            continue;
        }
        let id = run["id"].as_u64().filter(|&n| n > 0).ok_or(READ)?;
        let workflow = run["workflow_id"].as_u64().ok_or(READ)?;
        let number = run["run_number"].as_u64().ok_or(READ)?;
        let attempt = run["run_attempt"].as_u64().filter(|&n| n > 0).ok_or(READ)?;
        let event = run["event"]
            .as_str()
            .filter(|s| {
                (1..=64).contains(&s.len())
                    && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                    && !rooms::contains_credential(s)
            })
            .ok_or(READ)?;
        let status = run["status"].as_str().ok_or(READ)?;
        let conclusion = run.get("conclusion").ok_or(READ)?;
        let result = match status {
            "completed" => allowed(
                conclusion,
                &[
                    "success",
                    "failure",
                    "timed_out",
                    "startup_failure",
                    "action_required",
                    "cancelled",
                    "neutral",
                    "skipped",
                    "stale",
                ],
            )?,
            "in_progress" | "queued" | "pending" | "waiting" | "requested"
                if conclusion.is_null() || conclusion == "" =>
            {
                ""
            }
            _ => return Err(READ),
        };
        // A startup failure may have no workflow ID. Such runs have no
        // reliable shared identity, so never let one supersede another.
        if (workflow == 0 || number == 0) && result != "startup_failure" {
            return Err(READ);
        }
        let key = (
            workflow,
            event,
            if workflow == 0 || number == 0 { id } else { 0 },
        );
        let identity = (key, number);
        if identities
            .insert(id, identity)
            .is_some_and(|old| old != identity)
            || numbers.insert(identity, id).is_some_and(|old| old != id)
            || attempts
                .insert((id, attempt), run)
                .is_some_and(|old| old != run)
        {
            return Err(READ);
        }
        let entry = latest.entry(key).or_insert(((0, 0), Value::Null));
        if (number, attempt) > entry.0 {
            *entry = (
                (number, attempt),
                json!({
                    "id":id, "workflowId":workflow, "event":event, "number":number, "attempt":attempt,
                    "headSha":head, "headBranch":branch, "status":status, "conclusion":result,
                    "url":format!("https://github.com/{repo}/actions/runs/{id}")
                }),
            );
        }
    }
    Ok(latest.into_values().map(|(_, row)| row).collect())
}

pub(crate) async fn repository_status(
    root: &Path,
    account: &str,
    repo: &str,
    branch: &str,
    pr: Option<u64>,
) -> Result<Value> {
    validate_repo(repo)?;
    if !branch.is_empty() && !valid_branch(branch)
        || pr.is_some_and(|id| id == 0 || id > i32::MAX as u64)
    {
        return Err("INVALID_INPUT");
    }
    let meta = gh_json(root, account, &["api", &format!("repos/{repo}")], READ).await?;
    if !meta["full_name"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(repo))
    {
        return Err("GH_REMOTE");
    }
    let default = meta["default_branch"]
        .as_str()
        .filter(|s| valid_branch(s))
        .ok_or(BRANCH)?;
    let branch = if branch.is_empty() { default } else { branch };
    let (head, protected) = branch_info(root, account, repo, branch).await?;
    let pr = if let Some(id) = pr {
        let (owner, name) = repo.split_once('/').ok_or("GH_REMOTE")?;
        let result = gh_json(
            root,
            account,
            &[
                "api",
                "graphql",
                "-f",
                &format!("query={QUERY}"),
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("name={name}"),
                "-F",
                &format!("number={id}"),
            ],
            READ,
        )
        .await?;
        let mut pr = pull_request(repo, id, &result)?;
        let sha = oid(&pr["headRefOid"])?;
        let path = format!("repos/{repo}/actions/runs?head_sha={sha}&per_page=100");
        let runs = gh_json(root, account, &["api", &path], READ).await?;
        let branch = pr["headRefName"].as_str().ok_or(READ)?;
        pr["runs"] = Value::Array(latest_runs(repo, sha, branch, &runs)?);
        pr["runsTruncated"] = json!(false);
        pr
    } else {
        Value::Null
    };
    Ok(
        json!({"repo":repo,"defaultBranch":default,"branch":branch,"head":head,"protected":protected,"pr":pr}),
    )
}

pub(crate) async fn fetch_branch(
    root: &Path,
    account: &str,
    repo: &str,
    branch: &str,
    head: &str,
) -> Result<Value> {
    validate_repo(repo)?;
    if !valid_branch(branch) || !valid_oid(head) {
        return Err(BRANCH);
    }
    let objects = object_dir(root).await?;
    if branch_info(root, account, repo, branch).await?.0 != head {
        return Err(BRANCH);
    }
    let local = git::git(root, &["rev-parse", "--verify", "HEAD"]).await?;
    if !valid_oid(&local) {
        return Err(UNSAFE);
    }
    // The only persistent target is the project's object store. No local
    // refs, FETCH_HEAD, index, tracking config, or checkout hooks are used.
    let temp = tempfile::tempdir().map_err(|_| UNSAFE)?;
    let cwd = temp.path();
    let mut init = publish::command("git")?;
    init.env("HOME", cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(git::OPTIONS);
    publish::exec(cwd, init, &["init", "--bare", "--template="], BRANCH).await?;
    let mut cmd = network_git(root, account).await?;
    cmd.env("HOME", cwd)
        .env("GH_CONFIG_DIR", cwd)
        .env("GIT_OBJECT_DIRECTORY", &objects);
    publish::exec(
        cwd,
        cmd,
        &[
            "-c",
            "fetch.unpackLimit=1",
            "-c",
            "fetch.fsckObjects=true",
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--no-auto-maintenance",
            &format!("--negotiation-tip={local}"),
            &format!("https://github.com/{repo}.git"),
            &format!("refs/heads/{branch}:refs/heads/quorum"),
        ],
        "GH_FETCH",
    )
    .await?;
    let fetched = git::git(cwd, &["rev-parse", "--verify", "refs/heads/quorum"]).await?;
    if fetched != head
        || git::git(root, &["--no-replace-objects", "cat-file", "-t", head]).await? != "commit"
    {
        return Err(BRANCH);
    }
    Ok(json!({"repo":repo,"branch":branch,"head":head,"fetched":true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_branch_and_commit_identifiers_are_accepted() {
        assert!(validate_repo("owner/repo").is_ok());
        for repo in [
            "owner/repo?token=secret",
            "user@host/r",
            "o/r/extra",
            "../repo",
        ] {
            assert_eq!(validate_repo(repo), Err("GH_REMOTE"));
        }
        assert!(valid_branch("fiture/release-v2.3"));
        for branch in [
            "",
            "HEAD",
            "refs/heads/main",
            "--help",
            "a..b",
            "a/b:c",
            "a?x=1",
            "a#main",
            "a/ghp_example_secret",
        ] {
            assert!(!valid_branch(branch));
        }
        for invalid in [
            "a".repeat(39),
            "0".repeat(40),
            "A".repeat(40),
            "x".repeat(40),
        ] {
            assert!(!valid_oid(&invalid));
        }
    }

    #[test]
    fn status_contexts_keep_only_safe_names_and_same_repo_actions_urls() {
        let url = "https://github.com/o/r/actions/runs/123/job/456";
        let pending = check(
            "o/r",
            &json!({"context":"api", "state":"PENDING","targetUrl":url}),
        )
        .unwrap();
        assert_eq!(
            pending,
            json!({"name":"api","status":"PENDING","conclusion":"","url":url})
        );
        for bad in [
            "https://github.com/o/other/actions/runs/1",
            "https://other.test/x",
            &format!("{url}?secret=1"),
        ] {
            let item = check("o/r", &json!({"name":"GH_TOKEN=value","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":bad})).unwrap();
            assert_eq!(
                item,
                json!({"name":"","status":"COMPLETED","conclusion":"FAILURE","url":""})
            );
        }
        assert_eq!(
            check("o/r", &json!({"name":"untested","status":"COMPLETED"})),
            Err(READ)
        );
    }

    #[test]
    fn pr_fails_closed_for_mismatched_or_incomplete_evidence() {
        let head = "a".repeat(40);
        let mut response = json!({"data":{"repository":{"nameWithOwner":"o/r","pullRequest":{
            "number":7,"state":"OPEN","mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
            "headRefName":"fiture/auth","baseRefName":"main","headRefOid":head,"baseRefOid":"b".repeat(40),
            "isDraft":false,"isCrossRepository":false,"reviewDecision":null,"mergeCommit":null,
            "body":"untrusted","commits":{"nodes":[{"commit":{"oid":head,"statusCheckRollup":{
              "contexts":{"nodes":[{"context":"build","state":"SUCCESS"}],"pageInfo":{"hasNextPage":true}}
            }}}]}
        }}}});
        let result = pull_request("o/r", 7, &response).unwrap();
        assert_eq!(result["checkedHead"], head);
        assert_eq!(result["checksTruncated"], true);
        assert_eq!(result["reviewDecision"], "");
        assert_eq!(result["statusCheckRollup"][0]["conclusion"], "SUCCESS");
        assert!(result.get("body").is_none());
        assert_eq!(pull_request("other/r", 7, &response), Err(READ));
        assert_eq!(pull_request("o/r", 8, &response), Err(READ));
        let path = "/data/repository/pullRequest/commits/nodes/0/commit";
        response.pointer_mut(path).unwrap()["oid"] = json!("b".repeat(40));
        assert_eq!(pull_request("o/r", 7, &response), Err(READ));
        *response.pointer_mut(path).unwrap() = json!({"oid":head});
        assert_eq!(pull_request("o/r", 7, &response), Err(READ));
        response.pointer_mut(path).unwrap()["statusCheckRollup"] = Value::Null;
        let no_checks = pull_request("o/r", 7, &response).unwrap();
        assert_eq!(no_checks["statusCheckRollup"], json!([]));
        assert_eq!(no_checks["checksTruncated"], false);
    }

    #[test]
    fn actions_are_pinned_to_the_latest_attempt_per_workflow_and_event() {
        let head = "d".repeat(40);
        let run = |id, event: &str, number, attempt, result: &str| {
            json!({
                "id":id,"workflow_id":2,"event":event,"run_number":number,"run_attempt":attempt,
                "head_sha":head,"head_branch":"topic","status":"completed","conclusion":result
            })
        };
        let read = |rows: Vec<Value>| {
            latest_runs(
                "o/r",
                &head,
                "topic",
                &json!({"total_count":rows.len(),"workflow_runs":rows}),
            )
        };
        let mut startup = run(1, "push", 0, 1, "startup_failure");
        startup["workflow_id"] = json!(0);
        let mut pending = run(2, "pull_request", 9, 1, "success");
        pending["status"] = json!("queued");
        pending["conclusion"] = Value::Null;
        let success = run(3, "push", 10, 2, "success");
        let mut other = run(4, "push", 11, 1, "failure");
        other["head_branch"] = json!("other");
        let result = read(vec![
            other,
            success.clone(),
            run(3, "push", 10, 1, "failure"),
            run(5, "push", 8, 1, "failure"),
            pending,
            startup,
        ])
        .unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(result[0]["conclusion"], "startup_failure");
        assert_eq!(result[1]["status"], "queued");
        assert_eq!(result[2]["conclusion"], "success");
        assert_eq!(result[2]["attempt"], 2);
        assert_eq!(
            read(vec![success, run(3, "push", 10, 2, "failure")]),
            Err(READ)
        );
        assert_eq!(read(vec![run(1, "push", 8, 1, "unknown")]), Err(READ));
        assert_eq!(
            latest_runs(
                "o/r",
                &head,
                "topic",
                &json!({"total_count":1,"workflow_runs":[]})
            ),
            Err(READ)
        );
    }

    #[tokio::test]
    async fn refuses_indirect_object_stores() {
        use std::{fs, os::unix::fs::symlink};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let objects = root.join(".git/objects");
        fs::create_dir_all(objects.join("info")).unwrap();
        fs::create_dir_all(root.join(".git/refs")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        symlink(&root, objects.join("pack")).unwrap();
        assert_eq!(object_dir(&root).await, Err(UNSAFE));
        fs::remove_file(objects.join("pack")).unwrap();
        fs::create_dir(objects.join("pack")).unwrap();
        assert_eq!(object_dir(&root).await, Ok(objects.clone()));
        fs::write(objects.join("info/alternates"), "/unrelated/objects\n").unwrap();
        assert_eq!(object_dir(&root).await, Err(UNSAFE));
    }
}
