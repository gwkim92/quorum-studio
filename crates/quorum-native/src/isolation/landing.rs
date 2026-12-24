//! Bring the result of a private copy into the project, or the current
//! project into a copy. Both are one three-way merge between the state the
//! copy started from, the files as they are now and the result. The preview
//! runs the same check, so it never promises what publishing then refuses.
//! The user's staging area is neither read nor written.
use super::{
    arrival::{Advance, Tried},
    capture::{Capture, Owner},
    *,
};
use crate::{refusal, undo::Trouble};
use std::collections::{BTreeMap, BTreeSet};

/// The user keeps working while a result is published.
const ATTEMPTS: usize = 3;
const MAX_NAMED: usize = 100;
const MAX_SHOWN: usize = 20;
const MAX_LINES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Changed,
    Added,
    DeletedHere,
    DeletedInResult,
    Occupied,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::Added => "added",
            Self::DeletedHere => "deleted_here",
            Self::DeletedInResult => "deleted_in_result",
            Self::Occupied => "occupied",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Changed => "양쪽에서 수정함",
            Self::Added => "양쪽에서 새로 만듦",
            Self::DeletedHere => "프로젝트에서 삭제됨",
            Self::DeletedInResult => "작업에서 삭제함",
            Self::Occupied => "같은 이름의 파일이 이미 있음",
        }
    }
}

struct Clash {
    path: String,
    /// Where the combined tree has it. Git moves a file out of the way of a
    /// folder with the same name.
    kept: String,
    kind: Kind,
}

impl Clash {
    fn occupied(path: String) -> Self {
        Self {
            kept: path.clone(),
            path,
            kind: Kind::Occupied,
        }
    }

    fn row(&self) -> Value {
        json!({"path":self.path,"kind":self.kind.key(),"label":self.kind.label()})
    }
}

/// The combination of two sides that started from the same commit.
pub(super) struct Merged {
    tree: String,
    clashes: Vec<Clash>,
    /// Names the two sides between conflict markers.
    sides: [String; 2],
}

impl Merged {
    /// The combined tree, unless a person has to decide about a file.
    pub(super) fn settled(&self) -> Result<&str> {
        if self.clashes.is_empty() {
            return Ok(&self.tree);
        }
        Err(refusal::files(CONFLICT, self.clashes()))
    }

    /// The files that both sides changed differently.
    pub(super) fn clashes(&self) -> Vec<Value> {
        let named = self.clashes.iter().take(MAX_NAMED);
        named.map(Clash::row).collect()
    }
}

pub(super) async fn combined(git: Git<'_>, base: &str, now: &str, result: &str) -> Result<Merged> {
    once_more(|| joined(git, base, now, result)).await
}

async fn joined(git: Git<'_>, base: &str, now: &str, result: &str) -> Result<Merged> {
    let start = git.oid(&format!("{base}^{{tree}}")).await?;
    let settled = if now == start || now == result {
        Some(result)
    } else if result == start {
        Some(now)
    } else {
        None
    };
    if let Some(tree) = settled {
        return Ok(Merged {
            tree: tree.to_owned(),
            clashes: Vec::new(),
            sides: Default::default(),
        });
    }
    let mut sides = [String::new(), String::new()];
    for (side, tree) in sides.iter_mut().zip([now, result]) {
        *side = git
            .run(&["commit-tree", object(tree)?, "-p", base, "-m", "side"])
            .await?;
    }
    let (status, listed) = git
        .exec(
            &[
                "-c",
                "merge.conflictStyle=merge",
                "merge-tree",
                "--write-tree",
                "--no-messages",
                "-z",
                object(&sides[0])?,
                object(&sides[1])?,
            ],
            None,
        )
        .await?;
    if !matches!(status, 0 | 1) {
        return Err(FAILED);
    }
    let mut rows = listed.split('\0');
    let tree = object(rows.next().unwrap_or_default())?.to_owned();
    let clashes = clashes(rows.take_while(|row| !row.is_empty()), &sides);
    if clashes.is_empty() != (status == 0) {
        return Err(FAILED);
    }
    Ok(Merged {
        tree,
        clashes,
        sides,
    })
}

