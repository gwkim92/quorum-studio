use super::*;

/// A project with a commit, and sessions whose runs changed files in it.
struct Lab {
    _root: tempfile::TempDir,
    project: PathBuf,
    projects: Projects,
    look: Look,
    now: Instant,
}

impl Lab {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().canonicalize().unwrap().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("cart.js"), "before\n").unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["add", "-A"]);
        git(&project, &["commit", "-qm", "all"]);
        let data = root.path().join("data");
        let projects = Projects::from_args(&data, vec![project.clone()], true, None).unwrap();
        Self {
            _root: root,
            project,
            projects,
            look: Look::default(),
            now: Instant::now(),
        }
    }

    fn app(&self) -> Shared {
        self.projects.entries().unwrap()[0].app.clone()
    }

    /// A run of this session wrote these files and ended.
    async fn run(&self, id: &str, files: &[(&str, &str)]) {
        let app = self.app();
        let store = app.lock().unwrap().file.clone();
        let before = undo::snapshot(&self.project).await;
        for (name, text) in files {
            let path = self.project.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let touched = undo::Touched::default();
        let ended = undo::finish(before, &self.project, &self.project, &store, &touched).await;
        let (record, _) = ended.unwrap();
        record.save(&store).unwrap();
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        let list = data["rooms"].as_array_mut().unwrap();
        if !list.iter().any(|r| r["id"] == id) {
            list.push(
                json!({"id":id,"name":id,"workspace":self.project,"messages":[],"tasks":[],
                "history":[],"nativeRun":{"id":id,"classic":true,"mode":"work","status":"done",
                "steps":[]},"nativeCheckpoints":[]}),
            );
        }
        let room = list.iter_mut().find(|r| r["id"] == id).unwrap();
        undo::remember(
            room["nativeCheckpoints"].as_array_mut().unwrap(),
            record.row,
        );
        s.commit(data).unwrap();
        s.changed();
    }

    fn edit(&self, id: &str, change: impl FnOnce(&mut Value)) {
        let app = self.app();
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        let list = data["rooms"].as_array_mut().unwrap();
        change(list.iter_mut().find(|r| r["id"] == id).unwrap());
        s.commit(data).unwrap();
        s.changed();
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.project.join(name), text).unwrap();
    }

    /// So much later the counts are: session and files.
    async fn after(&mut self, seconds: u64) -> Vec<(String, usize)> {
        self.now += Duration::from_secs(seconds);
        let counts = self.look.refresh(&self.app(), self.now).await;
        let mut counts: Vec<_> = counts.unwrap_or_default().into_iter().collect();
        counts.sort();
        counts
    }
}

fn git(root: &Path, args: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
    let mut git = std::process::Command::new("git");
    let done = git.current_dir(root).args(who).args(args).output();
    assert!(done.unwrap().status.success(), "{args:?}");
}

fn counts(list: &[(&str, usize)]) -> Vec<(String, usize)> {
    list.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect()
}

#[tokio::test]
async fn only_files_that_are_still_what_a_run_left_count() {
    let mut lab = Lab::new().await;
    lab.run("a", &[("cart.js", "a\n"), ("new.js", "a\n")]).await;
    lab.run("b", &[("b.js", "b\n"), ("dist/app.js", "built\n")])
        .await;
    assert_eq!(lab.after(0).await, counts(&[("a", 2), ("b", 1)]));
    // Another run changes a file: now it is the work of that session.
    lab.run("b", &[("new.js", "b\n")]).await;
    assert_eq!(lab.after(30).await, counts(&[("a", 1), ("b", 2)]));
    // So it is with a file that the user edits, without a question to Git.
    let asked = lab.look.asked;
    lab.write("cart.js", "the user\n");
    assert_eq!(lab.after(1).await, counts(&[("b", 2)]));
    // The very same content comes back.
    lab.write("cart.js", "a\n");
    assert_eq!(lab.after(1).await, counts(&[("a", 1), ("b", 2)]));
    assert_eq!(lab.look.asked, asked);
    // What a run took from the last commit and put back is no change.
    lab.run("c", &[("cart.js", "before\n")]).await;
    assert_eq!(lab.after(30).await, counts(&[("b", 2)]));
}

