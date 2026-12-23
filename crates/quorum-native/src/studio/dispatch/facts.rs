//! What a run really left in the project, as the host sees it and never as
//! an agent tells it: its files with line counts, and the commits that were
//! made while it was running.
use super::*;
use crate::tools::git_bytes;
use std::{collections::BTreeMap, time::Duration};

const WAIT: Duration = Duration::from_secs(4);
const COMMITS: usize = 20;
const FILES: usize = 250;
const LISTED: usize = 12;
const OUTPUT: u64 = 1024 * 1024;
// Past this many changed lines the text counts as rewritten.
const EDITS: usize = 1000;

struct Status {
    // What the user can commit from the screen.
    paths: Vec<String>,
    protected: usize,
}

async fn status(root: &Path) -> Option<Status> {
    let args = ["status", "--porcelain=v1", "--no-renames", "-z", "--", "."];
    let (raw, truncated) = git_bytes(root, &args, OUTPUT).await.ok()?;
    if truncated {
        return None;
    }
    let (paths, protected): (Vec<_>, Vec<_>) = raw
        .split(|b| *b == 0)
        .filter_map(|row| row.get(3..))
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .partition(|path| crate::source::allowed(path));
    Some(Status {
        paths,
        protected: protected.len(),
    })
}

/// Tell the coordinator what a commit would contain. It has no Git tool, and
/// without a repository there is nothing to say.
pub(super) async fn survey(shared: &Shared, id: &str, root: &Path, run: &Value) -> Result<()> {
    if run["classic"] != true || run["mayEdit"] != true {
        return Ok(());
    }
    let Ok(Some(status)) = tokio::time::timeout(WAIT, status(root)).await else {
        return Ok(());
    };
    let listed = &status.paths[..status.paths.len().min(LISTED)];
    update(shared, id, |room| {
        room["nativeRun"]["uncommitted"] = json!({"count":status.paths.len(),"files":listed});
        Ok(())
    })
}

/// An empty string is a repository without a commit yet.
async fn head(root: &Path) -> String {
    let args = ["rev-parse", "--verify", "--quiet", "HEAD"];
    match git_bytes(root, &args, 128).await {
        Ok((raw, _)) => String::from_utf8_lossy(&raw).trim().to_owned(),
        Err(_) => String::new(),
    }
}

/// Remember what this attempt starts from. The files that were already
/// changed belong to the whole request and are counted once.
pub(super) async fn begin(shared: &Shared, id: &str, root: &Path, run: &Value) -> Result<()> {
    if run["classic"] != true || run["write"] != true {
        return Ok(());
    }
    let Some(status) = status(root).await else {
        return Ok(());
    };
    let head = head(root).await;
    update(shared, id, |room| {
        let run = &mut room["nativeRun"];
        if !run["preexisting"].is_number() {
            run["preexisting"] = json!(status.paths.len() + status.protected);
            run["startProtected"] = json!(status.protected);
        }
        run["startHead"] = json!(head);
        Ok(())
    })
}

