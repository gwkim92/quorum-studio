//! How new files arrive in a working copy. Git writes the new versions beside
//! the present ones first. So neither its own time limit nor a crash or a full
//! disk ever cuts a file of the user, and there is a way back until the result
//! is on record.
use super::*;
use crate::{
    file_rule::Known,
    undo::{Draft, Exchange, Trouble},
};

const ABSENT: &str = "000000";
const REPOSITORY: &str = "160000";

/// The outcome of an attempt that either did everything or nothing.
pub(super) type Tried<T> = std::result::Result<T, Trouble>;

/// What to say when it did not work. Somebody else's change is a reason to
/// look again, not a failure.
pub(super) fn failed(trouble: Trouble) -> &'static str {
    let (code, paths) = match trouble {
        Trouble::Changed(paths) | Trouble::Edited(paths) => (CHANGED, paths),
        Trouble::Stuck(paths) => (FAILED, paths),
        Trouble::Write => return unwritten(),
    };
    let rows = paths.iter().map(|path| json!({"path":path})).collect();
    refusal::files(code, rows)
}

fn unwritten() -> &'static str {
    let text = "결과를 쓰지 못했습니다. 프로젝트 파일은 그대로입니다. 저장 공간과 폴더 권한을 확인한 뒤 다시 시도하세요.";
    refusal::explain(FAILED, text.to_owned())
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|_| FAILED)
}

/// Prepare every file that differs between two trees. Nothing moves yet.
pub(super) async fn stage(
    git: Git<'_>,
    data: &Path,
    own: bool,
    from: &str,
    to: &str,
) -> Result<Tried<Exchange>> {
    let changes = delta(git, from, to).await?;
    let (root, data) = (git.cwd.to_owned(), data.to_owned());
    let begun = blocking(move || Exchange::begin(&root, &data, own)).await?;
    let mut exchange = match begun {
        Ok(exchange) => exchange,
        Err(trouble) => return Ok(Err(trouble)),
    };
    let coming = changes.iter().filter(|change| file(&change.mode));
    let coming: Vec<_> = coming.map(|change| change.path.as_str()).collect();
    let stock = exchange.stock();
    once_more(|| write_beside(git, to, &coming, &stock))
        .await
        .map_err(|_| unwritten())?;
    blocking(move || {
        exchange.like_git();
        for change in &changes {
            let (was, is) = (change.was.as_str(), change.mode.as_str());
            if was == REPOSITORY || is == REPOSITORY {
                exchange.add_place(&change.path, is == REPOSITORY);
            }
            if file(was) || file(is) {
                exchange.add(&change.path, file(was), file(is))?;
            }
        }
        exchange.keep_modes()?;
        Ok(exchange)
    })
    .await
}

fn file(mode: &str) -> bool {
    !matches!(mode, ABSENT | REPOSITORY)
}

/// Like a checkout, with line endings and links, but into a folder of its own.
async fn write_beside(git: Git<'_>, tree: &str, names: &[&str], stock: &Path) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    let folder = tempfile::tempdir().map_err(|_| FAILED)?;
    let list = folder.path().join("names");
    fs::write(&list, names.join("\0")).map_err(|_| FAILED)?;
    let index = folder.path().join("index");
    let beside = Git {
        cwd: stock,
        index: Some(&index),
    };
    let admin = git.run(&["rev-parse", "--absolute-git-dir"]).await?;
    let admin = format!("--git-dir={admin}");
    let place = format!("--work-tree={}", stock.to_str().ok_or(FAILED)?);
    let list = format!("--pathspec-from-file={}", list.to_str().ok_or(FAILED)?);
    beside
        .run(&[&admin, &place, "read-tree", object(tree)?])
        .await?;
    let checkout = [&admin, &place, "checkout", &list, "--pathspec-file-nul"];
    beside.run_timeout(&checkout, WORKTREE_TIMEOUT).await?;
    Ok(())
}

/// Every file takes its new version. `about` is for whoever finds them after a
/// crash. The draft holds what an undo needs.
async fn go(root: &Path, mut exchange: Exchange, about: Value) -> Result<Tried<(Exchange, Draft)>> {
    let known = Known::read(root, "HEAD", exchange.paths()).await;
    let known = known.map_err(|_| FAILED)?;
    blocking(move || {
        let draft = Draft::of(&exchange, &known)?;
        exchange.ready(about)?;
        exchange.go()?;
        Ok((exchange, draft))
    })
    .await
}

