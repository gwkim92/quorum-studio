//! Merge only the pull request published by this turn. The approval covers
//! the same repository, topic, base commit, checks and Actions attempts.
use super::{
    Result, Value,
    git::valid_ref,
    github_read::{gh_json, repository_status, valid_oid},
    json,
    publish::verify_topic,
};
use std::path::Path;

const STALE: &str = "GH_MERGE_STALE";
const BLOCKED: &str = "GH_MERGE_BLOCKED";
const UNKNOWN: &str = "GH_MERGE_UNKNOWN";

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Topic {
    pub branch: String,
    pub head: String,
    pub base: String,
    pub pr: u64,
}

fn startup_failures(topic: &Topic, pr: &Value) -> Result<usize> {
    let runs = pr["runs"].as_array().ok_or(BLOCKED)?;
    let mut failures = 0;
    for run in runs {
        if run["headSha"] != topic.head || run["headBranch"] != topic.branch {
            return Err(STALE);
        }
        let workflow = run["workflowId"].as_u64().ok_or(BLOCKED)?;
        let number = run["number"].as_u64().ok_or(BLOCKED)?;
        if run["status"] != "completed"
            || run["id"].as_u64().is_none_or(|id| id == 0)
            || run["attempt"].as_u64().is_none_or(|attempt| attempt == 0)
            || run["event"].as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err(BLOCKED);
        }
        match run["conclusion"].as_str() {
            Some("success") if workflow > 0 && number > 0 => {}
            Some("startup_failure") => failures += 1,
            _ => return Err(BLOCKED),
        }
    }
    // A separate passing check (e.g. a preview) neither replaces nor
    // invalidates a missing workflow. Every non-start needs disclosure.
    Ok(failures)
}

pub(crate) fn inspect_status(repo: &str, topic: &Topic, status: &Value) -> Result<Value> {
    let pr = &status["pr"];
    let base_head = status["head"]
        .as_str()
        .filter(|sha| valid_oid(sha))
        .ok_or(STALE)?;
    if status["repo"] != repo
        || status["defaultBranch"] != topic.base
        || status["branch"] != topic.base
        || pr["repo"] != repo
        || pr["number"] != topic.pr
        || pr["isCrossRepository"] != false
        || pr["baseRefName"] != topic.base
        || pr["baseRefOid"] != base_head
        || pr["headRefName"] != topic.branch
        || pr["headRefOid"] != topic.head
        || pr["checkedHead"] != topic.head
    {
        return Err(STALE);
    }
    if pr["state"] != "OPEN"
        || !pr["mergeCommit"].is_null()
        || pr["isDraft"] != false
        || pr["mergeable"] != "MERGEABLE"
        || pr["mergeStateStatus"] != "CLEAN"
        || !matches!(pr["reviewDecision"].as_str(), Some("" | "APPROVED"))
        || pr["checksTruncated"] != false
        || pr["runsTruncated"] != false
    {
        return Err(BLOCKED);
    }
    // An explicit empty rollup is disclosed for one-time approval with
    // local evidence. Missing or incomplete data never means zero checks.
    let checks = pr["statusCheckRollup"].as_array().ok_or(BLOCKED)?;
    if checks
        .iter()
        .any(|check| check["status"] != "COMPLETED" || check["conclusion"] != "SUCCESS")
    {
        return Err(BLOCKED);
    }
    let failures = startup_failures(topic, pr)?;
    Ok(json!({
        "repo": repo, "pr": topic.pr, "branch": topic.branch, "head": topic.head,
        "base": topic.base, "baseHead": base_head, "checks": checks.len(),
        "startupFailures": failures, "evidence": status
    }))
}

pub(crate) async fn inspect_merge(
    root: &Path,
    account: &str,
    repo: &str,
    topic: &Topic,
) -> Result<Value> {
    if !valid_ref(&topic.branch)
        || !valid_ref(&topic.base)
        || matches!(topic.branch.as_str(), "HEAD" | "main" | "master")
        || topic.branch.eq_ignore_ascii_case(&topic.base)
        || !valid_oid(&topic.head)
        || topic.pr == 0
    {
        return Err(STALE);
    }
    let status = repository_status(root, account, repo, "", Some(topic.pr)).await?;
    inspect_status(repo, topic, &status)
}

