//! A live delivery grant pins a repository and an account. Resolve the
//! requested local branch independently of the checkout used for the turn.
use super::{
    super::{
        github_origin,
        github_read::{gh_json, network_git, object_dir, valid_oid},
        rooms::contains_credential,
    },
    Path, Result, Value, accounts, exec, git, json, valid_ref, write_git,
};

const PR_ERROR: &str = "GH_CREATE_AFTER_PUSH";
const NO_REF: &str = "0000000000000000000000000000000000000000";
const HOOK_ERROR: &str = "GH_PRE_PUSH";

struct Topic<'a> {
    root: &'a Path,
    account: &'a str,
    repo: &'a str,
    branch: &'a str,
    head: &'a str,
}

#[derive(Clone, Copy)]
enum PushMode {
    BranchOnly,
    Publish { draft: bool },
}

fn valid_branch(name: &str) -> bool {
    valid_ref(name)
        && !name.eq_ignore_ascii_case("HEAD")
        && !name.starts_with("refs/")
        && !contains_credential(name)
}

pub(crate) async fn verify_topic(root: &Path, repo: &str, branch: &str, head: &str) -> Result<()> {
    if !valid_branch(branch) || !branch.contains('/') || !valid_oid(head) {
        return Err("GH_BRANCH");
    }
    if contains_credential(repo) || github_origin(root).await? != repo {
        return Err("GH_REMOTE");
    }
    let reference = format!("refs/heads/{branch}");
    let tip = git(
        root,
        &[
            "--no-replace-objects",
            "for-each-ref",
            "--count=1",
            "--format=%(refname):%(objecttype):%(symref):%(objectname)",
            &reference,
        ],
    )
    .await?;
    // Reject a symbolic alias, tag, prefix match or stale short SHA.
    if tip != format!("{reference}:commit::{head}") {
        return Err("STALE_RUN");
    }
    Ok(())
}

fn checkout_for<'a>(records: &'a str, reference: &str, head: &str) -> Result<&'a str> {
    let mut checkout = None;
    for record in records.split("\0\0") {
        let field = |key: &str| record.split('\0').find_map(|line| line.strip_prefix(key));
        if field("branch ") == Some(reference) {
            if checkout.is_some() || field("HEAD ") != Some(head) || field("prunable").is_some() {
                return Err("GH_BRANCH");
            }
            checkout = Some(field("worktree ").ok_or("GH_BRANCH")?);
        }
    }
    checkout.ok_or("GH_BRANCH")
}

