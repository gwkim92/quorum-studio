use super::*;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

struct Installation {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    dir: PathBuf,
    projects: Arc<Projects>,
}

/// As after the first start: only the app's own folder is connected.
async fn installation() -> Installation {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap().join("home");
    let (app, general) = (home.join("app"), home.join("app/general"));
    let dir = app.join("host");
    let store = dir.join("projects").join(folder_key(&general));
    for path in [&home, &app, &general, &dir, &dir.join("projects"), &store] {
        fs::DirBuilder::new().mode(0o700).create(path).unwrap();
    }
    let data = json!({"version":1,"rooms":[],"nativeProject":general});
    let data = crate::encode(data, false).unwrap();
    quorum_files::create(&store.join("native-rooms.json"), &data).unwrap();
    let config = json!({"port":0,"projects":[{"root":general,"edits":false}]});
    quorum_files::create(&dir.join("host.json"), &config.to_string()).unwrap();
    let projects = reopened(&dir).await;
    Installation {
        _tmp: tmp,
        home,
        dir,
        projects,
    }
}

async fn reopened(dir: &Path) -> Arc<Projects> {
    let (dir, config) = installed::private_config(dir).unwrap();
    Arc::new(Projects::open_all(&dir, config.projects).await.unwrap())
}

impl Installation {
    fn place(&self) -> PathBuf {
        self.home.join(HOME)
    }
    fn grants(&self) -> Vec<(PathBuf, bool)> {
        let (_, config) = installed::private_config(&self.dir).unwrap();
        let grants = config.projects.into_iter();
        grants.map(|grant| (grant.root, grant.edits)).collect()
    }
    fn vacancy(&self, name: &str) -> Result<PathBuf> {
        vacancy(&self.dir, &self.home, name)
    }
    async fn create(
        &self,
        name: &str,
        consent: impl AsyncFnOnce(PathBuf) -> Result<()>,
    ) -> Result<PathBuf> {
        let made = create(&self.projects, &self.dir, &self.home, name, consent).await?;
        Ok(made["workspace"].as_str().unwrap().into())
    }
}

async fn yes(_: PathBuf) -> Result<()> {
    Ok(())
}

fn named(wanted: &str) -> String {
    numbered(wanted, 1)
}

#[test]
fn a_name_stays_readable_and_can_lead_nowhere() {
    for (wanted, name) in [
        ("쇼핑몰 만들기", "쇼핑몰 만들기"),
        ("  가계부 \t앱\n", "가계부 앱"),
        ("🛒 장바구니 👩‍💻", "🛒 장바구니 👩‍💻"),
        ("../x", "x"),
        ("..", UNNAMED),
        (". . .", UNNAMED),
        (".git", "git"),
        ("a/b", "a b"),
        ("a:b\\c", "a b c"),
        ("/etc/passwd", "etc passwd"),
        ("~/Desktop", "~ Desktop"),
        ("", UNNAMED),
        ("   ", UNNAMED),
        ("a\u{0}b\u{7}c", "a b c"),
        ("gpj.\u{202e}메모\u{2028}둘", "gpj. 메모 둘"),
        ("v1.2", "v1.2"),
    ] {
        assert_eq!(named(wanted), name, "{wanted:?}");
    }
}

#[test]
fn a_name_fits_with_its_number() {
    for (letter, chars) in [("a", 60), ("가", 60), ("🛒", 50)] {
        let long = letter.repeat(300);
        assert_eq!(named(&long), letter.repeat(chars));
        for number in [2, 999] {
            let name = numbered(&long, number);
            assert!(name.ends_with(&format!("{letter} {number}")));
            assert!(name.chars().count() <= CHARS && name.len() <= BYTES);
        }
    }
    let cut = format!("{} b", "a".repeat(CHARS - 1));
    assert_eq!(named(&cut), "a".repeat(CHARS - 1));
}