// "<mode> <object> <stage>\t<path>" for every side that has the file: 1 is
// the common start, 2 the project and 3 the result.
fn clashes<'a>(rows: impl Iterator<Item = &'a str>, sides: &[String; 2]) -> Vec<Clash> {
    let mut stages: BTreeMap<&str, [bool; 4]> = BTreeMap::new();
    for row in rows {
        let Some((entry, path)) = row.split_once('\t') else {
            continue;
        };
        let stage = entry.rsplit(' ').next().and_then(|n| n.parse().ok());
        if let Some(seen) = stage.and_then(|n: usize| stages.entry(path).or_default().get_mut(n)) {
            *seen = true;
        }
    }
    // "<path>~<side>", and a number behind it if that name is taken as well.
    let moved = |kept: &'a str| {
        let (path, side) = kept.rsplit_once('~')?;
        let side = side.split('_').next()?;
        sides.iter().any(|name| name == side).then_some(path)
    };
    stages
        .into_iter()
        .map(|(kept, stages)| Clash {
            path: moved(kept).unwrap_or(kept).to_owned(),
            kept: kept.to_owned(),
            kind: match stages {
                [_, false, here, there] if here != there && moved(kept).is_some() => Kind::Occupied,
                [_, false, true, true] => Kind::Added,
                [_, true, false, true] => Kind::DeletedHere,
                [_, true, true, false] => Kind::DeletedInResult,
                _ => Kind::Changed,
            },
        })
        .collect()
}

/// A new file must never replace one that the capture does not know: an
/// ignored file, a secret or one beyond the limits. Git itself overwrites
/// ignored files without a word.
async fn occupied(root: &Path, git: Git<'_>, from: &str, to: &str) -> Result<Vec<Clash>> {
    let changes = delta(git, from, to).await?;
    let removed: BTreeSet<_> = changes
        .iter()
        .filter(|change| change.status == 'D')
        .map(|change| change.path.to_lowercase())
        .collect();
    Ok(changes
        .into_iter()
        .filter(|change| change.added() && !vacant(root, &change.path, &removed))
        .map(|change| Clash::occupied(change.path))
        .collect())
}

/// The same, and files that the capture has only as they were, because there is
/// a link in their place now.
async fn in_the_way(root: &Path, git: Git<'_>, now: &Capture, to: &str) -> Result<Vec<Clash>> {
    let mut clashes = occupied(root, git, &now.tree, to).await?;
    let changes = delta(git, &now.tree, to).await?;
    let known = changes.into_iter().filter(|change| !change.added());
    clashes.extend(
        known
            .map(|change| change.path)
            .filter(|path| now.lacks(path))
            .map(Clash::occupied),
    );
    clashes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(clashes)
}

// The removed names are in lower case: a new spelling of the same name is one
// file on the usual macOS volume.
fn vacant(root: &Path, added: &str, removed: &BTreeSet<String>) -> bool {
    let mut name = String::new();
    for part in added.split('/') {
        if !name.is_empty() {
            name.push('/');
        }
        name.push_str(part);
        if removed.contains(&name.to_lowercase()) {
            return true;
        }
        match root.join(&name).symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return true,
            Ok(meta) if meta.is_dir() => {}
            _ => return false,
        }
    }
    emptied(root, added, removed)
}

/// A folder makes way for a file of its name once nothing else is left in it.
fn emptied(root: &Path, folder: &str, removed: &BTreeSet<String>) -> bool {
    let Ok(mut entries) = fs::read_dir(root.join(folder)) else {
        return false;
    };
    entries.all(|entry| {
        let Ok(entry) = entry else { return false };
        let Some(name) = entry.file_name().to_str().map(|n| format!("{folder}/{n}")) else {
            return false;
        };
        removed.contains(&name.to_lowercase())
            || entry.file_type().is_ok_and(|kind| kind.is_dir()) && emptied(root, &name, removed)
    })
}