/// Collect the facts of a run that is about to end. They only explain the
/// result, so an unreadable repository must never change or delay it.
pub(super) async fn record(shared: &Shared, id: &str) {
    let source = shared.lock().ok().and_then(|mut s| {
        let (main, store) = (s.project.clone(), s.file.clone());
        let room = find(&mut s.data, id).ok()?;
        let run = room["nativeRun"].clone();
        let changes: Vec<_> = room["nativeCheckpoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| run["batch"].is_string() && c["batch"] == run["batch"])
            .cloned()
            .collect();
        let matters = run["write"] == true || run["commitAsked"] == true;
        (run["classic"] == true && matters).then_some((main, store, run, changes))
    });
    let Some((main, store, run, changes)) = source else {
        return;
    };
    let Ok(facts) = tokio::time::timeout(WAIT, collect(&main, &store, &run, changes)).await else {
        return;
    };
    let _ = update(shared, id, |room| {
        if room["nativeRun"]["id"] == run["id"] {
            room["nativeRun"]["facts"] = facts;
        }
        Ok(())
    });
}

async fn collect(main: &Path, store: &Path, run: &Value, changes: Vec<Value>) -> Value {
    if run["write"] != true {
        return json!({"uncommitted":uncommitted(main).await});
    }
    if run["isolated"] == true {
        return copy_facts(main, store, run).await;
    }
    let root = run["selectedWorktree"].as_str().map_or(main, Path::new);
    let new = commits(root, run).await;
    let mut files = if new.is_empty() {
        BTreeMap::new()
    } else {
        // A commit moves HEAD, and the step has no checkpoint for it.
        let start = run["startHead"].as_str().unwrap_or_default();
        numstat(root, base(start), "HEAD").await
    };
    let stored = store.to_owned();
    if let Ok(own) = tokio::task::spawn_blocking(move || own_files(&stored, &changes)).await {
        files.extend(own);
    }
    let before = run["startProtected"].as_u64().unwrap_or_default();
    let now = status(root).await;
    let hidden = now
        .as_ref()
        .map_or(0, |s| (s.protected as u64).saturating_sub(before));
    json!({"files":rows(files),"hidden":hidden,"commits":merged(&run["facts"]["commits"], new),
        "uncommitted":now.map(|s| s.paths.len())})
}

async fn uncommitted(root: &Path) -> Option<usize> {
    status(root).await.map(|s| s.paths.len())
}

// The copy was sealed for its review. Before that, look at it as it is.
async fn copy_facts(main: &Path, store: &Path, run: &Value) -> Value {
    let tree = &run["worktree"];
    let sealed = match (tree["reviewTree"].as_str(), store.parent()) {
        (Some(id), _) => Some(id.to_owned()),
        (None, Some(data)) if tree.is_object() => isolation::seal(main, data, tree).await.ok(),
        _ => None,
    };
    let files = match (tree["base"].as_str(), sealed) {
        (Some(base), Some(sealed)) => numstat(main, base, &sealed).await,
        _ => BTreeMap::new(),
    };
    let (files, hidden): (BTreeMap<_, _>, BTreeMap<_, _>) = files
        .into_iter()
        .partition(|(path, _)| crate::source::allowed(path));
    let mut new = Vec::new();
    let mut left = None;
    if run["merge"]["changed"] == true {
        // A patch leaves the branch where it was.
        if run["merge"]["patched"] == true {
            left = uncommitted(main).await;
        } else if let Some(head) = run["merge"]["head"].as_str() {
            new = log(main, &["--max-count=1", head]).await;
        }
    }
    json!({"files":rows(files),"hidden":hidden.len(),"commits":merged(&run["facts"]["commits"], new),
        "uncommitted":left})
}

// Git's name for "nothing", used to compare with the first commit.
fn base(head: &str) -> &str {
    if head.is_empty() {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    } else {
        head
    }
}

async fn commits(root: &Path, run: &Value) -> Vec<Value> {
    let Some(start) = run["startHead"].as_str() else {
        return Vec::new();
    };
    let now = head(root).await;
    if now.is_empty() || now == start {
        return Vec::new();
    }
    let range = if start.is_empty() {
        "HEAD".to_owned()
    } else {
        format!("{start}..HEAD")
    };
    // A pull or another branch can bring in older work of other people.
    let since = format!("--since={}", run["startedAt"].as_str().unwrap_or_default());
    let max = format!("--max-count={COMMITS}");
    log(root, &[&max, &since, &range]).await
}

async fn log(root: &Path, select: &[&str]) -> Vec<Value> {
    let mut args = vec!["log", "--no-show-signature", "--format=%h%x00%s%x00"];
    args.extend_from_slice(select);
    args.push("--");
    let Ok((raw, _)) = git_bytes(root, &args, 64 * 1024).await else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    let fields: Vec<_> = text.split('\0').map(str::trim).collect();
    fields
        .chunks_exact(2)
        .map(|row| json!({"sha":row[0],"subject":row[1]}))
        .collect()
}

fn merged(earlier: &Value, mut new: Vec<Value>) -> Vec<Value> {
    for old in earlier.as_array().into_iter().flatten() {
        if !new.iter().any(|c| c["sha"] == old["sha"]) {
            new.push(old.clone());
        }
    }
    new.truncate(COMMITS);
    new
}

struct File {
    status: &'static str,
    lines: Option<(usize, usize)>,
}

fn rows(files: BTreeMap<String, File>) -> Vec<Value> {
    files
        .into_iter()
        .take(FILES)
        .map(|(path, file)| {
            let mut row = json!({"path":path,"status":file.status});
            if let Some((added, removed)) = file.lines {
                row["added"] = json!(added);
                row["removed"] = json!(removed);
            }
            row
        })
        .collect()
}

async fn numstat(root: &Path, base: &str, tree: &str) -> BTreeMap<String, File> {
    let read = async |format: &str| {
        let args = [
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            format,
            "-z",
            base,
            tree,
            "--",
        ];
        let (raw, truncated) = git_bytes(root, &args, OUTPUT).await.ok()?;
        (!truncated).then(|| String::from_utf8_lossy(&raw).into_owned())
    };
    let (Some(names), Some(counts)) = (read("--name-status").await, read("--numstat").await) else {
        return BTreeMap::new();
    };
    let mut files = BTreeMap::new();
    let mut fields = names.split_terminator('\0');
    while let (Some(kind), Some(path)) = (fields.next(), fields.next()) {
        let status = match kind {
            "A" => "A",
            "D" => "D",
            _ => "M",
        };
        files.insert(
            path.to_owned(),
            File {
                status,
                lines: None,
            },
        );
    }
    for row in counts.split_terminator('\0') {
        let mut parts = row.splitn(3, '\t');
        let mut count = || parts.next().and_then(|n| n.parse().ok());
        let (added, removed) = (count(), count());
        if let Some(file) = parts.next().and_then(|path| files.get_mut(path)) {
            file.lines = added.zip(removed);
        }
    }
    files
}

// Compare the first stored text of a file with the last one, so that several
// steps and attempts add up to what the user sees.
fn own_files(store: &Path, checkpoints: &[Value]) -> BTreeMap<String, File> {
    let mut texts: BTreeMap<String, (Option<String>, String)> = BTreeMap::new();
    let mut files = BTreeMap::new();
    // Newest first in the room, so walk back to the oldest text.
    for record in checkpoints {
        let changes = record["changes"].as_array().map_or(&[][..], Vec::as_slice);
        let mut open = Vec::new();
        for (index, change) in changes.iter().enumerate() {
            let Some(path) = change["path"].as_str() else {
                continue;
            };
            if change["undone"] == true || !crate::source::allowed(path) {
                continue;
            }
            open.push(index);
            let status = match change["kind"].as_str() {
                Some("add") => "A",
                Some("delete") => "D",
                _ => "M",
            };
            files
                .entry(path.to_owned())
                .and_modify(|f: &mut File| f.status = joined(status, f.status))
                .or_insert(File {
                    status,
                    lines: None,
                });
        }
        for (path, before, after) in undo::review_files(store, record, &open).unwrap_or_default() {
            texts
                .entry(path)
                .and_modify(|(first, _)| *first = Some(before.clone()))
                .or_insert((Some(before), after));
        }
    }
    for (path, (before, after)) in texts {
        if let (Some(file), Some(before)) = (files.get_mut(&path), before) {
            file.lines = Some(line_counts(&before, &after));
        }
    }
    files
}

fn joined(older: &'static str, newer: &'static str) -> &'static str {
    match (older, newer) {
        ("A", "M") => "A",
        ("D", "A") => "M",
        (_, newer) => newer,
    }
}

