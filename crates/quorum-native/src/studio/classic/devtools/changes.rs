//! The change list. Every changed path appears by name, and one place decides
//! what a commit takes by default and what the user has to pick.
use super::{Result, Value, json};
use crate::{
    file_rule::{self, Known, Reason},
    refusal,
};
use std::path::Path;

const LISTED: usize = 10_000;

/// One row of `git status`.
#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    pub path: &'a str,
    pub status: &'a str,
    pub reason: Option<Reason>,
    /// A new file that the user has to decide about.
    pub unfamiliar: bool,
    /// What is on the disk now, once somebody looked.
    pub disk: Option<Disk>,
    /// The start of the name that Git gave to the content in the last commit.
    pub base: Option<u64>,
    /// The other name of a file that got a new one.
    pub other: Option<Other<'a>>,
}

#[derive(Clone, Copy)]
pub(super) struct Other<'a> {
    pub path: &'a str,
    /// The content is the same under both names.
    pub same: bool,
}

/// One state of a file. Another text, or another file in its place, has
/// another one.
#[derive(Clone, Copy)]
pub(super) struct Disk {
    file: u64,
    size: u64,
    /// In nanoseconds.
    modified: i128,
}

impl Disk {
    fn of(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            file: meta.ino(),
            size: meta.size(),
            modified: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
        }
    }

    fn stamp(&self) -> String {
        format!("{:x}-{:x}-{:x}", self.file, self.size, self.modified)
    }
}

/// The status and the path of each row.
pub(super) fn rows(raw: &str) -> impl Iterator<Item = (&str, &str)> {
    let rows = raw.split_terminator('\0');
    rows.filter_map(|row| Some((row.get(..2)?, row.get(3..)?)))
}

/// The status alone does not tell what the history has: a new file can be
/// staged, or only announced to the index.
pub(super) fn entries<'a>(raw: &'a str, known: &Known) -> impl Iterator<Item = Entry<'a>> {
    rows(raw).map(|(status, path)| {
        let known = known.has(path);
        Entry {
            path,
            status,
            reason: file_rule::reason(path, known),
            unfamiliar: file_rule::unfamiliar(path, known),
            disk: None,
            base: None,
            other: None,
        }
    })
}

impl Entry<'_> {
    pub(super) fn untracked(&self) -> bool {
        self.status == "??"
    }

    pub(super) fn deleted(&self) -> bool {
        self.status.ends_with('D') || self.status == "D "
    }

    /// Two empty files have nothing in common.
    pub(super) fn has_text(&self) -> bool {
        self.size() > 0
    }

    pub(super) fn size(&self) -> u64 {
        self.disk.map_or(0, |disk| disk.size)
    }

    fn unmerged(&self) -> bool {
        self.status.contains('U') || matches!(self.status, "AA" | "DD")
    }

    /// Look at the file itself. One with a second name elsewhere may show
    /// content from outside of the project. A commit takes what is on the
    /// disk: it would bring back a file that was only taken out of the index,
    /// and forget a new text that is only in there.
    pub(super) fn inspect(mut self, root: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        let found = root.join(self.path).symlink_metadata();
        let disk = found.as_ref().ok().map(Disk::of);
        let linked = |meta: std::fs::Metadata| meta.is_file() && meta.nlink() != 1;
        let only_staged = self.status.ends_with('D') && !self.status.starts_with([' ', 'D']);
        let staged = found.is_ok() && self.deleted() || only_staged;
        if self.plain() && staged {
            self.reason = Some(Reason::Staged);
        } else if self.plain() && found.is_ok_and(linked) {
            self.reason = Some(Reason::Special);
        }
        self.disk = disk;
        self
    }

    /// The state that a page can send back with a commit. What a commit adds
    /// depends on both sides: on the file, and on what the last commit has.
    pub(super) fn stamp(&self) -> Value {
        let disk = self.disk.map(|disk| disk.stamp());
        json!(match (disk, self.base) {
            (disk, None) => disk,
            (disk, Some(base)) => Some(format!("{}-{base:x}", disk.unwrap_or_default())),
        })
    }

    pub(super) fn plain(&self) -> bool {
        matches!(self.reason, None | Some(Reason::Automation))
    }

    /// What a commit takes unless the user picks files.
    pub(super) fn ordinary(&self) -> bool {
        self.plain() && !self.unfamiliar
    }

    /// Why the file is marked, or why it waits for the user.
    fn label(&self) -> Option<Reason> {
        let unfamiliar = self.unfamiliar.then_some(Reason::Unfamiliar);
        self.reason.or(unfamiliar)
    }

    fn row(&self) -> Value {
        let other = self.untracked();
        let mut row = json!({"path":self.path,"status":self.status.trim(),"after":self.status,
            "before":"","staged":!other && !self.status.starts_with(' '),
            "unstaged":!other && !self.status.ends_with(' '),"untracked":other});
        if let Some(reason) = self.label() {
            reason.mark(&mut row);
        }
        if self.disk.is_some() || self.base.is_some() {
            row["stamp"] = self.stamp();
        }
        if let Some(disk) = self.disk {
            row["modified"] = json!((disk.modified / 1_000_000) as i64);
        }
        if let Some(other) = self.other {
            row[if self.deleted() {
                "renamedTo"
            } else {
                "renamedFrom"
            }] = json!(other.path);
            row["same"] = json!(other.same);
        }
        row
    }
}