impl Topic<'_> {
    fn validate_branch(&self, base: &str) -> Result<()> {
        if !accounts::valid_gh(self.account) {
            return Err("GH_ACCOUNT");
        }
        if !valid_branch(self.branch)
            || !self.branch.contains('/')
            || self.branch.eq_ignore_ascii_case(base)
            || !base.is_empty() && !valid_branch(base)
        {
            return Err("GH_BRANCH");
        }
        if !valid_oid(self.head) {
            return Err("INVALID_INPUT");
        }
        Ok(())
    }

    fn validate(&self, base: &str, title: &str, body: &str) -> Result<()> {
        self.validate_branch(base)?;
        if title.is_empty()
            || title.chars().count() > 160
            || title.chars().any(char::is_control)
            || body.chars().count() > 8000
            || body.contains('\0')
            || contains_credential(title)
            || contains_credential(body)
        {
            return Err("INVALID_INPUT");
        }
        Ok(())
    }

    async fn verify(&self) -> Result<()> {
        verify_topic(self.root, self.repo, self.branch, self.head).await
    }

    fn target<'a>(&self, refs: &'a str, base: &'a str) -> Result<(&'a str, &'a str)> {
        let mut default = None;
        let mut base_exists = false;
        let mut previous = NO_REF;
        for line in refs.lines() {
            let (value, name) = line.split_once('\t').ok_or("GH_REMOTE")?;
            if name == "HEAD" && value.starts_with("ref: ") {
                default = value
                    .strip_prefix("ref: refs/heads/")
                    .filter(|s| valid_branch(s));
            } else if !valid_oid(value) {
                return Err("GH_REMOTE");
            } else if let Some(name) = name.strip_prefix("refs/heads/") {
                base_exists |= name == base;
                if name == self.branch {
                    if previous != NO_REF {
                        return Err("GH_REMOTE");
                    }
                    previous = value;
                }
            }
        }
        let default = default.ok_or("GH_REMOTE")?;
        if self.branch.eq_ignore_ascii_case(default)
            || !base.is_empty() && base != default && !base_exists
        {
            return Err("GH_BRANCH");
        }
        Ok((if base.is_empty() { default } else { base }, previous))
    }

    async fn pre_push(&self, previous: &str) -> Result<()> {
        let reference = format!("refs/heads/{}", self.branch);
        let records = git(self.root, &["worktree", "list", "--porcelain", "-z"]).await?;
        let checkout = checkout_for(&records, &reference, self.head)?;
        let checkout = Path::new(checkout);
        // A linked checkout must point back to this repository, not just
        // report the same branch name or origin in its .git file.
        if checkout != self.root
            && (object_dir(checkout).await? != object_dir(self.root).await?
                || github_origin(checkout).await? != self.repo)
        {
            return Err("GH_BRANCH");
        }
        if git(checkout, &["symbolic-ref", "--quiet", "HEAD"]).await? != reference {
            return Err("GH_BRANCH");
        }
        let url = git(
            checkout,
            &["remote", "get-url", "--push", "--all", "origin"],
        )
        .await?;
        if super::github_repo(&url) != Some(self.repo) {
            return Err("GH_REMOTE");
        }
        self.verify().await?;
        let home = tempfile::tempdir().map_err(|_| HOOK_ERROR)?;
        let input = home.path().join("refs");
        std::fs::write(
            &input,
            format!("{reference} {} {reference} {previous}\n", self.head),
        )
        .map_err(|_| HOOK_ERROR)?;
        // Use Git's own hook resolution (including relative core.hooksPath).
        // Do not use write_git here: that deliberately disables hooks.
        let mut cmd = super::command("git")?;
        cmd.env("HOME", home.path())
            .env("GH_CONFIG_DIR", home.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        let input = format!("--to-stdin={}", input.to_str().ok_or(HOOK_ERROR)?);
        exec(
            checkout,
            cmd,
            &[
                "hook",
                "run",
                "--ignore-missing",
                &input,
                "pre-push",
                "--",
                "origin",
                &url,
            ],
            HOOK_ERROR,
        )
        .await?;
        Ok(())
    }

    async fn network(&self, args: &[&str], push: bool) -> Result<String> {
        // Each authenticated operation has fresh metadata. In particular the
        // project hook never runs while the bare push repository exists.
        let temp = tempfile::tempdir().map_err(|_| "GH_PUSH")?;
        let bare = temp.path();
        let mut cmd = network_git(self.root, self.account).await?;
        cmd.env("HOME", bare).env("GH_CONFIG_DIR", bare);
        exec(
            bare,
            write_git()?,
            &["init", "--bare", "--template="],
            "GH_PUSH",
        )
        .await?;
        if push {
            cmd.env("GIT_OBJECT_DIRECTORY", object_dir(self.root).await?);
            self.verify().await?;
        }
        exec(bare, cmd, args, if push { "GH_PUSH" } else { "GH_REMOTE" }).await
    }

    async fn push(&self, base: &str, mode: PushMode) -> Result<(String, bool, Option<u64>)> {
        let url = format!("https://github.com/{}.git", self.repo);
        let destination = format!("refs/heads/{}", self.branch);
        let base_ref = format!("refs/heads/{base}");
        let mut args = vec!["ls-remote", "--symref", &url, "HEAD", &destination];
        if !base.is_empty() {
            args.push(&base_ref);
        }
        let refs = self.network(&args, false).await?;
        let (base, previous) = self.target(&refs, base)?;
        // A push also updates open PRs. Inspect every base for this head,
        // so approval for a draft cannot silently modify a ready PR.
        let prior = match mode {
            PushMode::BranchOnly => {
                self.require_unlinked().await?;
                None
            }
            PushMode::Publish { draft } => self
                .existing("GH_REMOTE")
                .await?
                .map(|pr| {
                    self.matching_pr(&pr, base, previous, draft)
                        .ok_or("GH_BRANCH")
                })
                .transpose()?,
        };
        let changed = previous != self.head;
        if changed {
            self.pre_push(previous).await?;
            if matches!(mode, PushMode::BranchOnly) {
                // An open PR may have appeared while the project hook ran.
                self.require_unlinked().await?;
            }
            self.network(
                &[
                    "push",
                    "--no-force",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    &url,
                    &format!("{}:{destination}", self.head),
                ],
                true,
            )
            .await?;
        } else {
            self.verify().await?;
        }
        Ok((base.to_owned(), changed, prior))
    }

    async fn existing(&self, error: &'static str) -> Result<Option<Value>> {
        let (owner, _) = self.repo.split_once('/').ok_or("GH_REMOTE")?;
        self.open_pull(&format!("head={owner}:{}", self.branch), error)
            .await
    }

    // A push can change a PR on either side of its diff.
    async fn require_unlinked(&self) -> Result<()> {
        if self.existing("GH_REMOTE").await?.is_some()
            || self
                .open_pull(&format!("base={}", self.branch), "GH_REMOTE")
                .await?
                .is_some()
        {
            return Err("GH_BRANCH");
        }
        Ok(())
    }

    async fn open_pull(&self, filter: &str, error: &'static str) -> Result<Option<Value>> {
        let rows = gh_json(
            self.root,
            self.account,
            &[
                "api",
                &format!("repos/{}/pulls", self.repo),
                "--method",
                "GET",
                "-f",
                "state=open",
                "-f",
                filter,
            ],
            error,
        )
        .await?;
        match rows.as_array().ok_or(error)?.as_slice() {
            [] => Ok(None),
            [row] => Ok(Some(row.clone())),
            _ => Err(error),
        }
    }

    async fn pull(
        &self,
        base: &str,
        title: &str,
        body: &str,
        draft: bool,
        prior: Option<u64>,
    ) -> Result<(Value, bool)> {
        let endpoint = format!("repos/{}/pulls", self.repo);
        if let Some(number) = prior {
            let pull = self.existing(PR_ERROR).await?.ok_or(PR_ERROR)?;
            if pull["number"] != number {
                return Err(PR_ERROR);
            }
            return Ok((pull, false));
        }
        self.verify().await?;
        // Use raw string fields for all user text. A typed field beginning
        // with @ would read a host file. Only the boolean is typed here.
        match gh_json(
            self.root,
            self.account,
            &[
                "api",
                &endpoint,
                "--method",
                "POST",
                "-f",
                &format!("head={}", self.branch),
                "-f",
                &format!("base={base}"),
                "-f",
                &format!("title={title}"),
                "-f",
                &format!("body={body}"),
                "-F",
                if draft { "draft=true" } else { "draft=false" },
            ],
            PR_ERROR,
        )
        .await
        {
            Ok(pull) => Ok((pull, true)),
            // A concurrent create or a lost response may already have opened it.
            Err(PR_ERROR) => self
                .existing(PR_ERROR)
                .await?
                .map(|p| (p, false))
                .ok_or(PR_ERROR),
            Err(error) => Err(error),
        }
    }

    fn matching_pr(&self, pull: &Value, base: &str, head: &str, draft: bool) -> Option<u64> {
        if head == NO_REF
            || pull["draft"] != draft
            || pull["state"] != "open"
            || pull["head"]["ref"] != self.branch
            || pull["head"]["sha"] != head
            || pull["base"]["ref"] != base
            || ["head", "base"].iter().any(|&key| {
                !pull[key]["repo"]["full_name"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(self.repo))
            })
        {
            return None;
        }
        pull["number"].as_u64().filter(|n| *n > 0)
    }

    fn report(
        &self,
        pull: &Value,
        base: &str,
        draft: bool,
        pushed: bool,
        created: bool,
    ) -> Result<Value> {
        let number = self
            .matching_pr(pull, base, self.head, draft)
            .ok_or(PR_ERROR)?;
        Ok(json!({
            "url":format!("https://github.com/{}/pull/{number}", self.repo),
            "number":number, "repo":self.repo, "branch":self.branch, "head":self.head,
            "base":base, "draft":draft, "pushed":pushed, "created":created,
        }))
    }
}