#[test]
fn hangul_in_parts_becomes_whole_syllables() {
    let parts = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} \u{1102}\u{1161}";
    assert_eq!(named(parts), "한글 나");
    assert_eq!(named("한글\u{11ab} 가\u{11a8}"), "한글\u{11ab} 각");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_folder_is_a_project_that_agents_may_edit() {
    let app = installation().await;
    let asked = std::sync::Mutex::new(PathBuf::new());
    let root = app
        .create("가계부", async |root| {
            // Nothing exists while the question is open.
            assert!(!app.place().exists());
            *asked.lock().unwrap() = root;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(root, app.place().join("가계부"));
    assert_eq!(*asked.lock().unwrap(), root);
    assert_eq!(app.place().metadata().unwrap().mode() & 0o777, 0o700);
    assert_eq!(app.grants()[1..], [(root.clone(), true)]);
    let open = |projects: &Projects| {
        let entries = projects.entries().unwrap();
        let entry = entries.iter().find(|entry| entry.root == root).unwrap();
        entry.app.lock().unwrap().edits_enabled()
    };
    assert!(open(&app.projects));

    // The next one of this name gets a number, and so on.
    for number in [2, 3] {
        let next = app.create("가계부", yes).await.unwrap();
        assert_eq!(next, app.place().join(format!("가계부 {number}")));
    }
    let other = folder_key(&root);
    app.projects.remove(&app.dir, &other).unwrap();
    assert_eq!(app.vacancy("가계부").unwrap(), app.place().join("가계부 4"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_yes_nothing_is_made() {
    let app = installation().await;
    for code in ["CANCELLED", "DIALOG", "PROJECT_CONSENT"] {
        assert_eq!(app.create("가계부", async |_| Err(code)).await, Err(code));
        assert!(!app.place().exists());
        assert_eq!(app.grants().len(), 1);
        assert_eq!(app.projects.entries().unwrap().len(), 1);
    }
    // One question at a time, whichever kind it is.
    let second = app.create("가계부", async |_| {
        assert_eq!(app.create("메모", yes).await, Err("BUSY"));
        Err("CANCELLED")
    });
    assert_eq!(second.await, Err("CANCELLED"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_exists_is_never_used() {
    let app = installation().await;
    let place = app.place();
    fs::create_dir(&place).unwrap();
    fs::write(place.join("파일"), "").unwrap();
    symlink("/nowhere", place.join("링크")).unwrap();
    fs::create_dir(place.join("Memo")).unwrap();
    for (wanted, name) in [("파일", "파일 2"), ("링크", "링크 2"), ("memo", "memo 2")] {
        assert_eq!(app.vacancy(wanted).unwrap(), place.join(name));
    }
    // The answer was for one folder. Another one needs another question.
    let taken = app
        .create("메모", async |root| {
            fs::create_dir(root).map_err(|_| "IO")
        })
        .await;
    assert_eq!(taken, Err(TAKEN));
    assert_eq!(app.grants().len(), 1);
    assert!(!place.join("메모 2").exists());

    // The place of a connected folder that is away stays its own.
    let away = app.create("앨범", yes).await.unwrap();
    fs::rename(&away, app.home.join("앨범")).unwrap();
    assert_eq!(app.vacancy("앨범").unwrap(), place.join("앨범 2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_is_something_else_is_refused_in_words() {
    let app = installation().await;
    let (place, elsewhere) = (app.place(), app.home.join("elsewhere"));
    fs::create_dir(&elsewhere).unwrap();
    let refused = async || {
        assert_eq!(app.vacancy("a"), Err(PLACE));
        assert_eq!(app.create("a", yes).await, Err(PLACE));
        assert_eq!(app.grants().len(), 1);
    };
    symlink(&elsewhere, &place).unwrap();
    refused().await;
    fs::remove_file(&place).unwrap();
    symlink(app.home.join("nowhere"), &place).unwrap();
    refused().await;
    fs::remove_file(&place).unwrap();
    fs::write(&place, "a file").unwrap();
    refused().await;
    fs::remove_file(&place).unwrap();

    // It can also turn into one while the question is open.
    let swapped = app.create("a", async |_| symlink(&elsewhere, &place).map_err(|_| "IO"));
    assert_eq!(swapped.await, Err(PLACE));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    fs::remove_file(&place).unwrap();

    // On most Macs this is the same name.
    let other = app.home.join(HOME.to_lowercase());
    fs::create_dir(&other).unwrap();
    if place.exists() {
        refused().await;
    }
    assert!(crate::refusal::text(PLACE).is_some() && crate::refusal::text(TAKEN).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_folder_keeps_apart_from_projects_and_data() {
    let app = installation().await;
    let place = app.place();
    fs::create_dir(&place).unwrap();
    installed::grants::add(&app.dir, &place, false).unwrap();
    assert_eq!(app.vacancy("a"), Err("PROJECT_OVERLAP"));
    installed::grants::remove(&app.dir, &place).unwrap();
    assert!(app.vacancy("a").is_ok());

    // A folder that cannot be connected does not stay behind.
    fs::remove_dir(&place).unwrap();
    let host = app.dir.join("host.json");
    let saved = fs::read_to_string(&host).unwrap();
    let broken = app.create("a", async |_| fs::write(&host, "").map_err(|_| "IO"));
    assert_eq!(broken.await, Err("HOST_CONFIG"));
    assert!(!place.exists());
    fs::write(&host, saved).unwrap();
    assert!(app.create("a", yes).await.is_ok());
}

/// This looks at the request alone. A test that sent it on would work in the
/// real home folder and ask the person at this Mac as soon as a rule breaks.
#[test]
fn only_a_name_is_taken_from_the_page() {
    for body in [
        json!({"action":"create"}),
        json!({"action":"create","name":1}),
        json!({"action":"create","name":"a","workspace":"/tmp"}),
        json!({"action":"name","name":"a","home":"/tmp"}),
        json!({"action":"name","name":"a".repeat(5000)}),
    ] {
        assert_eq!(asked(&body), Some(Err("INVALID_INPUT")), "{body}");
    }
    for (action, making) in [("name", false), ("create", true)] {
        let body = json!({"action":action,"name":"a"});
        assert_eq!(asked(&body), Some(Ok((making, "a"))));
    }
    for body in [
        json!({"action":"choose"}),
        json!({"action":"register","workspace":"/tmp"}),
    ] {
        assert_eq!(asked(&body), None);
    }
}

#[tokio::test]
async fn nobody_is_asked_unless_the_app_runs_on_a_port_of_its_own() {
    assert_eq!(installed::active_port(), None);
    assert_eq!(consent("/nowhere".into()).await, Err("PROJECT_CONSENT"));
}

/// The settings of the user are read for the name of the author and for
/// nothing else. Each case runs in a process of its own with its own HOME.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_folder_starts_as_a_repository_when_git_can_make_one() {
    const FLAG: &str = "NEW_FOLDER_GIT";
    const NEUTRAL: &str = "Quorum <quorum@localhost>";
    let Ok(case) = std::env::var(FLAG) else {
        for case in [
            "Known <known@example.invalid>",
            NEUTRAL,
            "no git",
            "broken git",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (home, bin) = (tmp.path().join("home"), tmp.path().join("bin"));
            let (hooks, ran) = (tmp.path().join("hooks"), tmp.path().join("ran"));
            for dir in [&home, &bin, &hooks] {
                fs::create_dir(dir).unwrap();
            }
            match case {
                "no git" => {}
                "broken git" => symlink("/usr/bin/false", bin.join("git")).unwrap(),
                _ => symlink(tools::locate("git").unwrap(), bin.join("git")).unwrap(),
            }
            for hook in ["pre-commit", "commit-msg", "post-commit"] {
                let script = format!("#!/bin/sh\n: > '{}'\nexit 1\n", ran.display());
                fs::write(hooks.join(hook), script).unwrap();
                fs::set_permissions(hooks.join(hook), fs::Permissions::from_mode(0o700)).unwrap();
            }
            let user = match case.starts_with("Known") {
                true => "[user]\nname=Known\nemail=known@example.invalid\n",
                false => "[user]\nname=Half\n",
            };
            let settings = format!(
                "{user}[init]\ndefaultBranch=trunk\ntemplateDir={hooks}\n[core]\nhooksPath={hooks}\n\
                 [commit]\ngpgSign=true\n[gpg]\nprogram=/usr/bin/false\n",
                hooks = hooks.display()
            );
            fs::write(home.join(".gitconfig"), &settings).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(std::thread::current().name().unwrap())
                .env_clear()
                .env(FLAG, case)
                .env("HOME", &home)
                .env("PATH", &bin)
                .status()
                .unwrap();
            assert!(status.success(), "{case}");
            assert!(!ran.exists(), "{case}: a hook ran");
            assert_eq!(
                fs::read_to_string(home.join(".gitconfig")).unwrap(),
                settings
            );
            assert_eq!(fs::read_dir(&home).unwrap().count(), 1, "{case}");
        }
        return;
    };
    let app = installation().await;
    let root = app.create("가계부", yes).await.unwrap();
    assert_eq!(app.grants()[1..], [(root.clone(), true)]);
    if case.ends_with(" git") {
        return assert!(!root.join(".git").exists());
    }
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new(tools::locate("git").unwrap());
        let out = git.arg("-C").arg(&root).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let commit = git(&["log", "--format=%an <%ae>|%cn <%ce>|%s"]);
    assert_eq!(commit, format!("{case}|{case}|Initial commit"));
    assert_eq!(git(&["ls-tree", "-r", "HEAD"]), "");
    assert_eq!(git(&["branch", "--show-current"]), "main");
    assert_eq!(git(&["status", "--porcelain"]), "");
    // The name was for this commit only.
    let own = fs::read_to_string(root.join(".git/config")).unwrap();
    assert!(!own.contains("user") && !root.join(".git/hooks").exists());
}
