//! A room with one ended run for tests of everything that can follow it.
use super::super::devtools;
use super::*;
use crate::{
    accounts::Accounts,
    projects::{Project, Projects},
    studio::dispatch::facts,
};
use std::sync::Arc;

pub(super) struct Lab {
    root: tempfile::TempDir,
    projects: Projects,
    accounts: Accounts,
}

impl Lab {
    /// A room whose edit is finished while its review could not run tests.
    pub(super) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let data = root.path().join("data");
        let projects = Projects::from_args(&data, vec![project], true, None).unwrap();
        let lab = Self {
            root,
            projects,
            accounts: Accounts::default(),
        };
        lab.edit(|room, project| {
            *room = json!({"id":"r","name":"R","workspace":project,"coordinator":"codex","history":[],
                "tasks":[{"id":"t","runId":"first","workflowId":"batch","agent":"codex","status":"done",
                    "title":"합계 고치기","messages":[]}],
                "messages":[
                    {"id":"q","author":"user","text":"합계를 고쳐줘","runId":"first"},
                    {"id":"a","author":"claude","text":"검토 결과","runId":"first","nativeBatch":"batch",
                     "nativeStep":"review","nativeFindings":[],"nativeChecks":[{"id":"r1","basis":"command",
                        "status":"not_run","evidence":"실행하지 못했습니다","recheckCommand":"npm test"}]}],
                "nativeRun":{"id":"first","batch":"batch","classic":true,"mode":"work","text":"합계를 고쳐줘",
                    "write":true,"requiresEdit":true,"isolated":false,"status":"failed","error":"REVIEW_BLOCKED",
                    "pool":["codex","claude"],"coordinator":"codex","profiles":{},
                    "requirements":[{"id":"r1","criterion":"합계가 맞다"}],
                    "steps":[{"stepId":"edit","taskId":"t","role":"work","agent":"codex","write":true,
                              "status":"done","dependsOn":[],"instruction":"고치기","requirementIds":["r1"]},
                             {"stepId":"review","role":"review","agent":"claude","write":false,
                              "status":"failed","error":"REVIEW_BLOCKED","dependsOn":["edit"],
                              "requirementIds":["r1"],"instruction":"검토"}]}});
        });
        lab
    }

    /// The review has read the edit and passed it, but nobody may run the tests.
    pub(super) fn unproven() -> Self {
        let lab = Self::new();
        lab.edited(&["cart.js"]);
        lab.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["status"] = json!("done");
            run["error"] = Value::Null;
            run["steps"][1]["status"] = json!("done");
            run["steps"][1]["error"] = Value::Null;
            let proof = json!({"status":"unverified","cause":"permission_tests","detail":null,
                "open":[{"id":"project-check","kind":"check","label":"프로젝트 검사",
                    "evidence":"","command":"npm test"}],"notes":[],"checks":null,"reviewed":true});
            run["steps"][1]["proof"] = proof.clone();
            run["proof"] = proof;
            room["messages"][1]["nativeChecks"] = json!([{"id":"r1","basis":"inspection",
                "status":"passed","evidence":"cart.js:1"}]);
        });
        lab
    }

    /// The user gives this permission in the settings of the room.
    pub(super) fn permits_tests(&self, allowed: bool) {
        self.edit(|room, project| {
            room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
                "fullAccess":false,"allowTestShell":allowed,"computerUse":false});
        });
    }

    pub(super) fn shared(&self) -> Shared {
        self.projects.entries().unwrap()[0].app.clone()
    }

    pub(super) fn with(&self, change: impl FnOnce(&mut Studio)) {
        change(&mut self.shared().lock().unwrap());
    }

    pub(super) fn edit(&self, change: impl FnOnce(&mut Value, &Path)) {
        self.with(|s| {
            let project = s.project.clone();
            if rows(&s.data["rooms"]).is_empty() {
                s.data["rooms"] = json!([{}]);
            }
            change(&mut s.data["rooms"][0], &project);
        });
    }

    /// The project is a repository, and this is in its last commit.
    pub(super) fn commit(&self) {
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            let project = self.look(|s| s.project.clone());
            let mut git = std::process::Command::new("git");
            let done = git.current_dir(project).args(who).args(args).output();
            assert!(done.unwrap().status.success(), "{args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    }

    pub(super) fn write(&self, file: &str, text: &str) {
        self.edit(|_, project| {
            let path = project.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        });
    }

    /// The edit of the current run left these files, and its card lists them.
    pub(super) fn edited(&self, files: &[&str]) {
        for file in files {
            self.write(file, "of the run\n");
        }
        self.edit(|room, _| {
            let change = |path: &&str| json!({"path":path,"kind":"modify","undone":false});
            let changes: Vec<_> = files.iter().map(change).collect();
            let run = &mut room["nativeRun"];
            for step in run["steps"].as_array_mut().unwrap() {
                if step["write"] == true {
                    step["changed"] = json!(true);
                    step["undo"] = json!("partial");
                }
            }
            let (batch, id) = (run["batch"].clone(), run["id"].clone());
            room["nativeCheckpoints"] =
                json!([{"id":"c","batch":batch,"runId":id,"changes":changes}]);
        });
        self.show();
    }

    /// The card of the current run appears, about the files as they are now.
    pub(super) fn show(&self) {
        let shared = self.shared();
        elsewhere(|| facts::record(&shared, "r"));
    }

    /// The same run while its review is going on.
    pub(super) fn reviewing() -> Self {
        let lab = Self::new();
        lab.start("review");
        lab
    }

    /// This step of the current run is at work, but no CLI is.
    pub(super) fn start(&self, step: &str) {
        self.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["status"] = json!("running");
            run["error"] = Value::Null;
            for st in array(&mut run["steps"]).unwrap() {
                if st["stepId"] == step {
                    st["status"] = json!("running");
                    st["error"] = Value::Null;
                }
            }
        });
        self.with(|s| {
            let live = crate::studio::Live::new(tokio::sync::watch::channel(false).0);
            s.active.insert("r".into(), live);
        });
    }

    /// The review found something the automatic rounds could not solve.
    pub(super) fn with_finding() -> Self {
        let lab = Self::new();
        lab.edit(|room, _| {
            room["messages"][1]["nativeFindings"] =
                json!([{"id":"r1","evidence":"할인이 두 번 적용됩니다."}]);
            room["nativeRun"]["repairCount"] = json!(3);
            room["nativeRun"]["repairStalled"] = json!(true);
            room["nativeRun"]["steps"][1]["reviewStop"] = json!("stalled");
        });
        lab
    }

    fn call<'a>(&'a self, entry: &'a Arc<Project>, action: &'a str, body: &'a Value) -> Call<'a> {
        Call {
            owner: "local",
            method: "POST",
            path: "/api/rooms/r",
            query: "",
            room: "r",
            action,
            range: "",
            body,
            projects: &self.projects,
            entry,
            accounts: &self.accounts,
            root: self.root.path(),
        }
    }

    /// Whether this message is a command of the project.
    pub(super) fn commands(&self, body: Value) -> bool {
        let entries = self.projects.entries().unwrap();
        let call = self.call(&entries[0], "message", &body);
        elsewhere(|| command_for_request(&call)).unwrap().is_some()
    }

    pub(super) fn send(&self, action: &str, body: Value) -> Result<Value> {
        self.send_while(action, body, || {})
    }

    /// Something else happens before the store is locked for this request.
    /// The driver of a started run never gets a turn on this thread. End it
    /// before a CLI starts and return what was admitted.
    pub(super) fn send_while(
        &self,
        action: &str,
        body: Value,
        meanwhile: impl FnOnce(),
    ) -> Result<Value> {
        let entries = self.projects.entries().unwrap();
        let call = self.call(&entries[0], action, &body);
        let confirmed = elsewhere(|| run_action::ready(&call))?;
        meanwhile();
        let result = change(&call, None, confirmed);
        self.halt();
        result
    }

    /// A click that changes the session and starts nothing.
    pub(super) fn settle(&self, run: &str) -> Result<Value> {
        self.acknowledge(json!({"runId":run}))
    }

    /// The click that takes this back.
    pub(super) fn unsettle(&self, run: &str) -> Result<Value> {
        self.acknowledge(json!({"runId":run,"undo":true}))
    }

    fn acknowledge(&self, body: Value) -> Result<Value> {
        let entries = self.projects.entries().unwrap();
        let call = self.call(&entries[0], "ack-failure", &body);
        rooms::handle(&mut entries[0].app.lock().unwrap(), &call, None)
    }

    /// A click on a private copy, for example to bring it into the project
    /// once more.
    pub(super) async fn on_copy(&self, action: &str) -> Result<Value> {
        let body = json!({"runId":self.run()["id"],"confirmed":true});
        self.on_files(action, body).await
    }

    /// A click on the files of a run. Its answer is the last thing that this
    /// future waits for, so the driver of a started run has had no turn yet.
    pub(super) async fn on_files(&self, action: &str, body: Value) -> Result<Value> {
        let entries = self.projects.entries().unwrap();
        let call = self.call(&entries[0], action, &body);
        let result = devtools::route(&call).await.unwrap();
        self.halt();
        result
    }

    pub(super) fn halt(&self) {
        self.with(|s| {
            if let Some(live) = s.active.remove("r") {
                live.stop.send_replace(true);
            }
        });
    }

    /// The real dispatcher carries out the current run. Nothing in it may be
    /// left for an agent.
    pub(super) fn drive(&self) -> Value {
        self.dispatch(false)
    }

    /// The current run ends before it goes on: the user has pressed stop, or
    /// the host is about to exit.
    pub(super) fn cut_off(&self, by_user: bool) -> Value {
        self.edit(|room, _| room["nativeRun"]["stopping"] = json!(by_user));
        self.dispatch(true)
    }

    fn dispatch(&self, ends: bool) -> Value {
        let (stop, rx) = tokio::sync::watch::channel(ends);
        self.with(|s| {
            s.active.insert("r".into(), crate::studio::Live::new(stop));
        });
        let shared = self.shared();
        elsewhere(|| crate::studio::dispatch::drive(shared, "r".into(), rx));
        self.run()
    }

    /// The session comes from a backup, as far as its runs are concerned.
    pub(super) fn bring_back(&self) {
        self.edit(|room, _| {
            crate::storage::import_room(room).unwrap();
            crate::studio::disarm(room).unwrap();
        });
    }

    /// The host starts again and reads what it had saved.
    pub(super) fn reopen(&self) {
        self.with(|s| {
            for room in s.data["rooms"].as_array_mut().unwrap() {
                let (project, file) = (s.project.clone(), s.file.clone());
                crate::studio::settle_interrupted(room, "INTERRUPTED", &project, &file).unwrap();
            }
        });
    }

    /// The app was closed and starts again with what is on the disk.
    pub(super) async fn restarted(self) -> Self {
        let shared = self.shared();
        let project = self.look(|s| s.project.clone());
        drop(self.projects);
        // Its last run ends first.
        while Arc::strong_count(&shared) > 1 {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        drop(shared);
        let data = self.root.path().join("data");
        let projects = Projects::from_args(&data, vec![project], true, None).unwrap();
        Self {
            root: self.root,
            projects,
            accounts: self.accounts,
        }
    }

    /// A note from the composer while the run is going on.
    pub(super) fn steer(&self, text: &str) -> Result<Value> {
        self.with(|s| {
            let live = crate::studio::Live::new(tokio::sync::watch::channel(false).0);
            s.active.insert("r".into(), live);
        });
        self.send("steer", json!({"text":text}))
    }

    /// What the question on this Mac shows for a click on a paired device.
    pub(super) fn said(&self, body: &Value) -> Value {
        answers::said(&self.projects, "/api/rooms/r/message", body)
    }

    /// The tasks of a waiting plan that this request of a paired device can
    /// start.
    pub(super) fn startable(&self, action: &str, body: &Value) -> Vec<Value> {
        plan_choice::startable(&self.projects, &format!("/api/rooms/r/{action}"), body)
    }

    pub(super) fn act(&self, body: Value) -> Result<Value> {
        self.send("run-action", body)
    }

    /// What the composer sends for a typed message.
    pub(super) fn say(&self, text: &str) -> Value {
        let body = json!({"text":text,"mode":"auto","computerUse":false});
        self.send("message", body).unwrap();
        self.run()
    }

    /// The coordinator answers the last message.
    pub(super) fn decide(&self, decision: Value) -> Result<Value> {
        let entries = self.projects.entries().unwrap();
        let mut s = entries[0].app.lock().unwrap();
        commit_decision(&mut s, "r", 0, &decision.to_string(), None)?;
        Ok(s.data["rooms"][0]["nativeRun"].clone())
    }

    /// A later question in the same room, answered normally.
    pub(super) fn answer(&self) {
        self.edit(|room, _| {
            let mut next = json!({"id":"question","batch":"other","write":false,"deciding":false});
            run_action::keep_open(room, &next);
            archive(room).unwrap();
            next["classic"] = json!(true);
            next["mode"] = json!("discuss");
            next["status"] = json!("done");
            next["steps"] =
                json!([{"stepId":"answer","role":"work","agent":"claude","status":"done"}]);
            room["nativeRun"] = next;
        });
    }

    /// End the current run as if every step had answered.
    pub(super) fn finish(&self) {
        self.edit(|room, _| {
            let run = &mut room["nativeRun"];
            run["status"] = json!("done");
            for step in run["steps"].as_array_mut().unwrap() {
                step["status"] = json!("done");
            }
        });
    }

    /// The host may edit this project, or may not any more.
    pub(super) fn permit_edits(&self, on: bool) {
        self.with(|s| s.edits = on);
    }

    /// The room is shared with a paired device from now on.
    pub(super) fn share(&self) {
        self.with(|s| s.set_shared(vec!["r".into()]));
    }

    pub(super) fn unshare(&self) {
        self.with(|s| s.set_shared(Vec::new()));
    }

    /// The room allows tests, and its run was admitted with them.
    pub(super) fn permit_tests(&self) {
        self.edit(|room, project| {
            room["nativeClassicAccess"] = json!({"roomId":"r","workspace":project,
                "fullAccess":false,"allowTestShell":true,"computerUse":false});
            let run = &mut room["nativeRun"];
            run["nativeAccess"] =
                json!({"workspace":project,"fullAccess":false,"allowTestShell":true});
            if run["isolated"] == true {
                run["nativeAccess"]["isolated"] = json!(true);
            }
        });
    }

    pub(super) fn may_edit(&self) -> bool {
        self.look(|s| editing::may_join(s, &s.data["rooms"][0]))
    }

    pub(super) fn look<T>(&self, read: impl FnOnce(&Studio) -> T) -> T {
        read(&self.shared().lock().unwrap())
    }

    pub(super) fn room(&self) -> Value {
        self.look(|s| s.data["rooms"][0].clone())
    }

    pub(super) fn run(&self) -> Value {
        self.room()["nativeRun"].clone()
    }

    pub(super) fn list(&self) -> Value {
        rooms::list(&self.projects).unwrap()
    }

    pub(super) fn view(&self) -> Value {
        self.look(|s| rooms::view(s, "r").unwrap())
    }

    pub(super) fn actions(&self) -> Vec<String> {
        ids(&self.view()["run"]["outcome"]["actions"])
    }
}

/// Another thread waits, so that no driver gets a turn on this one.
pub(super) fn elsewhere<T: Send, F: Future<Output = T>>(ask: impl FnOnce() -> F + Send) -> T {
    let wait = || tokio::runtime::Runtime::new().unwrap().block_on(ask());
    std::thread::scope(|threads| threads.spawn(wait).join().unwrap())
}

pub(super) fn ids(actions: &Value) -> Vec<String> {
    let text = |a: &Value| a["id"].as_str().unwrap().to_owned();
    rows(actions).iter().map(text).collect()
}
