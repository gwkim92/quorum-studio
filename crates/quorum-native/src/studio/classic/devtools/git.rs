//! Derive all path choices from the granted checkout. A single exact, literal
//! path is required for a diff or restore, never a directory or a pathspec.
use super::{
    Result, Value,
    changes::{self, Entry, Other, entries, summary},
    code, json, nested,
};
use crate::{
    file_rule::{self, Known, Reason},
    git_call,
    projects::folder,
    refusal, tools, undo,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};

pub(super) const GIT: &str = "GIT";
const NOT_THE_ROOT: &str = "GIT_ROOT_REQUIRED";
const LIMIT: u64 = 4 * 1024 * 1024;

/// Complete on its own: the commands of a reviewer start with these as well.
pub(super) const OPTIONS: &[&str] = &[
    "--literal-pathspecs",
    "--no-optional-locks",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "submodule.recurse=false",
    "-c",
    "gc.auto=0",
    "-c",
    "maintenance.auto=false",
    "-c",
    "protocol.allow=never",
    "-c",
    "commit.gpgSign=false",
];

pub(super) async fn bytes(root: &Path, args: &[&str], limit: u64) -> Result<(Vec<u8>, bool)> {
    tools::git_bytes(root, &[OPTIONS, args].concat(), limit).await
}

/// A list that was cut off could hide a change.
pub(super) fn too_large() -> &'static str {
    let text = "변경 목록이 너무 커서 읽지 못했습니다. 터미널에서 Git 상태를 확인하세요.";
    refusal::explain("TOO_LARGE", text.into())
}

pub(super) async fn git(root: &Path, args: &[&str]) -> Result<String> {
    text(bytes(root, args, LIMIT).await?)
}

/// Asks a second time before a failure counts.
pub(super) async fn ask(root: &Path, args: &[&str]) -> Result<String> {
    text(git_call::ask(root, &[OPTIONS, args].concat(), LIMIT).await?)
}

fn text((data, truncated): (Vec<u8>, bool)) -> Result<String> {
    if truncated {
        return Err(too_large());
    }
    String::from_utf8(data)
        .map(|s| s.strip_suffix('\n').unwrap_or(&s).to_owned())
        .map_err(|_| GIT)
}

pub(super) async fn check(root: &Path) -> Result<()> {
    let checkout = root.to_owned();
    let (place, inside) = super::super::project_read(move || {
        folder::require(&checkout)?;
        let place = check_registration(&checkout);
        let inside = checkout.ancestors().any(|dir| dir.join(".git").exists());
        Ok((place, inside))
    })
    .await?;
    if place == Err(NOT_THE_ROOT) && !inside {
        let text = "Git 저장소가 아닌 폴더입니다. 저장소를 만들고 첫 커밋을 한 뒤 다시 시도하세요.";
        refusal::explain(NOT_THE_ROOT, text.into());
    }
    place?;
    let top = git(root, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top) != root {
        return Err(NOT_THE_ROOT);
    }
    let keys = git(root, &["config", "--name-only", "--list", "-z"]).await?;
    for key in keys.split_terminator('\0') {
        let key = key.to_ascii_lowercase();
        if key.starts_with("filter.")
            || key.ends_with(".driver")
            || key.ends_with(".mergeoptions")
            || key.starts_with("url.")
            || matches!(
                key.as_str(),
                "core.worktree"
                    | "core.sparsecheckout"
                    | "extensions.partialclone"
                    | "core.alternaterefscommand"
                    | "core.attributesfile"
                    | "core.sshcommand"
                    | "core.gitproxy"
            )
        {
            // The address inside such a name can hold a login.
            let name = if key.starts_with("url.") { "url" } else { &key };
            let text = format!(
                "이 저장소의 Git 설정은 앱에서 다룰 수 없습니다. 터미널에서 직접 진행하세요. 해당 설정: {name}"
            );
            return Err(refusal::explain("WORKTREE_UNSAFE", text));
        }
    }
    Ok(())
}

// A forged .git link or gitfile could redirect a restore or commit to the
// index and refs of an unrelated repository. Require both worktree links.
pub(super) fn check_registration(root: &Path) -> Result<()> {
    let marker = root.join(".git");
    let meta = marker.symlink_metadata().map_err(|_| NOT_THE_ROOT)?;
    if meta.is_dir() {
        return Ok(());
    }
    if !meta.is_file() {
        return Err("WORKTREE_UNSAFE");
    }
    let raw = quorum_files::read_bounded(&marker, 8192).map_err(|_| "WORKTREE_UNSAFE")?;
    let dir = raw
        .trim_end()
        .strip_prefix("gitdir: ")
        .ok_or("WORKTREE_UNSAFE")?;
    let dir = Path::new(dir);
    if !dir.is_absolute()
        || dir.canonicalize().ok().as_deref() != Some(dir)
        || dir.parent().and_then(Path::file_name) != Some(std::ffi::OsStr::new("worktrees"))
    {
        return Err("WORKTREE_UNSAFE");
    }
    let backlink =
        quorum_files::read_bounded(&dir.join("gitdir"), 8192).map_err(|_| "WORKTREE_UNSAFE")?;
    if Path::new(backlink.trim_end()) != marker {
        return Err("WORKTREE_UNSAFE");
    }
    Ok(())
}

/// Every changed path, including repositories inside the project with a slash
/// at their end.
pub(super) async fn raw_status(root: &Path) -> Result<String> {
    let mut raw = listed(root).await?;
    for folder in nested::changed(root).await? {
        raw.push_str(&format!(" M {folder}/\0"));
    }
    Ok(raw)
}

/// What one repository says about its own files.
pub(super) async fn listed(root: &Path) -> Result<String> {
    git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
            "--",
            ".",
        ],
    )
    .await
}

/// The files whose content is not in the last commit.
pub(crate) async fn unsaved_paths(root: &Path) -> Result<BTreeSet<String>> {
    check(root).await?;
    let raw = listed(root).await?;
    Ok(changes::rows(&raw)
        .map(|(_, path)| path.to_owned())
        .collect())
}

/// The changed files, each looked at on the disk once.
pub(super) async fn inspected<'a>(root: &Path, raw: &'a str) -> Result<Vec<Entry<'a>>> {
    inspected_since(root, "HEAD", raw).await
}