#[tokio::test]
async fn a_running_session_and_undone_or_foreign_changes_do_not_count() {
    let mut lab = Lab::new().await;
    lab.run("a", &[("a.js", "a\n")]).await;
    assert_eq!(lab.after(0).await, counts(&[("a", 1)]));
    lab.edit("a", |r| r["nativeRun"]["status"] = json!("running"));
    assert_eq!(lab.after(1).await, []);
    lab.edit("a", |r| r["nativeRun"]["status"] = json!("failed"));
    assert_eq!(lab.after(1).await, counts(&[("a", 1)]));
    let change = |r: &mut Value, undone| {
        r["nativeCheckpoints"][0]["changes"][0]["undone"] = json!(undone);
    };
    lab.edit("a", |r| change(r, true));
    assert_eq!(lab.after(30).await, []);
    lab.edit("a", |r| change(r, false));
    assert_eq!(lab.after(30).await, counts(&[("a", 1)]));
    // This work is in a folder of its own.
    lab.edit("a", |r| {
        r["nativeCheckpoints"][0]["worktree"] = json!("/elsewhere");
    });
    assert_eq!(lab.after(30).await, []);
}

#[tokio::test]
async fn git_is_asked_once_in_30_seconds_and_a_commit_takes_the_number_away_at_once() {
    let mut lab = Lab::new().await;
    lab.run("a", &[("a.js", "a\n")]).await;
    assert_eq!(lab.after(0).await, counts(&[("a", 1)]));
    let first = lab.look.asked;
    lab.run("b", &[("b.js", "b\n")]).await;
    assert_eq!(lab.after(29).await, counts(&[("a", 1)]), "b is unknown yet");
    assert_eq!(lab.look.asked, first);
    assert_eq!(lab.after(1).await, counts(&[("a", 1), ("b", 1)]));
    let second = lab.look.asked;
    // Nothing new was left, so there is nothing to ask.
    lab.edit("b", |r| r["nativeRun"]["status"] = json!("running"));
    assert_eq!(lab.after(600).await, counts(&[("a", 1)]));
    lab.edit("b", |r| r["nativeRun"]["status"] = json!("done"));
    git(&lab.project, &["add", "a.js"]);
    assert_eq!(lab.after(1).await, counts(&[("a", 1), ("b", 1)]));
    assert_eq!(lab.look.asked, second);
    lab.run("c", &[("c.js", "c\n")]).await;
    assert_eq!(lab.after(1).await.len(), 3);
    git(&lab.project, &["commit", "-qm", "a"]);
    assert_eq!(lab.after(1).await, [], "about another commit");
    assert_eq!(lab.after(28).await, []);
    assert_eq!(lab.after(1).await, counts(&[("b", 1), ("c", 1)]));
}

#[tokio::test]
async fn a_folder_without_a_repository_has_no_number() {
    let mut lab = Lab::new().await;
    lab.run("a", &[("a.js", "a\n")]).await;
    fs::remove_dir_all(lab.project.join(".git")).unwrap();
    assert_eq!(lab.after(0).await, []);
    assert_eq!(lab.look.asked, None);
}

#[tokio::test]
async fn the_list_only_reads_the_number_and_nobody_looks_without_a_page() {
    let lab = Lab::new().await;
    lab.run("a", &[("a.js", "a\n")]).await;
    let app = lab.app();
    let asked = || app.lock().unwrap().uncommitted.look.asked;
    let shown = || list(&lab.projects).unwrap()[0].clone();
    assert!(look(&app, true).await.is_none());
    assert_eq!((asked(), &shown()["uncommitted"]), (None, &Value::Null));
    let mut news = look(&app, false).await.unwrap();
    assert!(news.has_changed().unwrap(), "every open list hears of it");
    assert_eq!(shown()["uncommitted"], 1);
    assert!(!shown().to_string().contains("a.js"));
    // The same answer again is no news.
    news = look(&app, false).await.unwrap();
    assert!(!news.has_changed().unwrap());
    // A session at work says what it does instead.
    lab.edit("a", |r| r["nativeRun"]["status"] = json!("running"));
    let row = shown();
    assert_eq!(
        (&row["uncommitted"], row["progress"].is_object()),
        (&Value::Null, true)
    );
}