pub(super) fn summary<'a>(entries: impl Iterator<Item = Entry<'a>>) -> Value {
    let (mut files, mut left_out) = (Vec::new(), Vec::new());
    let mut entries = entries.peekable();
    for entry in entries.by_ref().take(LISTED) {
        if entry.ordinary() {
            files.push(entry.row());
        } else {
            left_out.push(entry.row());
        }
    }
    let paths = |key: &str| -> Vec<Value> {
        let rows = files.iter().filter(|row| row[key] == true);
        rows.map(|row| row["path"].clone()).collect()
    };
    let (staged, unstaged, untracked) = (paths("staged"), paths("unstaged"), paths("untracked"));
    json!({"dirtyCount":files.len(),"changedCount":files.len(),"hasChanges":!files.is_empty(),
        "stagedCount":staged.len(),"unstagedCount":unstaged.len(),"untrackedCount":untracked.len(),
        "staged":staged,"unstaged":unstaged,"untracked":untracked,"files":files,
        "skippedSensitive":left_out.len(),"groups":file_rule::groups(&left_out),"leftOut":left_out,
        "truncated":entries.peek().is_some()})
}

/// The files of one commit, and those that stay out and why.
pub(super) fn selection<'a>(
    entries: Vec<Entry<'a>>,
    body: &Value,
) -> Result<(Vec<Entry<'a>>, Vec<Value>)> {
    // Git makes no commit at all then.
    if let Some(entry) = entries.iter().find(|entry| entry.unmerged()) {
        return Err(refusal::file("GIT_UNMERGED", entry.path));
    }
    let Some(files) = body.get("files").filter(|files| !files.is_null()) else {
        let (taken, rest): (Vec<_>, Vec<_>) = entries.into_iter().partition(Entry::ordinary);
        let left_out: Vec<_> = rest.iter().map(Entry::row).collect();
        if taken.is_empty() && !left_out.is_empty() {
            return Err(only_left_out(left_out));
        }
        return Ok((bounded(taken)?, left_out));
    };
    let files = files.as_array().ok_or("INVALID_INPUT")?;
    let mut taken: Vec<Entry<'_>> = Vec::new();
    let mut newer = Vec::new();
    for (at, file) in files.iter().take(LISTED).enumerate() {
        let path = file.as_str().ok_or("INVALID_INPUT")?;
        let entry = entries
            .iter()
            .find(|entry| entry.path == path)
            .ok_or_else(|| {
                let text = format!(
                    "선택한 파일에 커밋할 변경이 없습니다. 변경 목록을 새로고침한 뒤 다시 선택하세요. 해당 파일: {path}"
                );
                refusal::explain(refusal::file("STALE_RUN", path), text)
            })?;
        // Whoever picked the file saw another text.
        if body["stamps"].is_array() && body["stamps"][at] != entry.stamp() {
            newer.push(json!({"path":path}));
        }
        if taken.iter().all(|other| other.path != path) {
            taken.push(*entry);
        }
    }
    if !newer.is_empty() {
        let text = format!(
            "창을 연 뒤에 다시 바뀐 파일이 있어 커밋하지 않았습니다. 바뀐 내용을 확인한 뒤 다시 고르세요. 해당 파일: {}",
            refusal::names(&newer)
        );
        refusal::explain("STALE_RUN", text);
        return Err(refusal::files("STALE_RUN", newer));
    }
    if let Some(entry) = taken
        .iter()
        .find(|entry| entry.reason == Some(Reason::Repository))
    {
        let text = format!(
            "안에 있는 다른 Git 저장소는 함께 커밋할 수 없습니다. 그 저장소에서 따로 커밋하세요. 해당 폴더: {}",
            entry.path
        );
        refusal::explain("COMMIT_UNSAFE", text);
    }
    if let Some(entry) = taken
        .iter()
        .find(|entry| entry.reason == Some(Reason::Staged))
    {
        let text = format!(
            "스테이징에만 있는 변경은 앱에서 커밋할 수 없습니다. 터미널에서 커밋하거나 스테이징을 취소하세요. 해당 파일: {}",
            entry.path
        );
        refusal::explain("COMMIT_UNSAFE", text);
    }
    let refuse = |code, unwanted: &dyn Fn(&Entry<'_>) -> bool| {
        let rows: Vec<_> = taken
            .iter()
            .filter(|e| unwanted(e))
            .map(Entry::row)
            .collect();
        if rows.is_empty() {
            Ok(())
        } else {
            Err(refusal::files(code, rows))
        }
    };
    refuse("COMMIT_UNSAFE", &|entry| {
        matches!(
            entry.reason,
            Some(Reason::Special | Reason::Staged | Reason::Repository | Reason::Foreign)
        )
    })?;
    if body["confirmSecret"] != true {
        refuse("COMMIT_SECRET", &|entry| {
            entry.reason == Some(Reason::Secret)
        })?;
    }
    Ok((bounded(taken)?, Vec::new()))
}