/// Bring newer files into a private copy. What they replace is part of the
/// captured tree. False: somebody changed a file in the meantime.
pub(super) async fn renew(git: Git<'_>, data: &Path, now: &Capture, to: &str) -> Result<bool> {
    if to == now.tree {
        return Ok(true);
    }
    let mut exchange = match stage(git, data, false, &now.tree, to).await? {
        Ok(exchange) => exchange,
        Err(Trouble::Changed(_)) => return Ok(false),
        Err(trouble) => return Err(failed(trouble)),
    };
    if !now.changed_since(git.cwd, &exchange).await?.is_empty() {
        return Ok(false);
    }
    let done = blocking(move || {
        exchange.ready(json!({"kind":"copy"}))?;
        exchange.go()?;
        exchange.close(|_| true);
        Ok(())
    });
    match done.await? {
        Ok(()) => Ok(true),
        Err(Trouble::Changed(_) | Trouble::Edited(_)) => Ok(false),
        Err(trouble) => Err(failed(trouble)),
    }
}

/// A result that is in the files of the project. The caller saves that and
/// keeps it, or takes it back.
pub struct Landing {
    pub merged: Value,
    /// The record that an undo needs, once it is written.
    pub(crate) undo: Value,
    /// Files whose earlier version the record cannot hold. It goes to the
    /// recovery folder.
    pub(crate) beyond: Vec<String>,
    root: PathBuf,
    draft: Draft,
    exchange: Option<Exchange>,
    commit: Option<Advance>,
}

impl Landing {
    /// The project has everything already.
    pub(super) fn nothing(root: &Path, merged: Value) -> Self {
        Self {
            merged,
            undo: Value::Null,
            beyond: Vec::new(),
            root: root.to_owned(),
            draft: Draft::default(),
            exchange: None,
            commit: None,
        }
    }

    /// `commit` moves the branch along with the files.
    pub(super) async fn new(
        root: &Path,
        exchange: Exchange,
        commit: Option<Advance>,
        mut about: Value,
    ) -> Result<Tried<Self>> {
        if let Some(commit) = &commit {
            about["commit"] = commit.note();
        }
        let (exchange, draft) = match go(root, exchange, about).await? {
            Ok(done) => done,
            Err(trouble) => return Ok(Err(trouble)),
        };
        let replaced = exchange.replaced().filter(|path| !draft.holds(path));
        let mut landing = Self {
            beyond: replaced.map(str::to_owned).collect(),
            draft,
            exchange: Some(exchange),
            ..Self::nothing(root, Value::Null)
        };
        if let Some(commit) = commit {
            if !commit.forward(Git::new(root)).await {
                landing.take_back().await?;
                // Git refused. The result can still arrive without a commit.
                return Ok(Err(Trouble::Changed(Vec::new())));
            }
            landing.commit = Some(commit);
        }
        Ok(Ok(landing))
    }

    /// Write what an undo needs. Without it the project stays as it was.
    pub(super) async fn recorded(mut self, data: &Path) -> Result<Self> {
        let draft = std::mem::take(&mut self.draft);
        // The records lie beside the rooms.
        match draft.record(&self.root, &data.join("rooms.json")).await {
            Ok(record) => {
                self.undo = record;
                Ok(self)
            }
            Err(_) => {
                self.take_back().await?;
                Err(unwritten())
            }
        }
    }

    pub(crate) fn sign(&self, room: &mut Value) {
        if let Some(exchange) = &self.exchange {
            exchange.sign(room);
        }
    }

    /// The place of the earlier versions of `beyond` in the data folder.
    pub(crate) fn recovery(&self) -> Option<String> {
        let exchange = self.exchange.as_ref()?;
        (!self.beyond.is_empty()).then(|| exchange.recovery())
    }

    /// It is on record.
    pub async fn keep(self) -> Value {
        let (beyond, merged) = (self.beyond, self.merged);
        if let Some(exchange) = self.exchange {
            let recorded = move |path: &str| beyond.iter().all(|other| other != path);
            let _ = blocking(move || exchange.close(recorded)).await;
        }
        merged
    }

    /// It could not be recorded. The project is as it was before.
    pub(crate) async fn take_back(self) -> Result<()> {
        // The commit first: without it nobody can tell the files apart from
        // changes of the user.
        if let Some(commit) = &self.commit
            && !commit.back(Git::new(&self.root)).await
        {
            return Err(FAILED);
        }
        match self.exchange {
            Some(exchange) => blocking(move || exchange.take_back())
                .await?
                .map_err(failed),
            None => Ok(()),
        }
    }
}