/// The project as it is now and what the result would make of it.
struct Check {
    head: String,
    branch: Option<String>,
    now: Capture,
    merged: Merged,
}

/// What Git has to say before a file changes: the combined tree and what the
/// room keeps about it.
async fn plan(root: &Path, base: &str, review: &str) -> Result<(Check, String, Value)> {
    let git = Git::new(root);
    let found = check(root, base, review).await?;
    let next = found.merged.settled()?.to_owned();
    let merged = json!({"head":found.head,"patched":true,"retained":true,
        "changed":git.oid(&format!("{base}^{{tree}}")).await? != review,
        "combined":mixed(git, base, review, &next).await?});
    Ok((found, next, merged))
}

async fn check(root: &Path, base: &str, result: &str) -> Result<Check> {
    let git = Git::new(root);
    let (branch, head) = git.source().await?;
    let now = Capture::take(root, &head, Owner::User).await?;
    let mut merged = combined(git, base, &now.tree, result).await?;
    if merged.clashes.is_empty() {
        merged.clashes = in_the_way(root, git, &now, &merged.tree).await?;
    }
    Ok(Check {
        head,
        branch,
        now,
        merged,
    })
}

/// Publish the reviewed result. The files of the project take it over without
/// a commit, unless the user asked for commits and nothing speaks against one.
/// `about` says for whom, should the app end in between.
pub async fn merge(project: &Path, data: &Path, record: &Value, about: Value) -> Result<Landing> {
    let path = resume(project, data, record).await?;
    let base = object(string(record, "base")?)?;
    let review = object(string(record, "reviewTree").map_err(|_| REVIEW)?).map_err(|_| REVIEW)?;
    let present = Capture::take(&path, base, Owner::Run).await?;
    if present.tree != review {
        return Err(REVIEW);
    }
    let root = project.canonicalize().map_err(|_| CHANGED)?;
    let git = Git::new(&root);
    let mut uncommitted = Vec::new();
    if commits(record) {
        uncommitted = waiting(git, record, base, review).await?;
        if uncommitted.is_empty()
            && let Some(landing) = commit(&root, data, record, (base, review), &about).await?
        {
            return landing.recorded(data).await;
        }
    }
    let mut earlier = None;
    for _ in 0..ATTEMPTS {
        let (found, next, merged) = once_more(|| plan(&root, base, review)).await?;
        let changed = match patch(git, data, &found, &next, &about).await? {
            Ok(mut landing) => {
                landing.merged = merged;
                if !uncommitted.is_empty() {
                    landing.merged["uncommitted"] = json!(uncommitted);
                }
                return landing.recorded(data).await;
            }
            Err(Trouble::Changed(paths)) => paths,
            Err(trouble) => return Err(arrival::failed(trouble)),
        };
        // The same files again: another attempt would not help.
        if earlier.replace(found.now.tree.clone()) == Some(found.now.tree) {
            return Err(arrival::failed(Trouble::Changed(changed)));
        }
    }
    Err(CHANGED)
}

/// The user asked for commits, and the copy started from one.
fn commits(record: &Value) -> bool {
    record["commit"] == true && record["sourceHead"].is_null()
}

/// The files that a commit of this result has to wait for: the ordinary commit
/// asks about them as well.
async fn waiting(git: Git<'_>, record: &Value, base: &str, review: &str) -> Result<Vec<Value>> {
    let changes = delta(git, base, review).await?;
    Ok(undecided(&changes, &record["commitFiles"]))
}

/// Only the files change. Commit, branch and staging area stay.
async fn patch(
    git: Git<'_>,
    data: &Path,
    found: &Check,
    next: &str,
    about: &Value,
) -> Result<Tried<Landing>> {
    let now = &found.now;
    if next == now.tree {
        return Ok(Ok(Landing::nothing(git.cwd, Value::Null)));
    }
    let exchange = match arrival::stage(git, data, true, &now.tree, next).await? {
        Ok(exchange) => exchange,
        Err(trouble) => return Ok(Err(trouble)),
    };
    let changed = now.changed_since(git.cwd, &exchange).await?;
    if !changed.is_empty() {
        return Ok(Err(Trouble::Changed(changed)));
    }
    let mut about = about.clone();
    about["head"] = json!(found.head);
    Landing::new(git.cwd, exchange, None, about).await
}

