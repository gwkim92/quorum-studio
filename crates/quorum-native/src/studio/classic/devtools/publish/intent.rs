//! Git takes a new file into a commit only if the index knows its name. So the
//! name is announced there first. When no commit follows, the announcement is
//! taken back, even after a crash: left in the index, the file would look like
//! one that the user chose.
use super::{GIT, Path, Result, Value, exec, git, json, write_git};
use crate::file_rule;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use uuid::Uuid;

const NOTE: &str = "intent-";
const ATTEMPTS: usize = 3;

/// The commits of this process. Their notes are no leftovers.
static OPEN: Mutex<BTreeSet<Uuid>> = Mutex::new(BTreeSet::new());

fn open() -> MutexGuard<'static, BTreeSet<Uuid>> {
    OPEN.lock().unwrap_or_else(|held| held.into_inner())
}

/// New files that a commit is about to take.
pub(super) struct Intent {
    id: Uuid,
    root: PathBuf,
    note: PathBuf,
    paths: Vec<String>,
}

impl Drop for Intent {
    fn drop(&mut self) {
        open().remove(&self.id);
    }
}

impl Intent {
    /// The note comes first: no name stays in the index unexplained. `data` is
    /// the folder of the rooms.
    pub(super) async fn announce(root: &Path, data: &Path, paths: Vec<String>) -> Result<Self> {
        let id = Uuid::new_v4();
        let intent = Self {
            id,
            root: root.to_owned(),
            note: data.join(format!("{NOTE}{id}.json")),
            paths,
        };
        if intent.paths.is_empty() {
            return Ok(intent);
        }
        open().insert(id);
        quorum_files::create(&intent.note, &json!({"paths":intent.paths}).to_string())?;
        // Neither the content of a file nor any staged hunk is involved.
        let mut add = vec!["add", "--intent-to-add", "--"];
        add.extend(intent.paths.iter().map(String::as_str));
        match exec(root, write_git()?, &add, GIT).await {
            Ok(_) => Ok(intent),
            Err(reason) => {
                intent.close().await;
                Err(reason)
            }
        }
    }

    /// Whether or not there was a commit. What it took is in the history now.
    pub(super) async fn close(self) {
        if self.paths.is_empty() {
            return;
        }
        for attempt in 1.. {
            // Another program can hold the index for a moment.
            match withdraw(&self.root, &self.paths).await {
                Ok(()) => break,
                Err(_) if attempt < ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                // The note stays for the next time.
                Err(code) => return eprintln!("quorum-native: new files stay announced: {code}"),
            }
        }
        let _ = std::fs::remove_file(&self.note);
    }
}

/// Takes the names out of the index that are only announced. A file that the
/// user staged in the meantime has content there and stays.
async fn withdraw(root: &Path, paths: &[String]) -> Result<()> {
    let look = [
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=no",
        "--no-renames",
        "--ignore-submodules=all",
        "--",
    ];
    let names = paths.iter().map(String::as_str);
    let look: Vec<_> = look.into_iter().chain(names).collect();
    let listed = git(root, &look).await?;
    let with = |status: &str| -> BTreeSet<&str> {
        let rows = super::changes::rows(&listed).filter(|row| row.0 == status);
        rows.map(|(_, path)| path).collect()
    };
    let mut open = with(" A");
    // The file itself is gone. After a commit that can be the user's doing.
    let gone = with(" D");
    let committed = file_rule::present(root, "HEAD", &gone).await?;
    open.extend(gone.iter().filter(|path| !committed.contains_key(**path)));
    if open.is_empty() {
        return Ok(());
    }
    let mut forget = vec!["update-index", "--force-remove", "--"];
    forget.extend(open);
    exec(root, write_git()?, &forget, GIT).await.map(|_| ())
}