/// Added and removed lines, as a diff of both texts would count them.
fn line_counts(before: &str, after: &str) -> (usize, usize) {
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = after.split_inclusive('\n').collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);
    match distance(old, new) {
        Some(d) => (
            (d + new.len() - old.len()) / 2,
            (d + old.len() - new.len()) / 2,
        ),
        None => (new.len(), old.len()),
    }
}

// The length of the shortest edit script (Myers).
fn distance(old: &[&str], new: &[&str]) -> Option<usize> {
    let (n, m) = (old.len() as isize, new.len() as isize);
    let max = EDITS.min(old.len() + new.len()) as isize;
    let middle = max + 1;
    let mut furthest = vec![0isize; (2 * middle + 1) as usize];
    for d in 0..=max {
        for k in (-d..=d).step_by(2) {
            let at = (k + middle) as usize;
            let down = k == -d || k != d && furthest[at - 1] < furthest[at + 1];
            let mut x = if down {
                furthest[at + 1]
            } else {
                furthest[at - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            furthest[at] = x;
            if x >= n && y >= m {
                return Some(d as usize);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> (tempfile::TempDir, impl Fn(&[&str])) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let git = move |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            let mut git = std::process::Command::new("git");
            let done = git.current_dir(&root).args(who).args(args).output();
            assert!(done.unwrap().status.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first"]);
        (dir, git)
    }

    #[tokio::test]
    async fn the_repository_says_which_commits_a_run_made_and_what_is_left() {
        let (dir, git) = repository();
        let root = dir.path();
        let store = root.join("store.json");
        std::fs::write(root.join("a.txt"), "one\nthree\nfour\n").unwrap();
        std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
        let mut run = json!({"write":true,"startHead":head(root).await,"startProtected":0,
            "startedAt":"2020-01-01T00:00:00Z"});
        let facts = collect(root, &store, &run, vec![]).await;
        assert_eq!(facts["commits"], json!([]));
        assert_eq!(
            (&facts["uncommitted"], &facts["hidden"]),
            (&json!(1), &json!(1))
        );
        git(&["commit", "-qam", "second"]);
        let facts = collect(root, &store, &run, vec![]).await;
        assert_eq!(facts["commits"][0]["subject"], "second");
        assert_eq!(facts["uncommitted"], 0);
        let file = json!([{"path":"a.txt","status":"M","added":2,"removed":1}]);
        assert_eq!(facts["files"], file);
        // An answer has no files of its own, only something to commit.
        std::fs::write(root.join("b.txt"), "new\n").unwrap();
        run["write"] = json!(false);
        let facts = collect(root, &store, &run, vec![]).await;
        assert_eq!(facts, json!({"uncommitted":1}));
        let outside = tempfile::tempdir().unwrap();
        let facts = collect(outside.path(), &store, &run, vec![]).await;
        assert!(facts["uncommitted"].is_null());
    }

    #[test]
    fn line_counts_match_a_diff_and_stay_bounded() {
        let count = line_counts;
        assert_eq!(count("a\nb\nc\n", "a\nb\nc\n"), (0, 0));
        assert_eq!(count("", "a\nb\n"), (2, 0));
        assert_eq!(count("a\nb\n", ""), (0, 2));
        assert_eq!(count("a\nb\nc\n", "a\nx\nc\n"), (1, 1));
        assert_eq!(count("a\nb\nc\nd\n", "b\nc\nd\ne\nf\n"), (2, 1));
        // The last line lost its line break, so it is a different line.
        assert_eq!(count("a\nb\n", "a\nb"), (1, 1));
        let long = |c: &str| {
            (0..EDITS + 5)
                .map(|i| format!("{c}{i}\n"))
                .collect::<String>()
        };
        assert_eq!(count(&long("a"), &long("b")), (EDITS + 5, EDITS + 5));
    }

    #[test]
    fn a_status_covers_all_steps_that_touched_the_file() {
        assert_eq!(joined("A", "M"), "A");
        assert_eq!(joined("M", "D"), "D");
        assert_eq!(joined("D", "A"), "M");
    }

    #[test]
    fn earlier_attempts_keep_their_commits_once() {
        let old = json!([{"sha":"a","subject":"one"},{"sha":"b","subject":"two"}]);
        let all = merged(
            &old,
            vec![
                json!({"sha":"b","subject":"two"}),
                json!({"sha":"c","subject":"three"}),
            ],
        );
        let shas: Vec<_> = all.iter().map(|c| c["sha"].as_str().unwrap()).collect();
        assert_eq!(shas, ["b", "c", "a"]);
    }
}
