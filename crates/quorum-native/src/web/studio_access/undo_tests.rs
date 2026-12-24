//! Undo requests of a paired device from the click to the files. Tests set the
//! answer that somebody gives at the Mac and read what was asked there.
use super::{remote_policy::MAC, *};
use crate::undo::{self, Touched};
use std::{
    fs,
    path::{Path, PathBuf},
};

const DEVICE: &str = "0123456789abcdef0123456789abcdef";

pub(super) struct Mac {
    pub(super) app: Archive,
    root: PathBuf,
    data: PathBuf,
    _dir: tempfile::TempDir,
}

impl Mac {
    /// A project with one commit and a session whose run has ended.
    pub(super) fn new(files: &[&str]) -> Self {
        MAC.take();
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
                installed: Some(host(&base)),
            },
            data: base.join("data"),
            root,
            _dir: dir,
        };
        for file in files {
            mac.write(file, "one\n");
        }
        git(&mac.root, &["init", "-q", "-b", "main"]);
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
    pub(super) fn record(mut self, change: impl FnOnce(&mut Value)) -> Self {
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

    fn commit(&self, message: &str) {
        git(&self.root, &["add", "-A"]);
        git(&self.root, &["commit", "-qm", message]);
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
    pub(super) async fn send(&self, action: &str, body: Value) -> (u16, Value, Vec<String>) {
        self.send_from(Arc::new(|| true), action, body).await
    }

    async fn send_from(
        &self,
        active: Active,
        action: &str,
        body: Value,
    ) -> (u16, Value, Vec<String>) {
        let request = Request::builder()
            .method("POST")
            .uri(format!("/api/rooms/r/{action}"))
            .header("x-quorum-auth", format!("studio.{DEVICE}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(body.to_string())))
            .unwrap();
        let answer = dispatch(&self.app, request, DEVICE.into(), "Phone".into(), active).await;
        let status = answer.status().as_u16();
        let bytes = answer.into_body().collect().await.unwrap().to_bytes();
        let asked = MAC.with_borrow_mut(|screen| std::mem::take(&mut screen.asked));
        (status, serde_json::from_slice(&bytes).unwrap(), asked)
    }
}

pub(super) fn host(base: &Path) -> crate::installed::Host {
    crate::installed::Host {
        events: Default::default(),
        port: 0,
        browsers: base.join("local-auth.json"),
        started: "test".into(),
        version: "asset".into(),
        binary_version: "runtime".into(),
    }
}

fn git(root: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    assert!(done.unwrap().status.success(), "{args:?}");
}

pub(super) fn allow(answer: bool) {
    MAC.with_borrow_mut(|screen| screen.answer = answer);
}

/// This happens while the next question is open.
pub(super) fn meanwhile(change: impl FnOnce() + 'static) {
    MAC.with_borrow_mut(|screen| screen.meanwhile = Some(Box::new(change)));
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
async fn a_yes_counts_only_for_what_the_question_showed() {
    type Change = fn(&Path);
    let changes: [(Change, &str); 3] = [
        (
            |root| fs::write(root.join("a.js"), "mine\n").unwrap(),
            "mine\n",
        ),
        (|root| fs::remove_file(root.join("a.js")).unwrap(), ""),
        (|root| git(root, &["commit", "-qam", "later"]), "two\n"),
    ];
    for (change, text) in changes {
        let mac = Mac::new(&["a.js", "b.js"])
            .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
            .await;
        allow(true);
        let root = mac.root.clone();
        meanwhile(move || change(&root));
        let (status, told, asked) = mac.send("rollback", undo(&["a.js"])).await;
        assert_eq!((status, asked.len()), (409, 1), "{told}");
        assert_eq!(told["code"], "STALE_RUN");
        assert_eq!(
            fs::read_to_string(mac.root.join("a.js")).unwrap_or_default(),
            text
        );
    }
    // What happens to the other files does not matter.
    let mac = Mac::new(&["a.js", "b.js"])
        .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
        .await;
    allow(true);
    let root = mac.root.clone();
    meanwhile(move || fs::write(root.join("b.js"), "mine\n").unwrap());
    let (status, told, _) = mac.send("rollback", undo(&["a.js"])).await;
    assert_eq!(status, 200, "{told}");
    assert_eq!([mac.read("a.js"), mac.read("b.js")], ["one\n", "mine\n"]);
}

#[tokio::test]
async fn the_host_refuses_a_file_that_changed_after_the_last_look() {
    let mac = Mac::new(&["a.js", "b.js"])
        .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
        .await;
    mac.write("b.js", "mine\n");
    // As after a yes, without any look of the device channel.
    let app = &mac.app;
    let (body, none) = (undo(&["a.js", "b.js"]), None);
    let answer = classic::Request {
        last_event_id: None,
        method: "POST",
        path: "/api/rooms/r/rollback",
        query: "",
        range: "",
        body: &body,
        projects: app.projects.as_ref().unwrap(),
        accounts: &app.accounts,
        host: app.installed.as_ref().unwrap(),
        pass: "studio.test",
        key: "",
        version: "asset",
        active_device: none,
    }
    .serve()
    .await;
    assert_eq!(answer.status(), 409);
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    let told: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(told["code"], "UNDO_CONFLICT");
    assert_eq!([mac.read("a.js"), mac.read("b.js")], ["two\n", "mine\n"]);
}

#[tokio::test]
async fn a_device_that_is_gone_hears_nothing_about_the_project() {
    let mac = Mac::new(&["a.js", "b.js"])
        .step("two\n", &["a.js", "b.js"], &["a.js", "b.js"])
        .await;
    mac.write("b.js", "mine\n");
    allow(true);
    let mut other = undo(&["a.js"]);
    other["runId"] = json!("run-2");
    let many = vec!["a-long-name.js".repeat(8); 1_000];
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    let gone = "이 기기에서 사용할 수 없거나 Mac의 승인이 필요합니다.";
    for body in [
        undo(&["b.js"]),
        undo(&["c.js"]),
        undo(&[".env"]),
        undo(&many),
        other,
    ] {
        // It is there when the request comes in, and never after that.
        let first = std::sync::atomic::AtomicBool::new(true);
        let once = move || first.swap(false, std::sync::atomic::Ordering::SeqCst);
        let (status, told, asked) = mac.send_from(Arc::new(once), "rollback", body).await;
        assert_eq!(status, 403);
        assert_eq!(told, json!({"code":"LOCAL_REQUIRED","error":gone}));
        assert!(asked.is_empty(), "{asked:?}");
    }
    // Gone while the question is open.
    let here = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = here.clone();
    let active = Arc::new(move || flag.load(std::sync::atomic::Ordering::SeqCst));
    meanwhile(move || here.store(false, std::sync::atomic::Ordering::SeqCst));
    let (status, told, asked) = mac.send_from(active, "rollback", undo(&["a.js"])).await;
    assert_eq!((status, asked.len()), (403, 1));
    assert_eq!(told["error"], gone);
    assert_eq!(mac.read("a.js"), "two\n");
}

#[tokio::test]
async fn an_error_of_the_inner_look_brings_no_names_along() {
    let list = json!({"code":"UNDO_NO_RECORD","paths":[{"path":"private.key"}],
        "error":"남아 있지 않습니다. 해당 파일: private.key","blockedBy":"other"});
    let answer = reply(409, "application/json", list.to_string());
    let answer = looked_up(answer).await.unwrap_err();
    assert_eq!(answer.status(), 409);
    let bytes = answer.into_body().collect().await.unwrap().to_bytes();
    let told: Value = serde_json::from_slice(&bytes).unwrap();
    let code = "UNDO_NO_RECORD";
    assert_eq!(told, json!({"error":errors::text(code),"code":code}));
    let answer = reply(200, "application/json", r#"{"files":[]}"#);
    assert_eq!(looked_up(answer).await.ok(), Some(json!({"files":[]})));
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