async fn inspected_since<'a>(root: &Path, base: &str, raw: &'a str) -> Result<Vec<Entry<'a>>> {
    // The last commit has nothing under the name of an untracked file.
    let tracked =
        changes::rows(raw).filter(|(status, path)| *status != "??" && !path.ends_with('/'));
    let tracked = tracked.map(|(_, path)| path).collect();
    let kept = file_rule::present(root, base, &tracked).await?;
    let known = Known::among(&kept);
    let start = |path: &str| u64::from_str_radix(kept.get(path)?.blob.get(..16)?, 16).ok();
    let found: Vec<_> = entries(raw, &known).collect();
    let (folder, text) = (root.to_owned(), raw.to_owned());
    let looked: Vec<_> = super::super::project_read(move || {
        let found = entries(&text, &known).map(|entry| entry.inspect(&folder));
        Ok(found.map(|entry| (entry.reason, entry.disk)).collect())
    })
    .await?;
    let mut seen = BTreeSet::new();
    Ok(found
        .into_iter()
        .zip(looked)
        .map(|(entry, (reason, disk))| Entry {
            reason,
            disk,
            base: start(entry.path),
            was: kept.get(entry.path).and_then(|kept| kept.program),
            ..entry
        })
        // A file that was only taken out of the index has a second row.
        .filter(|entry| seen.insert(entry.path))
        .collect())
}

/// Names the two sides of a file that has another name now. Git lists it as
/// one that is gone and one that is new. Without an answer from Git they stay
/// two files.
async fn renamed<'a>(root: &Path, mut found: Vec<Entry<'a>>) -> Vec<Entry<'a>> {
    const COMPARED: usize = 200;
    let gone = |entry: &&Entry<'_>| entry.plain() && entry.deleted() && entry.disk.is_none();
    let new = |entry: &&Entry<'_>| entry.plain() && entry.made() && entry.has_text();
    let mut gone: Vec<_> = found.iter().filter(gone).copied().collect();
    let new: Vec<_> = found.iter().filter(new).copied().collect();
    if gone.is_empty() || new.is_empty() || gone.len().max(new.len()) > COMPARED {
        return found;
    }
    let paths: Vec<_> = new.iter().map(|entry| entry.path).collect();
    let args = [&["hash-object", "--"], paths.as_slice()].concat();
    let Ok(now) = git(root, &args).await else {
        return found;
    };
    let now = now
        .lines()
        .map(|id| u64::from_str_radix(id.get(..16)?, 16).ok());
    let mut now: Vec<_> = now.zip(new).collect();
    let name = |path: &str| path.rsplit('/').next().map(str::to_owned);
    let mut pairs = Vec::new();
    // The one with the same name first, if several have this content.
    for named in [true, false] {
        gone.retain(|old| {
            let same = |(id, new): &(Option<u64>, Entry<'_>)| {
                id.is_some() && *id == old.base && (!named || name(new.path) == name(old.path))
            };
            let at = now.iter().position(same);
            if let Some(at) = at {
                pairs.push((old.path, now.swap_remove(at).1.path, true, None));
            }
            at.is_none()
        });
    }
    let new = now.into_iter().map(|(_, entry)| entry).collect();
    pairs.extend(edited(root, gone, new).await);
    for (old, new, same, lines) in pairs {
        let was = found.iter().find(|entry| entry.path == old);
        let was = was.and_then(|entry| entry.was);
        for entry in &mut found {
            if entry.path == new {
                entry.other = Some(Other { path: old, same });
                (entry.was, entry.lines) = (was, lines);
            } else if entry.path == old {
                entry.other = Some(Other { path: new, same });
            }
        }
    }
    found
}

/// An old name, the new one, whether the text is the same, and the lines that
/// are not.
type Pair<'a> = (&'a str, &'a str, bool, Option<(usize, usize)>);

/// The files that got another name and another text. Both texts have to be
/// read for that, so only a few files are looked at.
async fn edited<'a>(root: &Path, gone: Vec<Entry<'a>>, mut new: Vec<Entry<'a>>) -> Vec<Pair<'a>> {
    const READ: usize = 8;
    const TEXT: u64 = 256 * 1024;
    new.retain(|entry| entry.size() <= TEXT);
    if gone.is_empty() || gone.len() > READ || new.is_empty() || new.len() > 4 * READ {
        return Vec::new();
    }
    let mut before = Vec::new();
    for entry in &gone {
        let text = last_text(root, entry.path, TEXT).await;
        before.push(text.unwrap_or_default());
    }
    let (folder, names) = (
        root.to_owned(),
        new.iter().map(|entry| entry.path.to_owned()),
    );
    let names: Vec<_> = names.collect();
    let after = super::super::project_read(move || {
        let texts = names
            .iter()
            .map(|path| undo::changed_text(&folder, path, TEXT));
        Ok(texts.map(Result::unwrap_or_default).collect::<Vec<_>>())
    });
    let Ok(after) = after.await else {
        return Vec::new();
    };
    fn sides<'t>(files: &[Entry<'t>], texts: &'t [String]) -> Vec<undo::Side<'t>> {
        let files = files.iter().zip(texts);
        files
            .map(|(file, text)| (file.path, text.as_bytes()))
            .collect()
    }
    let (old, now) = (sides(&gone, &before), sides(&new, &after));
    let pairs = undo::renames(&old, &now).into_iter();
    let mut lines = undo::Lines::default();
    pairs
        .map(|(i, j, same)| {
            let lines = lines.between(old[i].1, now[j].1);
            (gone[i].path, new[j].path, same, lines)
        })
        .collect()
}

