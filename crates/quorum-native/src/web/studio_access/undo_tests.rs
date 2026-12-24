//! Undo requests of a paired device from the click to the files. Tests set the
//! answer that somebody gives at the Mac and read what was asked there.
use super::{remote_policy::MAC, *};
use crate::undo::{self, Touched};
use std::{fs, path::PathBuf};

const DEVICE: &str = "0123456789abcdef0123456789abcdef";

struct Mac {
    app: Archive,
    root: PathBuf,
    data: PathBuf,
    _dir: tempfile::TempDir,
}

impl Mac {
    /// A project with one commit and a session whose run has ended.
    fn new(files: &[&str]) -> Self {
        MAC.set((false, Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        fs::create_dir(&root).unwrap();
        let mac = Self {
            app: Archive {
                host: String::new(),
                key: "private-host-key".into(),
                rooms: Bytes::new(),
                projects: None,
                accounts: Default::default(),
                installed: Some(crate::installed::Host {
                    events: Default::default(),
                    port: 0,
                    browsers: base.join("local-auth.json"),
                    started: "test".into(),
                    version: "asset".into(),
                    binary_version: "runtime".into(),
                }),
            },
            data: base.join("data"),
            root,
            _dir: dir,
        };
        for file in files {
            mac.write(file, "one\n");
        }
        mac.git(&["init", "-q", "-b", "main"]);
        mac.commit("start");
        let workspace = json!(mac.root);
        mac.record(|data| {
            data["rooms"] = json!([{"id":"r","name":"R","workspace":workspace,"messages":[],
                "tasks":[],"history":[],"nativeCheckpoints":[],
                "nativeRun":{"id":"run-1","batch":"b","classic":true,"write":true,"status":"done",
                    "steps":[{"role":"work","write":true,"status":"done"}]}}]);
        })
    }

    /// Changes the stored sessions while the app is closed.
    fn record(mut self, change: impl FnOnce(&mut Value)) -> Self {
        let open = || {
            let roots = vec![self.root.clone()];
            Projects::from_args(&self.data, roots, true, None).unwrap()
        };
        if self.app.projects.take().is_none() {
            drop(open());
        }
        let mut store = crate::storage::Store::new(&self.store());
        let mut data = store.open(&self.root, false).unwrap().unwrap();
        change(&mut data);
        store.persist(&data).unwrap();
        drop(store);
        self.app.projects = Some(Arc::new(open()));
        self
    }

    fn store(&self) -> PathBuf {
        self.data.join("native-rooms.json")
    }

    fn git(&self, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output();
        assert!(done.unwrap().status.success(), "{args:?}");
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.root.join(file)).unwrap()
    }

    /// One step of the run. Its tools reported the files in `named`, and
    /// nobody knows who changed the others.
    async fn step(self, text: &str, files: &[&str], named: &[&str]) -> Self {
        let before = undo::snapshot(&self.root).await;
        for file in files {
            self.write(file, text);
        }
        let touched = Touched::default();
        for file in named {
            let input = json!({"file_path":self.root.join(file)});
            let tool = json!({"type":"tool_use","name":"Edit","input":input});
            let event = json!({"type":"assistant","message":{"content":[tool]}});
            touched.observe("claude", None, &event);
        }
        let done = undo::finish(before, &self.root, &self.root, &self.store(), &touched).await;
        let mut row = done.unwrap().0.row;
        row["batch"] = json!("b");
        row["runId"] = json!("run-1");
        row["index"] = json!(0);
        self.record(|data| {
            let records = data["rooms"][0]["nativeCheckpoints"].as_array_mut();
            records.unwrap().insert(0, row);
        })
    }

    /// What the device gets, and what was asked at the Mac for it.
    async fn send(&self, action: &str, body: Value) -> (u16, Value, Vec<String>) {
        let request = Request::builder()
            .method("POST")
            .uri(format!("/api/rooms/r/{action}"))
            .header("x-quorum-auth", format!("studio.{DEVICE}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(body.to_string())))
            .unwrap();
        let active: Active = Arc::new(|| true);
        let answer = dispatch(&self.app, request, DEVICE.into(), "Phone".into(), active).await;
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        let asked = MAC.with_borrow_mut(|(_, asked)| std::mem::take(asked));
        (status, serde_json::from_slice(&bytes).unwrap(), asked)
    }
}

fn allow(answer: bool) {
    MAC.with_borrow_mut(|mac| mac.0 = answer);
}

fn undo(files: &[&str]) -> Value {
    json!({"runId":"run-1","files":files})
}

const OWN: &str = "직접 고친 내용도 함께 바뀔 수 있는 파일";
const COMMITTED: &str = "이 실행 뒤에 새 커밋이 생겼거나 브랜치가 바뀌었습니다.";

#[tokio::test]
async fn a_device_takes_files_back_and_brings_them_again_after_one_question_each() {
    let mac = Mac::new(&["src/a.js", "src/b.js"])
        .step(
            "two\n",
            &["src/a.js", "src/b.js"],
            &["src/a.js", "src/b.js"],
        )
        .await;
    let (status, _, asked) = mac.send("rollback", undo(&["src/a.js"])).await;
    assert_eq!((status, asked.len()), (403, 1));
    assert_eq!(mac.read("src/a.js"), "two\n");
    allow(true);
    let (status, told, asked) = mac.send("rollback", undo(&["src/a.js"])).await;
    assert_eq!((status, asked.len()), (200, 1), "{told}");
    assert!(asked[0].contains("\"src/a.js\"") && !asked[0].contains("src/b.js"));
    assert!(!asked[0].contains(OWN) && !asked[0].contains(COMMITTED));
    assert_eq!(
        [mac.read("src/a.js"), mac.read("src/b.js")],
        ["one\n", "two\n"]
    );
    let mut redo = undo(&["src/a.js"]);
    redo["redo"] = json!(true);
    let (status, told, asked) = mac.send("rollback", redo).await;
    assert_eq!((status, asked.len()), (200, 1), "{told}");
    assert_eq!(mac.read("src/a.js"), "two\n");
}

#[tokio::test]
async fn the_question_names_the_files_that_can_hold_other_work() {
    let mac = Mac::new(&["a.js", "both.js", "notes.md"])
        .step(
            "two\n",
            &["a.js", "both.js", "notes.md"],
            &["a.js", "both.js"],
        )
        .await;
    // Only this step tells that somebody else wrote it as well.
    let mac = mac.step("three\n", &["both.js"], &[]).await;
    let own = |prompt: &str| -> Vec<String> {
        let part = prompt.split_once(OWN).map_or("", |(_, rest)| rest);
        let part = part.split_once("\n\n").unwrap_or_default().0;
        part.lines().skip(1).map(String::from).collect()
    };
    let all = ["a.js", "both.js", "notes.md"];
    let (_, _, asked) = mac.send("rollback", undo(&all)).await;
    assert_eq!(own(&asked[0]), ["\"both.js\"", "\"notes.md\""], "{asked:?}");
    assert!(asked[0].contains("파일  1개\n\"a.js\"\n"), "{asked:?}");
    let (_, _, asked) = mac.send("rollback", undo(&["a.js"])).await;
    assert!(own(&asked[0]).is_empty(), "{asked:?}");
    // The way back can hold the same work.
    allow(true);
    let (status, told, _) = mac.send("rollback", undo(&all)).await;
    assert_eq!(status, 200, "{told}");
    let mut redo = undo(&all);
    redo["redo"] = json!(true);
    let (_, _, asked) = mac.send("rollback", redo).await;
    assert_eq!(own(&asked[0]), ["\"both.js\"", "\"notes.md\""], "{asked:?}");
}

#[tokio::test]
async fn the_question_says_that_the_project_went_on_to_another_commit() {
    let mac = Mac::new(&["a.js", "b.js"])
        .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
        .await;
    let (_, _, asked) = mac.send("rollback", undo(&["a.js"])).await;
    assert!(!asked[0].contains(COMMITTED), "{asked:?}");
    mac.commit("later");
    allow(true);
    let (status, told, asked) = mac.send("rollback", undo(&["a.js"])).await;
    assert_eq!(status, 200, "{told}");
    assert!(asked[0].contains(COMMITTED), "{asked:?}");
    assert_eq!(mac.read("a.js"), "one\n");
}

#[tokio::test]
async fn nobody_is_asked_about_an_undo_that_cannot_happen() {
    let mac = Mac::new(&["a.js", "b.js"])
        .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
        .await;
    mac.write("b.js", "mine\n");
    allow(true);
    let mut redo = undo(&["a.js"]);
    redo["redo"] = json!(true);
    let mut other = undo(&["a.js"]);
    other["runId"] = json!("run-2");
    for (body, code, words) in [
        (undo(&["a.js", "b.js"]), "UNDO_CONFLICT", "해당 파일: b.js"),
        (undo(&["a.js", "c.js"]), "STALE_RUN", "해당 파일: c.js"),
        (redo, "STALE_RUN", "해당 파일: a.js"),
        (other, "UNDO_NO_RECORD", "이전 내용이 남아 있지 않아"),
    ] {
        let (status, told, asked) = mac.send("rollback", body).await;
        assert_eq!((status, &told["code"]), (409, &json!(code)), "{told}");
        assert!(told["error"].as_str().unwrap().contains(words), "{told}");
        assert!(asked.is_empty(), "{asked:?}");
    }
    assert_eq!([mac.read("a.js"), mac.read("b.js")], ["two\n", "mine\n"]);
}

#[tokio::test]
async fn an_undo_whose_files_do_not_fit_into_the_question_is_left_to_the_mac() {
    let mac = Mac::new(&["a.js"]);
    let files: Vec<_> = (0..40).map(|i| format!("src/part-{i}/index.js")).collect();
    let files: Vec<_> = files.iter().map(String::as_str).collect();
    let mac = mac.step("two\n", &files, &files).await;
    allow(true);
    let deep = format!("{}/index.js", ["deep"; 400].join("/"));
    let many: Vec<_> = (0..900)
        .map(|i| format!("{}/{i}.js", "part-".repeat(12)))
        .collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    for files in [&files[..], &[&deep], &many] {
        let (status, told, asked) = mac.send("rollback", undo(files)).await;
        assert_eq!((status, &told["code"]), (403, &json!("LOCAL_REQUIRED")));
        assert_eq!(
            told["error"],
            "파일이 많거나 경로가 길어 이 기기에서는 되돌릴 수 없습니다. 파일을 줄이거나 Mac에서 되돌리세요."
        );
        assert!(asked.is_empty(), "{asked:?}");
        let mut redo = undo(files);
        redo["redo"] = json!(true);
        if files.len() < 900 {
            let (_, told, _) = mac.send("rollback", redo).await;
            let text = told["error"].as_str().unwrap();
            assert!(
                text.contains("되돌리기를 취소할 수 없습니다. Mac에서"),
                "{text}"
            );
        }
    }
    // What fits stands there in full.
    let (status, _, asked) = mac.send("rollback", undo(&files[..12])).await;
    assert_eq!(status, 200);
    for file in &files[..12] {
        assert!(asked[0].contains(&format!("\n\"{file}\"\n")), "{asked:?}");
    }
}