/// Files of the result that also carry changes from elsewhere. Nobody has
/// reviewed these in their final form.
async fn mixed(git: Git<'_>, base: &str, review: &str, merged: &str) -> Result<Vec<String>> {
    let own: BTreeSet<_> = delta(git, base, review)
        .await?
        .into_iter()
        .map(|change| change.path)
        .collect();
    Ok(delta(git, review, merged)
        .await?
        .into_iter()
        .map(|change| change.path)
        .filter(|path| own.contains(path))
        .collect())
}

// None: the project moved to another branch or history, or an unsaved file is
// in the way. The result can still reach the files without a commit.
async fn commit(
    root: &Path,
    data: &Path,
    record: &Value,
    trees: (&str, &str),
    about: &Value,
) -> Result<Option<Landing>> {
    let (step, result) = match once_more(|| commit_plan(root, record, trees)).await? {
        Some((Some(step), result)) => (step, result),
        Some((None, result)) => return Ok(Some(Landing::nothing(root, result))),
        None => return Ok(None),
    };
    let mut landing = advance(Git::new(root), data, step, about.clone()).await?;
    if let Some(landing) = &mut landing {
        landing.merged = result;
    }
    Ok(landing)
}

/// The commit that the branch would move on to, unless it has everything.
async fn commit_plan(
    root: &Path,
    record: &Value,
    (base, review): (&str, &str),
) -> Result<Option<(Option<Advance>, Value)>> {
    let git = Git::new(root);
    let (branch, head) = git.source().await?;
    if branch.is_none()
        || branch.as_deref() != record["branch"].as_str()
        || !git.ancestor(base, &head).await?
        || git.flagged().await?
    {
        return Ok(None);
    }
    let done = |head: &str, changed: bool| json!({"head":head,"changed":changed,"retained":true});
    let draft = candidate(git, record, review).await?;
    if git.ancestor(&draft, &head).await? {
        return Ok(Some((None, done(&head, draft != base))));
    }
    let title = format!("Merge Quorum Native edit {}", string(record, "id")?);
    let next = match integrate(git, &head, &draft, &title).await {
        Err(CONFLICT) => return Ok(None),
        next => next?,
    };
    if !occupied(root, git, &head, &next).await?.is_empty() {
        return Ok(None);
    }
    let mut result = done(&next, true);
    let subject = git.run(&["log", "-1", "--format=%s", &next]).await?;
    result["commit"] = json!({"sha":next,"subject":subject});
    result["combined"] = json!(mixed(git, base, review, &next).await?);
    let step = Advance {
        branch,
        from: head,
        to: next,
    };
    Ok(Some((Some(step), result)))
}

pub(super) async fn integrate(
    git: Git<'_>,
    head: &str,
    draft: &str,
    title: &str,
) -> Result<String> {
    if git.ancestor(head, draft).await? {
        return Ok(draft.to_owned());
    }
    if git.ancestor(draft, head).await? {
        return Ok(head.to_owned());
    }
    let (status, merged) = git
        .exec(
            &["merge-tree", "--write-tree", "--no-messages", head, draft],
            None,
        )
        .await?;
    match status {
        0 => {}
        1 => return Err(CONFLICT),
        _ => return Err(FAILED),
    }
    let merged = object(merged.trim_end())?;
    let commit = git
        .run(&["commit-tree", merged, "-p", head, "-p", draft, "-m", title])
        .await?;
    Ok(object(&commit)?.to_owned())
}