/// A folder on a disk without modes shows every file as a program, and Git
/// takes no notice then.
async fn without_modes(root: &Path, found: &mut [Entry<'_>]) {
    let told = |entry: &Entry<'_>| entry.another_mode().is_some() || entry.new_program();
    if found.iter().any(told) && !keeps_modes(root).await {
        for entry in found {
            (entry.was, entry.modeless) = (None, true);
        }
    }
}

pub(super) async fn keeps_modes(root: &Path) -> bool {
    let args = ["config", "--type=bool", "--get", "core.filemode"];
    !git(root, &args).await.is_ok_and(|keeps| keeps == "false")
}

/// How many lines a commit of each file adds and takes away. What takes long
/// to read stays without a number.
async fn counted(root: &Path, found: &mut [Entry<'_>]) {
    const TEXT: u64 = 512 * 1024;
    const ALL: u64 = 8 * 1024 * 1024;
    // Git reads both versions of a file for this, whatever their size.
    const TRACKED: u64 = 1024 * 1024;
    const AT_ONCE: usize = if cfg!(test) { 20 } else { 200 };
    let mut left = ALL;
    let new = found.iter().filter(|entry| {
        let small = entry.countable() && entry.size() <= TEXT.min(left);
        left -= if small { entry.size() } else { 0 };
        small
    });
    let new: Vec<_> = new.map(|entry| entry.path.to_owned()).collect();
    let folder = root.to_owned();
    let read = super::super::project_read(move || {
        let count = |path: String| {
            let text = undo::changed_text(&folder, &path, TEXT).ok()?;
            Some((path, (text.lines().count(), 0)))
        };
        Ok(new.into_iter().filter_map(count).collect::<HashMap<_, _>>())
    });
    // Only what changed is named. Git would open a file without a change too as
    // long as its index is not sure about it, also a very large one.
    let named = found.iter();
    let named = named.filter(|entry| !entry.untracked() && entry.size() <= TRACKED);
    let named: Vec<_> = named.map(|entry| entry.path).collect();
    let args = [
        "-c",
        // The same limit for the version in the last commit.
        "core.bigFileThreshold=1m",
        "diff",
        "--numstat",
        "-z",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--ignore-submodules=all",
        "HEAD",
        "--",
    ];
    let known = async {
        let mut known = String::new();
        for named in named.chunks(AT_ONCE) {
            let args = [&args[..], named].concat();
            known += &git(root, &args).await.unwrap_or_default();
        }
        known
    };
    let (new, known) = tokio::join!(read, known);
    let mut lines = new.unwrap_or_default();
    // Git writes a dash instead of the number of lines in what is no text.
    lines.extend(known.split_terminator('\0').filter_map(|row| {
        let mut cells = row.splitn(3, '\t');
        let (added, removed) = (cells.next()?.parse().ok()?, cells.next()?.parse().ok()?);
        Some((cells.next()?.to_owned(), (added, removed)))
    }));
    for entry in found.iter_mut().filter(|entry| entry.other.is_none()) {
        entry.lines = lines.get(entry.path).copied();
    }
}

/// The text that the last commit has under this name.
async fn last_text(root: &Path, path: &str, limit: u64) -> Result<String> {
    let blob = format!("HEAD:{path}");
    let (data, truncated) = bytes(root, &["cat-file", "blob", &blob], limit).await?;
    if truncated || data.contains(&0) {
        return Err(GIT);
    }
    String::from_utf8(data).map_err(|_| GIT)
}

fn worktrees(raw: &str, root: &Path, allowed: &[String]) -> Vec<Value> {
    raw.split("\0\0")
        .filter_map(|record| {
            let fields = record.split('\0').collect::<Vec<_>>();
            let get = |prefix: &str| fields.iter().find_map(|s| s.strip_prefix(prefix));
            let path = get("worktree ")?;
            if Path::new(path) != root && !allowed.iter().any(|v| v == path) {
                return None;
            }
            let branch = get("branch refs/heads/").unwrap_or(if fields.contains(&"detached") {
                "detached"
            } else {
                ""
            });
            let head = get("HEAD ")
                .unwrap_or_default()
                .chars()
                .take(12)
                .collect::<String>();
            Some(json!({"path":path,"head":head,"main":Path::new(path)==root,"branch":branch}))
        })
        .collect()
}

async fn digest(root: &Path, raw: &str) -> Result<Value> {
    let head = git(root, &["rev-parse", "--verify", "HEAD"])
        .await
        .unwrap_or_default();
    let base = if head.is_empty() { "--cached" } else { "HEAD" };
    let (diff, _) = bytes(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--ignore-submodules=all",
            base,
            "--",
            ".",
        ],
        120_000,
    )
    .await?;
    let safe = raw
        .split_terminator('\0')
        .filter(|row| row.get(3..).is_some_and(code::allowed))
        .collect::<Vec<_>>()
        .join("\n");
    let hash = Sha256::new()
        .chain_update(safe)
        .chain_update("\n---\n")
        .chain_update(diff)
        .finalize();
    Ok(json!({"isGit":true,"head":head,"diffHash":&format!("{hash:x}")[..16]}))
}

pub(crate) async fn fingerprint(root: &Path) -> Result<Value> {
    match check(root).await {
        Ok(()) => digest(root, &raw_status(root).await?).await,
        Err(GIT | "CLI_MISSING" | NOT_THE_ROOT) => {
            Ok(json!({"isGit":false,"head":"","diffHash":""}))
        }
        Err(e) => Err(e),
    }
}

fn draft(files: &[Value], branch: &str) -> Value {
    let paths = files
        .iter()
        .filter_map(|f| f["path"].as_str())
        .collect::<Vec<_>>();
    let message = match paths.as_slice() {
        [] if branch.is_empty() || branch == "HEAD" => String::new(),
        [] => format!("Changes on {branch}"),
        [only] => format!("Update {only}"),
        _ => {
            let names = paths
                .iter()
                .take(3)
                .filter_map(|p| p.rsplit('/').next())
                .collect::<Vec<_>>()
                .join(", ");
            let rest = if paths.len() > 3 {
                format!(" (+{} more)", paths.len() - 3)
            } else {
                String::new()
            };
            format!("Update {names}{rest}")
        }
    };
    let body = if paths.is_empty() {
        String::new()
    } else {
        format!(
            "Changed files:\n- {}",
            paths[..paths.len().min(15)].join("\n- ")
        )
    };
    json!({"title":message,"message":message,"body":body})
}

pub(super) fn empty() -> Value {
    let mut view = summary(std::iter::empty());
    view.as_object_mut().unwrap().extend(
        json!({"isGit":false,"branch":"","worktrees":[],
        "head":"","diffHash":"","defaultBranch":"","hasRemote":false,"aheadCount":0,
        "ghAvailable":false,"draft":draft(&[],"")})
        .as_object()
        .unwrap()
        .clone(),
    );
    view
}

pub(super) async fn status(root: &Path, workflow: bool, data: Option<&Path>) -> Result<Value> {
    match check(root).await {
        Ok(()) => (),
        Err(GIT | "CLI_MISSING" | NOT_THE_ROOT) => return Ok(empty()),
        Err(e) => return Err(e),
    }
    let (raw, branch) = tokio::try_join!(raw_status(root), async {
        Ok::<_, &'static str>(
            git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
                .await
                .unwrap_or_else(|_| "HEAD".into()),
        )
    })?;
    let mut found = renamed(root, inspected(root, &raw).await?).await;
    without_modes(root, &mut found).await;
    if workflow {
        counted(root, &mut found).await;
    }
    let mut result = summary(found.into_iter());
    result["isGit"] = json!(true);
    // The rows carry stamps, and a commit takes them back.
    result["stamped"] = json!(true);
    // A commit can name this branch too, and then goes to no other one.
    result["checksBranch"] = json!(true);
    result["branch"] = json!(branch);
    if workflow {
        let (remotes, default_ref, upstream) = tokio::join!(
            git(root, &["remote"]),
            git(root, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
            git(root, &["rev-parse", "--abbrev-ref", "@{u}"])
        );
        let default = default_ref
            .as_deref()
            .ok()
            .and_then(|r| r.strip_prefix("refs/remotes/origin/"))
            .unwrap_or("main");
        let compare = upstream.as_deref().unwrap_or(default);
        result["defaultBranch"] = json!(default);
        result["hasRemote"] = json!(remotes?.lines().any(|r| r == "origin"));
        result["ghAvailable"] = json!(tools::locate("gh").is_ok());
        let ahead = if branch != "HEAD" && compare != branch && valid_ref(compare) {
            git(
                root,
                &[
                    "rev-list",
                    "--count",
                    "--end-of-options",
                    &format!("{compare}..HEAD"),
                    "--",
                ],
            )
            .await
            .ok()
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or_default()
        } else {
            0
        };
        result["aheadCount"] = json!(ahead);
        result["draft"] = draft(result["files"].as_array().ok_or(GIT)?, &branch);
        if result["hasChanges"] == false && branch != default && valid_ref(default) {
            if let Ok(log) = git(
                root,
                &[
                    "log",
                    "--oneline",
                    "--no-show-signature",
                    "-n",
                    "10",
                    "--end-of-options",
                    &format!("{default}..HEAD"),
                    "--",
                ],
            )
            .await
            {
                if !log.is_empty() {
                    result["draft"]["body"] = json!(format!(
                        "Commits:\n- {}",
                        log.lines().collect::<Vec<_>>().join("\n- ")
                    ));
                }
            }
        }
    } else {
        let (trees, fp) = tokio::try_join!(
            git(root, &["worktree", "list", "--porcelain", "-z"]),
            digest(root, &raw)
        )?;
        result["head"] = fp["head"].clone();
        result["diffHash"] = fp["diffHash"].clone();
        let allowed = data
            .map(|dir| crate::isolation::available(&trees, root, dir))
            .unwrap_or_default();
        result["worktrees"] = json!(worktrees(&trees, root, &allowed));
        for list in ["files", "leftOut"] {
            result[list].as_array_mut().ok_or(GIT)?.truncate(40);
        }
    }
    Ok(result)
}

pub(super) fn valid_ref(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 240
        && !branch.starts_with(['-', '/'])
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.ends_with(['.', '/'])
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        && branch
            .split('/')
            .all(|p| !p.starts_with('.') && !p.ends_with(".lock"))
}

pub(super) fn no_diff(path: &str, kind: &str) -> Value {
    json!({"path":path,"kind":kind,"content":"","truncated":false})
}

/// The change of one file since the last commit. `from` is the name that it
/// had before, or empty.
pub(super) async fn diff(root: &Path, path: &str, from: &str) -> Result<Value> {
    // Hidden whatever the history says. The rest is decided below.
    if !file_rule::readable(path, true) || !from.is_empty() && !file_rule::readable(from, true) {
        return Ok(no_diff(path, "denied"));
    }
    if path.ends_with('/') {
        return Ok(no_diff(path, "unavailable"));
    }
    check(root).await?;
    let status = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
            "--",
            path,
        ],
    )
    .await?;
    let rows = inspected(root, &status).await?;
    let entry = match rows.as_slice() {
        [] => return Ok(no_diff(path, "empty")),
        [entry] if entry.path == path => *entry,
        _ => return Ok(no_diff(path, "unavailable")),
    };
    let head = if git(root, &["rev-parse", "--verify", "HEAD"]).await.is_ok() {
        "HEAD"
    } else {
        "--cached"
    };
    let mut out = match from {
        "" => compared(root, entry, head).await?,
        from => beside(root, entry, from).await?,
    };
    // Read before the text: a file that changes in between looks older.
    out["stamp"] = entry.stamp();
    if from.is_empty() {
        tell_program(root, &entry, &mut out).await;
    }
    Ok(out)
}

