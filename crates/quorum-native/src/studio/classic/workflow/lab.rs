//! A room with one ended run for tests of everything that can follow it.
use super::*;
use crate::{
    accounts::Accounts,
    projects::{Project, Projects},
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
                              "instruction":"검토"}]}});
        });
        lab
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

    /// Whether this message is a command of the project. Another thread waits
    /// for the answer, so that no driver gets a turn on this one.
    pub(super) fn commands(&self, body: Value) -> bool {
        let entries = self.projects.entries().unwrap();
        let call = self.call(&entries[0], "message", &body);
        let ask = || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(command_for_request(&call)).unwrap()
        };
        std::thread::scope(|threads| threads.spawn(ask).join().unwrap().is_some())
    }

    /// The driver of a started run never gets a turn on this thread. End it
    /// before a CLI starts and return what was admitted.
    pub(super) fn send(&self, action: &str, body: Value) -> Result<Value> {
        let entries = self.projects.entries().unwrap();
        let result = change(&self.call(&entries[0], action, &body), None);
        let mut s = entries[0].app.lock().unwrap();
        if let Some(live) = s.active.remove("r") {
            live.stop.send_replace(true);
        }
        result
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

    pub(super) fn view(&self) -> Value {
        self.look(|s| rooms::view(s, "r").unwrap())
    }

    pub(super) fn actions(&self) -> Vec<String> {
        ids(&self.view()["run"]["outcome"]["actions"])
    }
}

pub(super) fn ids(actions: &Value) -> Vec<String> {
    let text = |a: &Value| a["id"].as_str().unwrap().to_owned();
    rows(actions).iter().map(text).collect()
}