fn merged_sha(response: &Value) -> Result<&str> {
    match response["merged"].as_bool() {
        Some(true) => response["sha"]
            .as_str()
            .filter(|sha| valid_oid(sha))
            .ok_or(UNKNOWN),
        Some(false) => Err(BLOCKED),
        None => Err(UNKNOWN),
    }
}

pub(crate) async fn merge_topic(
    root: &Path,
    account: &str,
    repo: &str,
    topic: &Topic,
    expected: &Value,
) -> Result<Value> {
    let mut current = inspect_merge(root, account, repo, topic).await?;
    if &current != expected {
        return Err(STALE);
    }
    current.as_object_mut().ok_or(STALE)?.remove("evidence");
    verify_topic(root, repo, &topic.branch, &topic.head).await?;
    // GitHub accepts a head SHA precondition only. Recheck the base above,
    // then issue a single ordinary merge. A lost response is not retryable.
    let response = gh_json(
        root,
        account,
        &[
            "api",
            &format!("repos/{repo}/pulls/{}/merge", topic.pr),
            "--method",
            "PUT",
            "-f",
            &format!("sha={}", topic.head),
            "-f",
            "merge_method=merge",
        ],
        UNKNOWN,
    )
    .await?;
    current["sha"] = json!(merged_sha(&response)?);
    current["merged"] = json!(true);
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "fixture/isolated";
    const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn ready() -> (Topic, Value) {
        let topic = Topic {
            branch: "fiture/local".into(),
            head: HEAD.into(),
            base: "main".into(),
            pr: 42,
        };
        let status = json!({
            "repo": REPO, "defaultBranch": "main", "branch": "main", "head": BASE,
            "pr": {
                "repo": REPO, "number": 42, "isCrossRepository": false,
                "baseRefName": "main", "baseRefOid": BASE, "headRefName": "fiture/local",
                "headRefOid": HEAD, "checkedHead": HEAD, "state": "OPEN", "mergeCommit": null,
                "isDraft": false, "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
                "reviewDecision": "", "checksTruncated": false, "runsTruncated": false, "runs": [],
                "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}]
            }
        });
        (topic, status)
    }

    #[test]
    fn pins_the_same_repo_pr_and_both_tips() {
        let (topic, status) = ready();
        let snapshot = inspect_status(REPO, &topic, &status).unwrap();
        assert_eq!(snapshot["baseHead"], BASE);
        assert_eq!(snapshot["checks"], 1);
        for (path, value) in [
            ("/repo", json!("other/project")),
            ("/defaultBranch", json!("release")),
            ("/branch", json!("release")),
            ("/head", json!(HEAD)),
            ("/pr/repo", json!("fork/isolated")),
            ("/pr/number", json!(41)),
            ("/pr/isCrossRepository", json!(true)),
            ("/pr/baseRefName", json!("release")),
            ("/pr/baseRefOid", json!(HEAD)),
            ("/pr/headRefName", json!("fiture/other")),
            ("/pr/headRefOid", json!(BASE)),
            ("/pr/checkedHead", json!(BASE)),
        ] {
            let mut changed = status.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert_eq!(inspect_status(REPO, &topic, &changed), Err(STALE), "{path}");
        }
    }

    #[test]
    fn distinguishes_explicit_zero_checks_from_incomplete_or_blocked_prs() {
        let (topic, mut status) = ready();
        status["pr"]["reviewDecision"] = json!("APPROVED");
        status["pr"]["statusCheckRollup"] = json!([]);
        assert_eq!(inspect_status(REPO, &topic, &status).unwrap()["checks"], 0);
        for (key, value) in [
            ("state", json!("CLOSED")),
            ("mergeCommit", json!({"oid": HEAD})),
            ("isDraft", json!(true)),
            ("mergeable", json!("UNKNOWN")),
            ("mergeStateStatus", json!("BLOCKED")),
            ("mergeStateStatus", json!("UNSTABLE")),
            ("reviewDecision", json!("REVIEW_REQUIRED")),
            ("reviewDecision", json!("CHANGES_REQUESTED")),
            ("reviewDecision", Value::Null),
            ("checksTruncated", json!(true)),
            ("runsTruncated", json!(true)),
            ("runs", Value::Null),
            ("statusCheckRollup", Value::Null),
            ("statusCheckRollup", json!([{"status":"PENDING"}])),
            (
                "statusCheckRollup",
                json!([{"status":"COMPLETED","conclusion":"FAILURE"}]),
            ),
        ] {
            let mut changed = status.clone();
            changed["pr"][key] = value;
            assert_eq!(
                inspect_status(REPO, &topic, &changed),
                Err(BLOCKED),
                "{key}"
            );
        }
    }

    #[test]
    fn startup_failures_need_fallback_even_alongside_passing_previews() {
        let (topic, mut status) = ready();
        let run = json!({
            "id": 101, "workflowId": 0, "number": 0, "attempt": 1, "event": "pull_request",
            "headBranch": topic.branch, "headSha": HEAD, "status": "completed",
            "conclusion": "startup_failure"
        });
        status["pr"]["runs"] = json!([run]);
        let preview = inspect_status(REPO, &topic, &status).unwrap();
        assert_eq!(preview["checks"], 1);
        assert_eq!(preview["startupFailures"], 1);
        status["pr"]["statusCheckRollup"][0]["conclusion"] = json!("FAILURE");
        assert_eq!(inspect_status(REPO, &topic, &status), Err(BLOCKED));
        status["pr"]["statusCheckRollup"] = json!([]);
        let approved = inspect_status(REPO, &topic, &status).unwrap();
        assert_eq!(approved["startupFailures"], 1);
        assert_eq!(approved["checks"], 0);
        for key in ["id", "attempt"] {
            let mut changed = status.clone();
            changed["pr"]["runs"][0][key] = json!(102);
            assert_ne!(inspect_status(REPO, &topic, &changed).unwrap(), approved);
        }
        let mut passed = run.clone();
        passed["id"] = json!(102);
        passed["workflowId"] = json!(9);
        passed["number"] = json!(1);
        passed["conclusion"] = json!("success");
        status["pr"]["runs"] = json!([run, passed]);
        assert_eq!(
            inspect_status(REPO, &topic, &status).unwrap()["startupFailures"],
            1
        );
        status["pr"]["runs"][1]["conclusion"] = json!("failure");
        assert_eq!(inspect_status(REPO, &topic, &status), Err(BLOCKED));
        status["pr"]["runs"] = json!([passed]);
        assert_eq!(
            inspect_status(REPO, &topic, &status).unwrap()["startupFailures"],
            0
        );
        for (key, value) in [
            ("status", json!("queued")),
            ("conclusion", json!("failure")),
            ("conclusion", json!("timed_out")),
            ("conclusion", json!("unknown")),
            ("id", Value::Null),
        ] {
            let mut changed = status.clone();
            changed["pr"]["runs"][0][key] = value;
            assert_eq!(inspect_status(REPO, &topic, &changed), Err(BLOCKED));
        }
        status["pr"]["runs"][0]["headSha"] = json!(BASE);
        assert_eq!(inspect_status(REPO, &topic, &status), Err(STALE));
    }

    #[test]
    fn only_a_confirmed_merge_with_a_full_oid_is_successful() {
        assert_eq!(merged_sha(&json!({"merged":true,"sha":HEAD})), Ok(HEAD));
        assert_eq!(merged_sha(&json!({"merged":false})), Err(BLOCKED));
        assert_eq!(merged_sha(&json!({"sha":HEAD})), Err(UNKNOWN));
        assert_eq!(
            merged_sha(&json!({"merged":true,"sha":"abcd"})),
            Err(UNKNOWN)
        );
    }
}