fn only_left_out(rows: Vec<Value>) -> &'static str {
    let text = format!(
        "커밋할 파일이 없습니다. 제외한 파일도 필요하면 직접 골라 주세요. 해당 파일: {}",
        refusal::names(&rows)
    );
    refusal::explain("NO_CHANGES", text);
    refusal::files("NO_CHANGES", rows)
}

fn bounded(taken: Vec<Entry<'_>>) -> Result<Vec<Entry<'_>>> {
    if taken.is_empty() {
        return Err("NO_CHANGES");
    }
    // An argument list has a limit, and so has a commit somebody can review.
    if taken.len() > 512
        || taken
            .iter()
            .map(|entry| entry.path.len() + 1)
            .sum::<usize>()
            > 90_000
    {
        let text = "파일이 너무 많아 한 번에 커밋할 수 없습니다. 나누어서 선택하세요.";
        return Err(refusal::explain("TOO_LARGE", text.into()));
    }
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = "M  .env\0 M a/b\0?? c\0MM d\0?? dist/app.js\0 M dist/kept.js\0?? .github/workflows/ci.yml\0 M .gitignore\0";

    fn known() -> Known {
        Known::of(&["dist/kept.js", ".tool/kept.json"])
    }

    fn names(entries: &[Entry<'_>]) -> Vec<String> {
        entries.iter().map(|entry| entry.path.to_owned()).collect()
    }

    fn paths(rows: &Value) -> Vec<&str> {
        let rows = rows.as_array().unwrap().iter();
        rows.filter_map(|row| row["path"].as_str()).collect()
    }

    #[test]
    fn every_changed_path_is_listed_by_name_with_its_reason() {
        let view = summary(entries(RAW, &known()));
        assert_eq!(
            paths(&view["files"]),
            [
                "a/b",
                "c",
                "d",
                "dist/kept.js",
                ".github/workflows/ci.yml",
                ".gitignore"
            ]
        );
        assert_eq!(view["files"][4]["sensitive"], true);
        assert_eq!(view["files"][4]["label"], "자동 실행 설정");
        assert_eq!(paths(&view["leftOut"]), [".env", "dist/app.js"]);
        assert_eq!(view["leftOut"][0]["hidden"], true);
        assert!(view["leftOut"][1]["hidden"].is_null());
        assert_eq!(
            view["groups"],
            json!([{"reason":"output","label":"빌드 결과","count":1},
                {"reason":"secret","label":"비밀 파일","count":1}])
        );
        assert_eq!(view["skippedSensitive"], 2);
        assert_eq!(view["dirtyCount"], 6);
    }

    #[test]
    fn a_new_hidden_file_is_shown_and_waits_until_the_user_picks_it() {
        let raw = "?? .tool/state.json\0?? .mcp.json\0?? .nvmrc\0 M .tool/kept.json\0A  .npmrc\0";
        let view = summary(entries(raw, &known()));
        assert_eq!(paths(&view["files"]), [".nvmrc", ".tool/kept.json"]);
        let left_out = &view["leftOut"];
        assert_eq!(paths(left_out), [".tool/state.json", ".mcp.json", ".npmrc"]);
        assert_eq!(left_out[0]["label"], "새 숨김 파일");
        // Its content can be looked at, and one that runs by itself says so.
        assert!(left_out[0]["hidden"].is_null());
        assert_eq!(left_out[1]["sensitive"], true);
        assert_eq!(left_out[2]["hidden"], true);

        let picked = json!({"files":[".tool/state.json",".mcp.json"]});
        let (taken, _) = selection(entries(raw, &known()).collect(), &picked).unwrap();
        assert_eq!(names(&taken), [".tool/state.json", ".mcp.json"]);
        let secret = json!({"files":[".npmrc"]});
        let refused = selection(entries(raw, &known()).collect(), &secret).err();
        assert_eq!(refused, Some("COMMIT_SECRET"));
    }

    #[test]
    fn staged_unstaged_and_untracked_counts_are_independent() {
        let raw = "MM src/test.rs\0 M a b\0?? c\0?? .env\0A  secret.key\0";
        let view = summary(entries(raw, &known()));
        assert_eq!(view["stagedCount"], 1);
        assert_eq!(view["unstagedCount"], 2);
        assert_eq!(view["untrackedCount"], 1);
        assert_eq!(view["skippedSensitive"], 2);
        assert_eq!(view["files"][1]["path"], "a b");
    }

    #[tokio::test]
    async fn a_commit_takes_ordinary_files_and_names_what_it_leaves_out() {
        let all: Vec<_> = entries(RAW, &known()).collect();
        let (taken, left_out) = selection(all.clone(), &json!({})).unwrap();
        assert_eq!(names(&taken).len(), 6);
        assert_eq!(paths(&json!(left_out)), [".env", "dist/app.js"]);
        let (taken, left_out) =
            selection(all.clone(), &json!({"files":["dist/app.js","d","d"]})).unwrap();
        assert_eq!(names(&taken), ["dist/app.js", "d"]);
        assert!(left_out.is_empty());
        let secret = json!({"files":["d",".env"]});
        assert_eq!(selection(all.clone(), &secret).err(), Some("COMMIT_SECRET"));
        let confirmed = json!({"files":[".env"],"confirmSecret":true});
        assert_eq!(
            names(&selection(all.clone(), &confirmed).unwrap().0),
            [".env"]
        );
        let many: Vec<_> = (0..513).map(|n| format!("?? {n}.js\0")).collect();
        let many = many.concat();
        let (code, noted) = crate::refusal::scope(async {
            selection(entries(&many, &known()).collect(), &json!({}))
        })
        .await
        .err()
        .unwrap();
        assert_eq!((code, noted[0].0), ("TOO_LARGE", refusal::EXPLANATION));
        for files in [json!([]), json!(["a"]), json!(["*"]), json!("c")] {
            assert!(selection(all.clone(), &json!({"files":files})).is_err());
        }
        let hidden: Vec<_> = entries("?? .env\0 M libs/common/\0", &known()).collect();
        assert_eq!(hidden[1].reason, Some(Reason::Repository));
        assert_eq!(
            selection(hidden.clone(), &json!({})).err(),
            Some("NO_CHANGES")
        );
        let repository = json!({"files":["libs/common/"]});
        assert_eq!(selection(hidden, &repository).err(), Some("COMMIT_UNSAFE"));
        let unmerged = entries("UU a\0 M b\0", &known()).collect();
        assert_eq!(selection(unmerged, &json!({})).err(), Some("GIT_UNMERGED"));
    }

    #[test]
    fn staged_text_of_a_file_that_is_gone_is_not_committed_as_a_deletion() {
        let root = tempfile::tempdir().unwrap();
        let found: Vec<_> = entries("MD a\0AD b\0TD c\0 D d\0D  e\0", &known())
            .map(|entry| entry.inspect(root.path()))
            .collect();
        // Only the index has the text of the first three.
        let (taken, left_out) = selection(found.clone(), &json!({})).unwrap();
        assert_eq!(names(&taken), ["d", "e"]);
        assert_eq!(paths(&json!(left_out)), ["a", "b", "c"]);
        assert_eq!(left_out[0]["reason"], Reason::Staged.key());
        let body = json!({"files":["a"]});
        assert_eq!(selection(found, &body).err(), Some("COMMIT_UNSAFE"));
    }

    #[test]
    fn a_file_with_a_second_name_outside_stays_out() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("outside"), "x").unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::hard_link(dir.path().join("outside"), root.join("a.txt")).unwrap();
        std::os::unix::fs::symlink("a.txt", root.join("link")).unwrap();
        let found: Vec<_> = entries("?? a.txt\0?? link\0", &known())
            .map(|entry| entry.inspect(&root))
            .collect();
        assert_eq!(found[0].reason, Some(Reason::Special));
        assert!(found[1].ordinary());
        let body = json!({"files":["a.txt"]});
        assert_eq!(selection(found, &body).err(), Some("COMMIT_UNSAFE"));
    }
}