/// Move a branch and the files with it. None: an unsaved change is in the way,
/// or somebody else was faster. Then the branch and the files are as before.
pub(super) async fn advance(
    git: Git<'_>,
    data: &Path,
    step: Advance,
    mut about: Value,
) -> Result<Option<Landing>> {
    if git.source().await? != (step.branch.clone(), step.from.clone()) {
        return Ok(None);
    }
    let exchange = match arrival::stage(git, data, true, &step.from, &step.to).await? {
        Ok(exchange) => exchange,
        Err(Trouble::Changed(_)) => return Ok(None),
        Err(trouble) => return Err(arrival::failed(trouble)),
    };
    if !step.clear(git).await? {
        return Ok(None);
    }
    about["head"] = json!(step.from);
    match Landing::new(git.cwd, exchange, Some(step), about).await? {
        Ok(landing) => Ok(Some(landing)),
        Err(Trouble::Changed(_)) => Ok(None),
        Err(trouble) => Err(arrival::failed(trouble)),
    }
}

/// Whether the result can be published right now, and what stands against it.
pub(crate) async fn preview(project: &Path, data: &Path, record: &Value) -> Result<Value> {
    let path = resume(project, data, record).await?;
    let base = object(string(record, "base")?)?;
    let own = Capture::take(&path, base, Owner::Run).await?;
    let root = project.canonicalize().map_err(|_| CHANGED)?;
    let found = check(&root, base, &own.tree).await?;
    let pending = found.merged.tree != found.now.tree;
    let edited = record["reviewTree"] != own.tree;
    let clashes = &found.merged.clashes;
    let names: Vec<_> = clashes.iter().take(MAX_NAMED).map(|c| &c.path).collect();
    let undecided = if commits(record) {
        waiting(Git::new(&root), record, base, &own.tree).await?
    } else {
        Vec::new()
    };
    Ok(
        json!({"worktreeBranch":format!("detached {}",string(record,"id")?),"mainBranch":found.branch,
        "dirtyMain":false,"dirtyWorktree":edited,"aheadCount":usize::from(pending),
        "canMerge":pending && !edited && clashes.is_empty(),"conflicts":names,
        "files":both_sides(Git::new(&root), &found.merged).await,"leftOut":own.left_out(),
        "undecided":undecided}),
    )
}

/// Both versions of each file in conflict, for a person to compare.
async fn both_sides(git: Git<'_>, merged: &Merged) -> Vec<Value> {
    let mut files = Vec::new();
    for (index, clash) in merged.clashes.iter().take(MAX_NAMED).enumerate() {
        let mut row = clash.row();
        if index < MAX_SHOWN && clash.kind != Kind::Occupied {
            let source = format!("{}:{}", merged.tree, clash.kept);
            // No text means a binary file, or one that Git cannot show.
            let text = git.run(&["cat-file", "blob", &source]).await.ok();
            let text = text.filter(|text| !text.contains('\0'));
            row["parts"] = json!(text.map(|text| parts(&text, clash.kind, &merged.sides)));
        }
        files.push(row);
    }
    files
}

// A deleted file has only one side left. Otherwise Git wrote both versions
// between markers that carry the exact names of the two sides.
fn parts(text: &str, kind: Kind, sides: &[String; 2]) -> Vec<Value> {
    let part = |line: usize, current: &[&str], result: &[&str]| {
        let cut = |lines: &[&str]| lines[..lines.len().min(MAX_LINES)].join("\n");
        json!({"line":line,"current":cut(current),"result":cut(result),
            "truncated":current.len().max(result.len()) > MAX_LINES})
    };
    let lines: Vec<_> = text.lines().collect();
    match kind {
        Kind::DeletedHere => return vec![part(1, &[], &lines)],
        Kind::DeletedInResult => return vec![part(1, &lines, &[])],
        _ => {}
    }
    let [ours, theirs] = [("<<<<<<< ", &sides[0]), (">>>>>>> ", &sides[1])]
        .map(|(marker, side)| format!("{marker}{side}"));
    let (mut found, mut hidden, mut start, mut middle) = (Vec::new(), 0, None, None);
    for (at, line) in lines.iter().enumerate() {
        if line.starts_with(&ours) {
            (start, middle) = (Some(at), None);
        } else if start.is_some() && middle.is_none() && *line == "=======" {
            middle = Some(at);
        } else if line.starts_with(&theirs)
            && let (Some(from), Some(split)) = (start.take(), middle.take())
        {
            found.push(part(
                from + 1 - hidden,
                &lines[from + 1..split],
                &lines[split + 1..at],
            ));
            // Later line numbers count the project's version only.
            hidden += at - split + 2;
        }
    }
    found.truncate(MAX_SHOWN);
    found
}