/// The lines of a new file do not show that it can be run.
async fn tell_program(root: &Path, entry: &Entry<'_>, out: &mut Value) {
    if entry.new_program() && keeps_modes(root).await {
        out["program"] = json!(true);
    }
}

/// A new file beside the one that it was before it got this name.
async fn beside(root: &Path, entry: Entry<'_>, from: &str) -> Result<Value> {
    let path = entry.path;
    let gone = root.join(from).symlink_metadata().is_err();
    if !entry.made() || !gone || !entry.plain() {
        return compared(root, entry, "HEAD").await;
    }
    let known = Known::read(root, "HEAD", [from]).await?;
    if !file_rule::readable(from, known.has(from)) {
        return Ok(no_diff(path, "denied"));
    }
    let new = undo::changed_text(root, path, 512 * 1024);
    let (Ok(old), Ok(new)) = (last_text(root, from, 512 * 1024).await, new) else {
        return compared(root, entry, "HEAD").await;
    };
    let raw = undo::unified(path, Some(&old), Some(&new));
    let content: String = raw.chars().take(80_000).collect();
    Ok(json!({"path":path,"kind":"diff","truncated":content.len() < raw.len(),"content":content}))
}

/// What a private copy made of a file since `base`, the commit it started
/// from. An agent can commit there, so its last commit does not tell.
pub(super) async fn diff_since(root: &Path, base: &str, path: &str) -> Result<Value> {
    if !file_rule::readable(path, true) {
        return Ok(no_diff(path, "denied"));
    }
    // Git also takes a folder or another spelling of the path, and then shows
    // files that nobody asked about.
    let exact = |part: &str| !matches!(part, "" | "." | "..");
    if !path.split('/').all(exact) {
        return Ok(no_diff(path, "unavailable"));
    }
    check(root).await?;
    let earlier = git(root, &["ls-tree", "-z", base, "--", path]).await?;
    let earlier: Vec<_> = earlier.split_terminator('\0').collect();
    let folder = |meta: std::fs::Metadata| meta.is_dir();
    let folder = root.join(path).symlink_metadata().is_ok_and(folder);
    let status = match earlier.as_slice() {
        [] => "??",
        [row] if !folder && row.ends_with(&format!("\t{path}")) => {
            // A new file can also take the place of a folder.
            let file = row.split(' ').nth(1) == Some("blob");
            if file { " M" } else { "??" }
        }
        _ => return Ok(no_diff(path, "unavailable")),
    };
    let raw = format!("{status} {path}\0");
    match inspected_since(root, base, &raw).await?.as_slice() {
        [entry] => {
            let mut out = compared(root, *entry, base).await?;
            tell_program(root, entry, &mut out).await;
            Ok(out)
        }
        _ => Ok(no_diff(path, "unavailable")),
    }
}