pub(crate) async fn push_topic(
    root: &Path,
    account: &str,
    repo: &str,
    branch: &str,
    head: &str,
    base: &str,
) -> Result<Value> {
    let topic = Topic {
        root,
        account,
        repo,
        branch,
        head,
    };
    if base.is_empty() {
        return Err("GH_BRANCH");
    }
    topic.validate_branch(base)?;
    topic.verify().await?;
    let (base, pushed, _) = topic.push(base, PushMode::BranchOnly).await?;
    Ok(json!({"repo":repo,"branch":branch,"head":head,"base":base,"pushed":pushed}))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn publish_topic(
    root: &Path,
    account: &str,
    repo: &str,
    branch: &str,
    head: &str,
    base: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<Value> {
    let topic = Topic {
        root,
        account,
        repo,
        branch,
        head,
    };
    let title = title.trim();
    topic.validate(base, title, body)?;
    topic.verify().await?;
    let (base, pushed, prior) = topic.push(base, PushMode::Publish { draft }).await?;
    let (pull, created) = topic.pull(&base, title, body, draft, prior).await?;
    topic.report(&pull, &base, draft, pushed, created)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    fn topic() -> Topic<'static> {
        Topic {
            root: Path::new("/unused"),
            account: "selected",
            repo: "org/repo",
            branch: "fiture/topic",
            head: HEAD,
        }
    }

    #[test]
    fn rejects_shared_branches_and_requires_full_commit_and_login() {
        for branch in [
            "main",
            "master",
            "dev",
            "dev-v2",
            "refs/heads/x",
            "+x/y",
            "x:y/z",
            "a/b.lock",
            "a//b",
        ] {
            assert_eq!(
                Topic { branch, ..topic() }.validate("main", "Fix", ""),
                Err("GH_BRANCH")
            );
        }
        assert_eq!(
            topic().validate("fiture/topic", "Fix", ""),
            Err("GH_BRANCH")
        );
        assert_eq!(
            Topic {
                account: "",
                ..topic()
            }
            .validate("", "Fix", ""),
            Err("GH_ACCOUNT")
        );
        assert_eq!(
            Topic {
                head: &HEAD[..8],
                ..topic()
            }
            .validate("", "Fix", ""),
            Err("INVALID_INPUT")
        );
        assert_eq!(topic().validate("main", "Fix", "@file"), Ok(()));
    }

    #[test]
    fn remote_head_is_authoritative_even_when_a_different_base_was_requested() {
        let refs =
            format!("ref: refs/heads/trunk\tHEAD\n{HEAD}\tHEAD\n{HEAD}\trefs/heads/fiture/topic");
        assert_eq!(topic().target(&refs, ""), Ok(("trunk", HEAD)));
        assert_eq!(topic().target(&refs, "unknown"), Err("GH_BRANCH"));
        assert_eq!(
            topic().target(&refs.replace("trunk", "fiture/topic"), "main"),
            Err("GH_BRANCH")
        );
        assert_eq!(
            topic().target(&refs.replace("fiture/topic", "fiture/other"), "trunk"),
            Ok(("trunk", NO_REF))
        );
        assert_eq!(topic().target("", "main"), Err("GH_REMOTE"));
    }

    #[test]
    fn only_the_exact_same_repository_and_head_can_reuse_a_pull_request() {
        let mut pull = json!({
            "number":42, "draft":false, "state":"open", "body":"private", "html_url":"https://untrusted/",
            "head":{"ref":"fiture/topic","sha":HEAD,"repo":{"full_name":"org/repo"}},
            "base":{"ref":"main","repo":{"full_name":"Org/Repo"}}
        });
        let out = topic().report(&pull, "main", false, false, false).unwrap();
        assert_eq!(out["url"], "https://github.com/org/repo/pull/42");
        assert_eq!(out["created"], false);
        assert!(out.get("body").is_none());
        assert_eq!(topic().matching_pr(&pull, "main", HEAD, true), None);
        assert_eq!(topic().matching_pr(&pull, "main", NO_REF, false), None);
        assert_eq!(
            topic().report(&pull, "main", true, false, true),
            Err(PR_ERROR)
        );
        assert_eq!(
            topic().report(&pull, "other", false, false, false),
            Err(PR_ERROR)
        );
        pull["head"]["repo"]["full_name"] = json!("fork/repo");
        assert_eq!(
            topic().report(&pull, "main", false, false, false),
            Err(PR_ERROR)
        );
        pull["head"]["repo"]["full_name"] = json!("org/repo");
        pull["head"]["sha"] = json!("stale");
        assert_eq!(
            topic().report(&pull, "main", false, false, false),
            Err(PR_ERROR)
        );
    }

    #[test]
    fn selects_only_the_unique_live_checkout_of_the_topic_commit() {
        let reference = "refs/heads/fiture/topic";
        let linked = format!("worktree /linked checkout\0HEAD {HEAD}\0branch {reference}\0\0");
        let rows = format!("worktree /project\0HEAD {HEAD}\0branch refs/heads/main\0\0{linked}");
        assert_eq!(checkout_for(&rows, reference, HEAD), Ok("/linked checkout"));
        assert_eq!(checkout_for(&rows, reference, NO_REF), Err("GH_BRANCH"));
        assert_eq!(
            checkout_for(&format!("{rows}{linked}"), reference, HEAD),
            Err("GH_BRANCH")
        );
        assert_eq!(
            checkout_for(
                &rows.replace(
                    "branch refs/heads/fiture",
                    "prunable\0branch refs/heads/fiture"
                ),
                reference,
                HEAD
            ),
            Err("GH_BRANCH")
        );
    }

    #[tokio::test]
    async fn relative_pre_push_hook_gets_advertised_oid_and_can_veto_without_any_token() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for args in [
            &["init", "--template=", "--initial-branch=fiture/topic"][..],
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "fixture",
            ],
            &["remote", "add", "origin", "git@github.com:org/repo.git"],
            &["config", "core.hooksPath", ".githooks"],
        ] {
            exec(&root, write_git().unwrap(), args, "GIT")
                .await
                .unwrap();
        }
        let head = git(&root, &["rev-parse", "HEAD"]).await.unwrap();
        let topic = Topic {
            root: &root,
            head: &head,
            ..topic()
        };
        fs::create_dir(root.join(".githooks")).unwrap();
        let hook = root.join(".githooks/pre-push");
        fs::write(
            &hook,
            r#"#!/bin/sh
set -e
test -z "$GH_TOKEN$GITHUB_TOKEN$SSH_AUTH_SOCK"
test "$HOME" = "$GH_CONFIG_DIR"
test "$1" = origin
test "$2" = git@github.com:org/repo.git
read -r line
printf '%s' "$line" > called
test ! -f refuse
"#,
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
        topic.pre_push(HEAD).await.unwrap();
        let reference = "refs/heads/fiture/topic";
        assert_eq!(
            fs::read_to_string(root.join("called")).unwrap(),
            format!("{reference} {head} {reference} {HEAD}")
        );
        fs::write(root.join("refuse"), "").unwrap();
        assert_eq!(topic.pre_push(NO_REF).await, Err(HOOK_ERROR));
    }
}