/// What the app left behind when it ended in the middle of a commit.
pub(crate) async fn settle(root: &Path, data: &Path) {
    let entries = std::fs::read_dir(data).into_iter().flatten().flatten();
    for note in entries.map(|entry| entry.path()) {
        let name = note.file_name().and_then(|name| name.to_str());
        let id = name.and_then(|name| name.strip_prefix(NOTE)?.strip_suffix(".json"));
        let Some(id) = id.and_then(|id| Uuid::parse_str(id).ok()) else {
            continue;
        };
        if !open().insert(id) {
            continue;
        }
        let text = quorum_files::read_bounded(&note, 1024 * 1024);
        let text = text.ok().and_then(|text| serde_json::from_str(&text).ok());
        let paths = text.and_then(|note: Value| serde_json::from_value(note["paths"].clone()).ok());
        let intent = Intent {
            id,
            root: root.to_owned(),
            note,
            paths: paths.unwrap_or_default(),
        };
        intent.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_call::tests::{repository, run};
    use std::fs;

    struct Shop {
        _temp: tempfile::TempDir,
        root: PathBuf,
        data: PathBuf,
    }

    impl Shop {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap().join("shop");
            let data = root.with_file_name("data");
            fs::create_dir_all(&data).unwrap();
            repository(&root);
            Self {
                _temp: temp,
                root,
                data,
            }
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.root.join(name), text).unwrap();
        }

        async fn announce(&self, names: &[&str]) -> Intent {
            let names = names.iter().map(|name| (*name).to_owned()).collect();
            Intent::announce(&self.root, &self.data, names)
                .await
                .unwrap()
        }

        async fn commit(&self, names: &[&str]) -> Result<String> {
            let mut cmd = write_git().unwrap();
            for role in ["AUTHOR", "COMMITTER"] {
                cmd.env(format!("GIT_{role}_NAME"), "test")
                    .env(format!("GIT_{role}_EMAIL"), "test@example.com");
            }
            let args = [&["commit", "--only", "-m", "save", "--"], names].concat();
            exec(&self.root, cmd, &args, "GIT_COMMIT").await
        }

        /// What Git says about the files, and exactly what the index holds.
        async fn index(&self) -> [String; 2] {
            let status = ["status", "--porcelain", "--untracked-files=all"];
            [
                git(&self.root, &status).await.unwrap(),
                git(&self.root, &["ls-files", "--stage"]).await.unwrap(),
            ]
        }

        fn notes(&self) -> usize {
            fs::read_dir(&self.data).unwrap().count()
        }
    }

    #[tokio::test]
    async fn a_refused_commit_leaves_the_index_as_it_was() {
        let shop = Shop::new();
        // Staged and unstaged work of the user, and a name that the user
        // announced.
        shop.write("lib.txt", "staged\n");
        shop.write("mine.txt", "mine\n");
        run(&shop.root, &["add", "lib.txt", "mine.txt"]);
        shop.write("lib.txt", "staged\nand more\n");
        shop.write("later.txt", "later\n");
        run(&shop.root, &["add", "--intent-to-add", "later.txt"]);
        let names = ["a.txt", ".mcp.json", "with space.txt"];
        for name in names {
            shop.write(name, "new\n");
        }
        let before = shop.index().await;

        // Another program holds the branch: Git refuses after the names are in.
        let lock = shop.root.join(".git/refs/heads/main.lock");
        fs::write(&lock, "").unwrap();
        let intent = shop.announce(&names).await;
        assert_ne!(shop.index().await, before);
        assert_eq!(shop.notes(), 1);
        let taken = [&names[..], &["lib.txt", "later.txt"]].concat();
        assert_eq!(shop.commit(&taken).await, Err("GIT_COMMIT"));
        intent.close().await;
        assert_eq!(shop.index().await, before);
        assert_eq!(shop.notes(), 0);
        for name in names {
            assert_eq!(fs::read(shop.root.join(name)).unwrap(), b"new\n");
        }

        // The same commit without the obstacle.
        fs::remove_file(lock).unwrap();
        let intent = shop.announce(&names).await;
        shop.commit(&taken).await.unwrap();
        intent.close().await;
        let [status, _] = shop.index().await;
        assert_eq!((status.trim(), shop.notes()), ("A  mine.txt", 0));
    }

    #[tokio::test]
    async fn names_left_by_a_crash_go_at_the_next_start() {
        let shop = Shop::new();
        for name in ["a.txt", "gone.txt", "chosen.txt", "old.txt"] {
            shop.write(name, "new\n");
        }
        let before = shop.index().await[0].replace("?? gone.txt\n", "");
        drop(
            shop.announce(&["a.txt", "gone.txt", "chosen.txt", "old.txt"])
                .await,
        );
        assert_eq!(shop.notes(), 1);
        // What happened until the app came back.
        fs::remove_file(shop.root.join("gone.txt")).unwrap();
        run(&shop.root, &["add", "chosen.txt"]);
        settle(&shop.root, &shop.data).await;
        let [status, entries] = shop.index().await;
        let expected = before.replace("?? chosen.txt\n", "");
        assert_eq!(status, format!("A  chosen.txt\n{expected}"));
        assert!(entries.contains("chosen.txt") && !entries.contains("gone.txt"));
        assert_eq!(shop.notes(), 0);

        // This time Git had finished. A file that the user deleted afterwards
        // is a deletion, and nothing to take back.
        let intent = shop.announce(&["a.txt", "old.txt"]).await;
        shop.commit(&["a.txt", "old.txt"]).await.unwrap();
        drop(intent);
        fs::remove_file(shop.root.join("old.txt")).unwrap();
        settle(&shop.root, &shop.data).await;
        let [status, entries] = shop.index().await;
        assert_eq!(status, "A  chosen.txt\n D old.txt\n".trim());
        assert!(entries.contains("old.txt"));
        assert_eq!(shop.notes(), 0);
    }

    #[tokio::test]
    async fn a_commit_that_is_under_way_is_no_leftover() {
        let shop = Shop::new();
        shop.write("a.txt", "new\n");
        let intent = shop.announce(&["a.txt"]).await;
        let announced = shop.index().await;
        settle(&shop.root, &shop.data).await;
        assert_eq!((shop.index().await, shop.notes()), (announced, 1));
        // Somebody else works in the index just now: the note stays.
        let lock = shop.root.join(".git/index.lock");
        fs::write(&lock, "").unwrap();
        intent.close().await;
        assert_eq!(shop.notes(), 1);
        fs::remove_file(lock).unwrap();
        settle(&shop.root, &shop.data).await;
        assert_eq!(shop.index().await[0], "?? a.txt");
        assert_eq!(shop.notes(), 0);
    }

    #[tokio::test]
    async fn names_can_be_taken_back_before_the_first_commit() {
        let shop = Shop::new();
        fs::remove_dir_all(shop.root.join(".git")).unwrap();
        run(&shop.root, &["init", "-q", "-b", "main"]);
        shop.write("gone.txt", "new\n");
        let intent = shop.announce(&["lib.txt", "gone.txt"]).await;
        fs::remove_file(shop.root.join("gone.txt")).unwrap();
        intent.close().await;
        assert_eq!(shop.index().await, ["?? lib.txt".to_owned(), String::new()]);
    }
}