/// The file as it is now beside its version in `base`.
async fn compared(root: &Path, entry: Entry<'_>, base: &str) -> Result<Value> {
    let path = entry.path;
    if matches!(
        entry.reason,
        Some(Reason::Secret | Reason::Foreign | Reason::Special)
    ) {
        return Ok(no_diff(path, "denied"));
    }
    // For a file that is only announced, the index has no content either.
    let (kind, raw, truncated) = if entry.untracked() || entry.status == " A" {
        let source = match root.join(path).read_link() {
            Ok(target) => target.to_string_lossy().into_owned(),
            Err(_) => match code::regular_size(root, path) {
                None | Some(524_289..) => return Ok(no_diff(path, "unavailable")),
                Some(_) => match undo::changed_text(root, path, 512 * 1024) {
                    Ok(source) => source,
                    Err(_) => return Ok(no_diff(path, "binary")),
                },
            },
        };
        let lines = source.lines().collect::<Vec<_>>();
        let mut raw = format!("--- /dev/null\n+++ b/{path}");
        if !lines.is_empty() {
            raw += &format!("\n@@ -0,0 +1,{} @@\n+{}", lines.len(), lines.join("\n+"));
        }
        ("new", raw, false)
    } else {
        let (data, truncated) = bytes(
            root,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--ignore-submodules=all",
                base,
                "--",
                path,
            ],
            80_000,
        )
        .await?;
        let raw = String::from_utf8_lossy(&data).into_owned();
        if raw
            .lines()
            .any(|s| s.starts_with("Binary files ") && s.ends_with(" differ"))
        {
            return Ok(no_diff(path, "binary"));
        }
        if raw.is_empty() {
            return Ok(no_diff(path, "empty"));
        }
        ("diff", raw, truncated)
    };
    let content = raw.chars().take(80_000).collect::<String>();
    Ok(
        json!({"path":path,"kind":kind,"content":content,"truncated":truncated||content.len()<raw.len()}),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        super::lab_tests::{Lab, commit},
        *,
    };
    #[test]
    fn a_git_marker_cannot_grant_an_unrelated_checkout() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let other = root.join("unrelated");
        std::fs::create_dir(&other).unwrap();
        let marker = root.join(".git");
        std::fs::write(&marker, format!("gitdir: {}", other.display())).unwrap();
        assert_eq!(check_registration(&root), Err("WORKTREE_UNSAFE"));
        let linked = root.join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::os::unix::fs::symlink(&other, linked.join(".git")).unwrap();
        assert_eq!(check_registration(&linked), Err("WORKTREE_UNSAFE"));
    }
    #[test]
    fn a_draft_names_the_first_files() {
        let raw = "MM src/test.rs\0 M a b\0?? c\0";
        let view = summary(entries(raw, &Known::default()));
        let draft = draft(view["files"].as_array().unwrap(), "main");
        assert_eq!(draft["title"], "Update test.rs, a b, c");
    }

    /// Three files that the rule judges by the history, and an ordinary one.
    const FILES: [&str; 4] = [".npmrc", ".mcp.json", "prod.tfvars", "notes.txt"];

    /// What the app says about these files: which a commit takes by itself,
    /// how the others are marked, the answer to picking each one, and whether
    /// their diff shows what is in them.
    async fn told(root: &Path) -> [[String; 4]; 4] {
        let raw = raw_status(root).await.unwrap();
        let entries = inspected(root, &raw).await.unwrap();
        let view = summary(entries.iter().copied());
        let find = |key: &str, path: &str| {
            let rows = view[key].as_array().unwrap();
            let mut rows = rows.iter().filter(|row| row["path"] == path);
            let row = rows.next().cloned();
            assert!(rows.next().is_none(), "{path} has two rows");
            row
        };
        let plain = changes::selection(entries.clone(), &json!({}));
        let plain: Vec<_> = plain.map_or(vec![], |(taken, _)| {
            taken.iter().map(|entry| entry.path.to_owned()).collect()
        });
        let mut diffs = Vec::new();
        for path in FILES {
            let shown = diff(root, path, "").await.unwrap();
            let text = shown["content"].as_str().unwrap().contains("token");
            diffs.push(if text {
                "shown".into()
            } else {
                code_of(&shown["kind"])
            });
        }
        [
            FILES.map(|path| {
                let taken = plain.iter().any(|name| name == path);
                assert_eq!(find("files", path).is_some(), taken, "{path}");
                if taken { "taken" } else { "waits" }.to_owned()
            }),
            FILES.map(|path| {
                let row = find("files", path).or(find("leftOut", path)).unwrap();
                code_of(&row["reason"])
            }),
            FILES.map(|path| {
                let picked = changes::selection(entries.clone(), &json!({"files":[path]}));
                picked.err().unwrap_or("ok").to_owned()
            }),
            diffs.try_into().unwrap(),
        ]
    }

    fn code_of(value: &Value) -> String {
        value.as_str().unwrap_or("-").to_owned()
    }

    fn row<'a>(view: &'a Value, path: &str) -> &'a Value {
        let rows = ["files", "leftOut"].map(|key| view[key].as_array().unwrap());
        let mut rows = rows.into_iter().flatten();
        rows.find(|row| row["path"] == path).unwrap()
    }

    #[tokio::test]
    async fn a_commit_refuses_a_file_that_changed_after_the_list_was_read() {
        let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", "one\n")]).await;
        lab.write(&[("a.txt", "two\n"), ("new.txt", "one\n")]);
        std::fs::remove_file(lab.project.join("b.txt")).unwrap();
        let picked = |view: &Value| {
            let files = ["a.txt", "b.txt", "new.txt"];
            let stamps = files.map(|path| row(view, path)["stamp"].clone());
            json!({"files":files,"stamps":stamps})
        };
        let told = async |body: &Value| {
            let raw = raw_status(&lab.project).await.unwrap();
            let entries = inspected(&lab.project, &raw).await.unwrap();
            let taken = async { changes::selection(entries, body).map(|(taken, _)| taken.len()) };
            refusal::scope(taken).await
        };
        let view = status(&lab.project, true, None).await.unwrap();
        let first = picked(&view);
        assert!((0..3).all(|at| first["stamps"][at].is_string()));
        assert_eq!(view["stamped"], true);
        assert_eq!(told(&first).await.unwrap(), 3);
        // The same size, and another file in the place of the first one.
        lab.write(&[("a.new", "owt\n")]);
        std::fs::rename(lab.project.join("a.new"), lab.project.join("a.txt")).unwrap();
        let (code, details) = told(&first).await.unwrap_err();
        assert_eq!(code, "STALE_RUN");
        assert!(refusal::sentence("", &details).ends_with("해당 파일: a.txt"));
        let again = picked(&status(&lab.project, true, None).await.unwrap());
        assert_eq!(told(&again).await.unwrap(), 3);
        // A page that says nothing about it is an older one.
        assert_eq!(told(&json!({"files":first["files"]})).await.unwrap(), 3);
        // The files stay as they are, and a commit would add other lines.
        lab.write(&[("a.txt", "one\n"), ("b.txt", "two\n")]);
        git(&lab.project, &["commit", "-qam", "second"])
            .await
            .unwrap();
        lab.write(&[("a.txt", "two\n")]);
        std::fs::remove_file(lab.project.join("b.txt")).unwrap();
        let last = picked(&status(&lab.project, true, None).await.unwrap());
        assert_eq!(told(&last).await.unwrap(), 3);
        git(&lab.project, &["reset", "-q", "--soft", "HEAD~1"])
            .await
            .unwrap();
        let (code, details) = told(&last).await.unwrap_err();
        assert_eq!(code, "STALE_RUN");
        assert!(refusal::sentence("", &details).ends_with("해당 파일: b.txt"));
    }

    #[tokio::test]
    async fn a_diff_says_which_state_of_the_file_it_shows() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = old.replace('5', "five");
        let lab = Lab::new(&[("a.txt", "one\n"), ("b.txt", old)]).await;
        lab.write(&[("a.txt", "two\n"), ("b-2.txt", &new)]);
        std::fs::remove_file(lab.project.join("b.txt")).unwrap();
        let view = status(&lab.project, true, None).await.unwrap();
        for (path, from) in [("a.txt", ""), ("b-2.txt", "b.txt"), ("b.txt", "")] {
            let shown = diff(&lab.project, path, from).await.unwrap();
            assert_eq!(shown["stamp"], row(&view, path)["stamp"], "{path}");
        }
        // The new name beside the old one shows only the line that is another.
        let new = row(&view, "b-2.txt");
        assert_eq!(
            (&new["renamedFrom"], &new["same"]),
            (&json!("b.txt"), &json!(false))
        );
        let shown = diff(&lab.project, "b-2.txt", "b.txt").await.unwrap();
        let text = shown["content"].as_str().unwrap();
        assert!(text.contains("\n-5\n+five\n"), "{text}");
        assert!(!text.contains("+1\n"), "{text}");
        assert_eq!(
            diff(&lab.project, "a.txt", ".env").await.unwrap()["kind"],
            "denied"
        );
    }

    #[tokio::test]
    async fn a_new_file_without_content_has_no_line_in_its_diff() {
        let lab = Lab::new(&[("a.txt", "one\n")]).await;
        lab.write(&[("blank.txt", ""), ("one.txt", "one\n")]);
        let content = async |path| diff(&lab.project, path, "").await.unwrap()["content"].clone();
        assert_eq!(content("blank.txt").await, "--- /dev/null\n+++ b/blank.txt");
        assert_eq!(
            content("one.txt").await,
            "--- /dev/null\n+++ b/one.txt\n@@ -0,0 +1,1 @@\n+one"
        );
    }

    #[tokio::test]
    async fn a_file_with_another_name_is_told_apart_from_a_new_one() {
        let (long, empty) = ("one\ntwo\nthree\n", "");
        let lab = Lab::new(&[
            ("lib/coupon.js", long),
            ("lib/a.js", long),
            ("lib/none.js", empty),
            ("lib/other.js", "other\n"),
        ])
        .await;
        for name in ["coupon", "a", "none", "other"] {
            std::fs::remove_file(lab.project.join(format!("lib/{name}.js"))).unwrap();
        }
        lab.write(&[
            ("src/rules.js", long),
            ("src/coupon.js", long),
            ("src/none.js", empty),
            ("src/other.js", "not the same\n"),
        ]);
        let view = status(&lab.project, true, None).await.unwrap();
        let to = |path: &str| row(&view, path)["renamedTo"].clone();
        let from = |path: &str| row(&view, path)["renamedFrom"].clone();
        assert_eq!(to("lib/coupon.js"), "src/coupon.js");
        assert_eq!(from("src/coupon.js"), "lib/coupon.js");
        assert_eq!(to("lib/a.js"), "src/rules.js");
        assert_eq!(from("src/rules.js"), "lib/a.js");
        assert_eq!(row(&view, "src/rules.js")["same"], true);
        for path in ["none", "other"] {
            assert!(to(&format!("lib/{path}.js")).is_null(), "{path}");
            assert!(from(&format!("src/{path}.js")).is_null(), "{path}");
        }
    }

    #[tokio::test]
    async fn a_file_that_became_a_program_is_in_another_state() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        let lab = Lab::new(&[("run.sh", "one\n"), ("a.txt", "one\n")]).await;
        let mode = |mode| {
            let path = lab.project.join("run.sh");
            std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
        };
        let look = async || {
            let view = status(&lab.project, true, None).await.unwrap();
            assert!(row(&view, "a.txt")["executable"].is_null());
            let row = row(&view, "run.sh");
            (row["executable"].clone(), row["stamp"].clone())
        };
        lab.write(&[("run.sh", "two\n"), ("a.txt", "two\n")]);
        let (told, before) = look().await;
        assert!(told.is_null());
        // The text and its time stay as they are.
        mode(0o755);
        let (told, after) = look().await;
        assert_eq!(told, true);
        assert_ne!(before, after);
        let raw = raw_status(&lab.project).await.unwrap();
        let entries = inspected(&lab.project, &raw).await.unwrap();
        let picked = json!({"files":["run.sh"],"stamps":[before]});
        assert_eq!(
            changes::selection(entries, &picked).err(),
            Some("STALE_RUN")
        );
        let shown = diff(&lab.project, "run.sh", "").await.unwrap();
        assert_eq!(shown["stamp"], after);
        // Git takes no notice of a mode here, and neither does a commit.
        git(&lab.project, &["config", "core.fileMode", "false"])
            .await
            .unwrap();
        assert!(look().await.0.is_null());
        git(&lab.project, &["config", "core.fileMode", "true"])
            .await
            .unwrap();
        commit(&lab.project).await;
        lab.write(&[("run.sh", "three\n"), ("a.txt", "three\n")]);
        assert!(look().await.0.is_null());
        mode(0o644);
        assert_eq!(look().await.0, false);
    }

    #[tokio::test]
    async fn a_new_file_that_can_be_run_says_so() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        let lab = Lab::new(&[("old.sh", "one\ntwo\nthree\n")]).await;
        lab.run(json!({"id":"a","batch":"a","classic":true,"mode":"discuss","status":"done","steps":[]}));
        let new = ["new.sh", "staged.sh", "plain.txt", "data.bin", "moved.sh"];
        lab.write(&new.map(|name| (name, if name == "data.bin" { "\0" } else { "new\n" })));
        std::fs::rename(lab.project.join("old.sh"), lab.project.join("moved.sh")).unwrap();
        for name in ["new.sh", "staged.sh", "data.bin", "moved.sh"] {
            let path = lab.project.join(name);
            std::fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
        }
        git(&lab.project, &["add", "staged.sh"]).await.unwrap();
        let told = async || {
            let mut told = Vec::new();
            let view = status(&lab.project, true, None).await.unwrap();
            for name in new {
                let shown = diff(&lab.project, name, "").await.unwrap();
                let row = row(&view, name);
                // A file with another name is no new one, only its mode is.
                let shown = name == "moved.sh" || shown["program"] == row["program"];
                told.push((row["program"] == true, row["executable"] == true, shown));
            }
            told
        };
        let (yes, no) = ((true, false, true), (false, false, true));
        assert_eq!(told().await, [yes, yes, no, yes, (false, true, true)]);
        // Git takes no notice of a mode here, and neither does a commit.
        let off = ["config", "core.fileMode", "false"];
        git(&lab.project, &off).await.unwrap();
        assert_eq!(told().await, [no; 5]);
    }

    #[tokio::test]
    async fn a_large_file_has_no_number_of_lines() {
        let large = "a line of a large file\n".repeat(50_000);
        let text = [
            ("*.txt", large.as_str()),
            ("gone.txt", &large),
            ("cut.txt", &large),
            ("b.txt", "one\n"),
        ];
        let lab = Lab::new(&text).await;
        // As many letters as before, so that Git has to compare the texts.
        lab.write(&[
            ("*.txt", &large.replacen("line", "LINE", 1)),
            ("cut.txt", "one\n"),
            ("b.txt", "one\ntwo\n"),
        ]);
        std::fs::remove_file(lab.project.join("gone.txt")).unwrap();
        let view = status(&lab.project, true, None).await.unwrap();
        let added = |path: &str| row(&view, path)["added"].as_u64();
        for path in ["*.txt", "gone.txt", "cut.txt"] {
            assert_eq!(added(path), None, "{path}");
        }
        // The name of the large one is no pattern.
        assert_eq!(added("b.txt"), Some(1));
    }

    #[tokio::test]
    async fn every_one_of_many_changed_files_has_its_number_of_lines() {
        let names: Vec<_> = (0..50).map(|i| format!("many/{i}.txt")).collect();
        let all = |text| -> Vec<_> { names.iter().map(|name| (name.as_str(), text)).collect() };
        let lab = Lab::new(&all("one\n")).await;
        lab.write(&all("one\ntwo\n"));
        let view = status(&lab.project, true, None).await.unwrap();
        for name in &names {
            assert_eq!(row(&view, name)["added"], 1, "{name}");
        }
    }

    #[tokio::test]
    async fn a_file_that_git_itself_moved_is_one_file_too() {
        let text = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = async || {
            let lab = Lab::new(&[("a.txt", text), ("b.txt", text), ("c.txt", "c\n")]).await;
            lab.run(
                json!({"id":"a","batch":"a","classic":true,"mode":"discuss","status":"done",
                "steps":[]}),
            );
            for args in [
                &["config", "user.name", "t"][..],
                &["config", "user.email", "t@localhost"],
                &["mv", "a.txt", "a-2.txt"],
                &["rm", "-q", "b.txt"],
            ] {
                git(&lab.project, args).await.unwrap();
            }
            // One that has another line as well, and only later in the index.
            lab.write(&[("a-2.txt", &text.replace('5', "five"))]);
            lab
        };
        let lab = new().await;
        let view = status(&lab.project, true, None).await.unwrap();
        assert_eq!(row(&view, "a-2.txt")["after"], "AM");
        assert_eq!(row(&view, "a-2.txt")["renamedFrom"], "a.txt");
        assert_eq!(row(&view, "a.txt")["renamedTo"], "a-2.txt");
        let shown = diff(&lab.project, "a-2.txt", "a.txt").await.unwrap();
        let shown = shown["content"].as_str().unwrap();
        assert!(shown.contains("\n-5\n+five\n") && !shown.contains("+1\n"));
        // Both names, or only one of them.
        let listed = async |lab: &Lab, args: &[&str]| git(&lab.project, args).await.unwrap();
        let show = ["show", "--format=", "--name-status", "--no-renames"];
        for (files, saved, rest) in [
            (
                &["a-2.txt", "a.txt"][..],
                "A\ta-2.txt\nD\ta.txt",
                "D  b.txt",
            ),
            (&["a-2.txt"], "A\ta-2.txt", "D  a.txt\nD  b.txt"),
            (&["a.txt"], "D\ta.txt", "AM a-2.txt\nD  b.txt"),
        ] {
            let lab = new().await;
            lab.post("git-commit", json!({"message":"Move","files":files}))
                .await
                .unwrap();
            assert_eq!(listed(&lab, &show).await, saved);
            let now = ["status", "--porcelain=v1", "--no-renames"];
            assert_eq!(listed(&lab, &now).await, rest);
        }
    }

    #[tokio::test]
    async fn the_list_says_how_many_lines_a_commit_changes() {
        let text = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let lab = Lab::new(&[("a.txt", "one\ntwo\n"), ("b.txt", text), ("c.txt", text)]).await;
        lab.write(&[
            ("a.txt", "one\n2\n3\n"),
            ("b-2.txt", &text.replace('5', "five")),
            ("new.txt", "one\ntwo\n"),
            ("staged.txt", "one\n"),
            ("data.bin", "\0\0"),
        ]);
        for name in ["b.txt", "c.txt"] {
            std::fs::remove_file(lab.project.join(name)).unwrap();
        }
        git(&lab.project, &["add", "staged.txt"]).await.unwrap();
        let view = status(&lab.project, true, None).await.unwrap();
        let lines = |path: &str| {
            let row = row(&view, path);
            (row["added"].as_u64(), row["removed"].as_u64())
        };
        assert_eq!(lines("a.txt"), (Some(2), Some(1)));
        assert_eq!(lines("new.txt"), (Some(2), Some(0)));
        assert_eq!(lines("staged.txt"), (Some(1), Some(0)));
        assert_eq!(lines("c.txt"), (Some(0), Some(9)));
        // The new name says what is another line, and the old one nothing.
        assert_eq!(lines("b-2.txt"), (Some(1), Some(1)));
        assert_eq!(lines("b.txt"), (None, None));
        assert_eq!(lines("data.bin"), (None, None));
    }

    #[tokio::test]
    async fn only_the_history_decides_whatever_the_index_says() {
        use crate::git_call::tests::{repository, run};
        type Step = (&'static str, fn(&Path));
        fn write(root: &Path, text: &str) {
            for name in FILES {
                std::fs::write(root.join(name), text).unwrap();
            }
        }
        fn remove(root: &Path) {
            for name in FILES {
                std::fs::remove_file(root.join(name)).unwrap();
            }
        }
        fn git_all(root: &Path, args: &[&str]) {
            run(root, &[args, &["--"], &FILES].concat());
        }
        let new: [Step; 5] = [
            ("??", |_| ()),
            (" A", |root| git_all(root, &["add", "--intent-to-add"])),
            ("A ", |root| git_all(root, &["add"])),
            ("AM", |root| {
                git_all(root, &["add"]);
                write(root, "token two\n");
            }),
            ("AD", |root| {
                git_all(root, &["add"]);
                remove(root);
            }),
        ];
        for commits in [false, true] {
            for (state, step) in new {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().canonicalize().unwrap();
                if commits {
                    repository(&root);
                } else {
                    run(&root, &["init", "-q", "-b", "main"]);
                }
                write(&root, "token one\n");
                step(&root);
                let gone = state == "AD";
                let raw = raw_status(&root).await.unwrap();
                assert!(changes::rows(&raw).all(|(found, _)| found == state));
                let own = if gone { "staged" } else { "automation" };
                let plain = if gone { "staged" } else { "-" };
                let picked = if gone { "COMMIT_UNSAFE" } else { "ok" };
                let secret = "COMMIT_SECRET";
                let expected = [
                    [
                        "waits",
                        "waits",
                        "waits",
                        if gone { "waits" } else { "taken" },
                    ],
                    ["secret", own, "secret", plain],
                    [secret, picked, secret, picked],
                ];
                let found = told(&root).await;
                assert_eq!(found[..3], expected, "{state:?}, commits: {commits}");
                assert_eq!([&found[3][0], &found[3][2]], ["denied"; 2], "{state:?}");
                if !gone {
                    assert_eq!([&found[3][1], &found[3][3]], ["shown"; 2], "{state:?}");
                }
            }
        }

        // What the last commit has is an ordinary file in every state.
        let known: [Step; 5] = [
            (" M", |_| ()),
            ("M ", |root| git_all(root, &["add"])),
            ("MM", |root| {
                git_all(root, &["add"]);
                write(root, "token three\n");
            }),
            (" D", remove),
            ("D ", |root| {
                git_all(root, &["rm", "-q", "--cached"]);
            }),
        ];
        for (state, step) in known {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            std::fs::create_dir_all(&root).unwrap();
            write(&root, "token one\n");
            repository(&root);
            write(&root, "token two\n");
            step(&root);
            let raw = raw_status(&root).await.unwrap();
            assert!(changes::rows(&raw).any(|(found, _)| found == state));
            // Only taken out of the index: a commit would bring it back.
            let staged = state == "D ";
            let mark = |plain| if staged { "staged" } else { plain };
            let expected = [
                [if staged { "waits" } else { "taken" }; 4],
                [mark("-"), mark("automation"), mark("-"), mark("-")],
                [if staged { "COMMIT_UNSAFE" } else { "ok" }; 4],
            ];
            let found = told(&root).await;
            assert_eq!(found[..3], expected, "{state:?}");
            assert_eq!(found[3], ["shown"; 4], "{state:?}");
        }
    }

    #[test]
    fn ref_names_and_worktrees_cannot_expand_the_grant() {
        assert!(valid_ref("fiture/my-branch"));
        for val in [
            "-f",
            "+HEAD",
            "refs/../a",
            "main:danger",
            "a.lock",
            "foo//bar",
            "a\nb",
        ] {
            assert!(!valid_ref(val));
        }
        let raw = "worktree /main\0branch refs/heads/main\0\0worktree /other\0detached\0\0";
        assert_eq!(worktrees(raw, Path::new("/main"), &[]).len(), 1);
        assert_eq!(
            worktrees(raw, Path::new("/main"), &["/other".into()])[1]["branch"],
            "detached"
        );
    }
}