/// A branch that moves on to a commit which contains everything it had. Only
/// its name and the index change, never a file.
pub(super) struct Advance {
    /// None while a single commit is checked out.
    pub(super) branch: Option<String>,
    pub(super) from: String,
    pub(super) to: String,
}

impl Advance {
    fn note(&self) -> Value {
        let branch = self
            .branch
            .as_ref()
            .map(|name| format!("refs/heads/{name}"));
        json!({"branch":branch,"from":self.from,"to":self.to})
    }

    fn of(note: &Value) -> Option<Self> {
        let branch = note["branch"].as_str();
        Some(Self {
            branch: match branch {
                Some(name) => Some(name.strip_prefix("refs/heads/")?.to_owned()),
                None => None,
            },
            from: object(note["from"].as_str()?).ok()?.to_owned(),
            to: object(note["to"].as_str()?).ok()?.to_owned(),
        })
    }

    /// Whether Git would take over the files without losing anything that is
    /// not committed. It only looks, with a copy of the user's index.
    pub(super) async fn clear(&self, git: Git<'_>) -> Result<bool> {
        once_more(|| self.look(git)).await
    }

    async fn look(&self, git: Git<'_>) -> Result<bool> {
        let folder = tempfile::tempdir().map_err(|_| FAILED)?;
        let copy = folder.path().join("index");
        let own = ["rev-parse", "--path-format=absolute", "--git-path", "index"];
        fs::copy(git.run(&own).await?, &copy).map_err(|_| FAILED)?;
        let git = Git {
            cwd: git.cwd,
            index: Some(&copy),
        };
        git.exec(&["update-index", "-q", "--refresh"], None).await?;
        let look = ["read-tree", "-n", "-m", "-u", &self.from, &self.to];
        Ok(self.step(git, &look).await)
    }

    /// Git can say no, or fail for a moment. A second time does no harm.
    async fn step(&self, git: Git<'_>, args: &[&str]) -> bool {
        once_more(|| git.run(args)).await.is_ok()
    }

    async fn point(&self, git: Git<'_>, from: &str, to: &str, why: &str) -> bool {
        let name = match &self.branch {
            Some(name) => format!("refs/heads/{name}"),
            None => "HEAD".into(),
        };
        let mut args = vec!["update-ref", "-m", why];
        if self.branch.is_none() {
            args.push("--no-deref");
        }
        args.extend([name.as_str(), to, from]);
        // It can have moved although the answer got lost.
        self.step(git, &args).await || git.oid(&name).await.as_deref() == Ok(to)
    }

    async fn forward(&self, git: Git<'_>) -> bool {
        let (from, to) = (self.from.as_str(), self.to.as_str());
        let why = format!("merge {to}: Fast-forward");
        if !self.point(git, from, to, &why).await {
            return false;
        }
        // Keeps what the user staged elsewhere.
        if !self.step(git, &["read-tree", "-i", "-m", from, to]).await {
            self.point(git, to, from, "Quorum: take back").await;
            return false;
        }
        self.step(git, &["update-ref", "ORIG_HEAD", from]).await;
        // Tells of other changed files, which are none of its business.
        let _ = git.exec(&["update-index", "-q", "--refresh"], None).await;
        true
    }

    /// Also right when the app ended before the index was written.
    async fn back(&self, git: Git<'_>) -> bool {
        let (from, to) = (self.from.as_str(), self.to.as_str());
        self.step(git, &["read-tree", "-i", "-m", to, from]).await
            && self.point(git, to, from, "Quorum: take back").await
    }
}

/// After a crash, take back the commit that came with the files. Tells whether
/// Git stands where it stood before them. If not, the user went on since.
/// None: Git does not answer now, and the branch may already hold the result.
pub(crate) async fn unwind(root: &Path, about: &Value) -> Option<bool> {
    let git = Git::new(root);
    let Ok(head) = git.oid("HEAD").await else {
        // A project without a commit, or without Git, has nothing to compare.
        let nothing = about["head"].is_null() && about["commit"].is_null();
        let mut places = root.ancestors().map(|folder| folder.join(".git"));
        return (nothing || places.all(|place| absent(&place))).then_some(true);
    };
    if let Some(commit) = Advance::of(&about["commit"])
        && head == commit.to
    {
        let branch = once_more(|| git.branch()).await.ok()?;
        return Some(branch == commit.branch && commit.back(git).await);
    }
    let before = about["head"].as_str();
    Some(before.is_none_or(|before| before == head))
}