/// Take over what changed in the project since the copy was made, so that a
/// repeated run works on and tests current code. None: nothing changed. The
/// caller saves the new record before the copy is used again.
pub(crate) async fn refresh(
    project: &Path,
    data: &Path,
    record: &Value,
    start: &Value,
) -> Result<Option<Value>> {
    let path = resume(project, data, record).await?;
    let git = Git::new(&path);
    let (base, next) = (
        object(string(record, "base")?)?,
        object(string(start, "base")?)?,
    );
    let current = git.oid(&format!("{next}^{{tree}}")).await?;
    if git.oid(&format!("{base}^{{tree}}")).await? == current {
        return Ok(None);
    }
    let own = Capture::take(&path, base, Owner::Run).await?;
    let mut merged = combined(git, base, &current, &own.tree).await?;
    if merged.clashes.is_empty() {
        merged.clashes = in_the_way(&path, git, &own, &merged.tree).await?;
    }
    // Files first. Should the host stop here, the same changes on both sides
    // merge again without a trace.
    if !arrival::renew(git, data, &own, merged.settled()?).await? {
        return Err(CHANGED);
    }
    let mut moved = record.clone();
    moved["movedFrom"] = json!(git.oid("HEAD").await?);
    for key in ["base", "branch", "sourceHead", "preexisting", "leftOut"] {
        moved[key] = start[key].clone();
    }
    Ok(Some(moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_show_both_versions_at_the_line_of_the_project() {
        let sides = ["a".repeat(40), "b".repeat(40)];
        let text = format!(
            "one\n<<<<<<< {}\nmine\n=======\ntheirs\nmore\n>>>>>>> {}\nmiddle\n<<<<<<< {}:old\n=======\nadded\n>>>>>>> {}\n",
            sides[0], sides[1], sides[0], sides[1]
        );
        assert_eq!(
            parts(&text, Kind::Changed, &sides),
            [
                json!({"line":2,"current":"mine","result":"theirs\nmore","truncated":false}),
                json!({"line":4,"current":"","result":"added","truncated":false}),
            ]
        );
        assert_eq!(
            parts("left\n", Kind::DeletedHere, &sides),
            [json!({"line":1,"current":"","result":"left","truncated":false})]
        );
        // Markers that belong to the file itself are ordinary text.
        assert!(parts("<<<<<<< mine\n=======\n>>>>>>> b\n", Kind::Changed, &sides).is_empty());
    }

    #[test]
    fn stages_name_what_each_side_did() {
        let rows = [
            "100644 a 1\tboth.txt",
            "100644 b 2\tboth.txt",
            "100644 c 3\tboth.txt",
            "100644 a 1\tgone here.txt",
            "100644 c 3\tgone here.txt",
            "100644 a 1\tremoved.txt",
            "100644 b 2\tremoved.txt",
            "100644 b 2\t새 파일.txt",
            "100644 c 3\t새 파일.txt",
        ];
        let found: Vec<_> = clashes(rows.into_iter(), &Default::default())
            .into_iter()
            .map(|clash| (clash.path, clash.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("both.txt".to_owned(), Kind::Changed),
                ("gone here.txt".to_owned(), Kind::DeletedHere),
                ("removed.txt".to_owned(), Kind::DeletedInResult),
                ("새 파일.txt".to_owned(), Kind::Added),
            ]
        );
    }
}
