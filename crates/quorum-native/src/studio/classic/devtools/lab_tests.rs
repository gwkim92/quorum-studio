//! A project with a commit and one session, for tests of the routes here.
use super::*;
use crate::{accounts::Accounts, projects::Projects, undo};
use std::path::{Path, PathBuf};

pub(super) struct Lab {
    root: tempfile::TempDir,
    pub(super) project: PathBuf,
    projects: Projects,
    accounts: Accounts,
}

pub(super) fn write(place: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = place.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

pub(super) async fn commit(place: &Path) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
    for args in [&["add", "-A"][..], &["commit", "-qm", "all"]] {
        let args = [&who, args].concat();
        git::git(place, &args).await.unwrap();
    }
}

impl Lab {
    pub(super) async fn new(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().canonicalize().unwrap().join("project");
        std::fs::create_dir(&project).unwrap();
        write(&project, files);
        let start = ["init", "-q", "-b", "main"];
        git::git(&project, &start).await.unwrap();
        commit(&project).await;
        let state = root.path().join("state");
        let projects = Projects::from_args(&state, vec![project.clone()], true, None).unwrap();
        Self {
            root,
            project,
            projects,
            accounts: Accounts::default(),
        }
    }

    pub(super) fn write(&self, files: &[(&str, &str)]) {
        write(&self.project, files);
    }

    fn store(&self) -> PathBuf {
        let entry = self.projects.resolve(None).unwrap();
        entry.app.lock().unwrap().file.clone()
    }

    pub(super) fn data(&self) -> PathBuf {
        self.store().parent().unwrap().to_owned()
    }

    /// The session has this run.
    pub(super) fn run(&self, run: Value) {
        let entry = self.projects.resolve(None).unwrap();
        entry.app.lock().unwrap().data["rooms"] = json!([{"id":"r","name":"R",
            "workspace":self.project,"messages":[],"tasks":[],"history":[],"nativeRun":run}]);
    }

    /// The app knows this commit of the run.
    pub(super) fn committed(&self, sha: &str) {
        let entry = self.projects.resolve(None).unwrap();
        entry.app.lock().unwrap().data["rooms"][0]["nativeRun"]["facts"]["commits"] =
            json!([{"sha":sha,"subject":"work"}]);
    }

    /// The review of the run left this message.
    pub(super) fn reviewed(&self, message: Value) {
        let entry = self.projects.resolve(None).unwrap();
        entry.app.lock().unwrap().data["rooms"][0]["messages"] = json!([message]);
    }

    pub(super) fn room(&self) -> Value {
        let entry = self.projects.resolve(None).unwrap();
        entry.app.lock().unwrap().draft_room("r").unwrap()
    }

    /// Another request was answered in the meantime.
    pub(super) fn go_on(&self) {
        let entry = self.projects.resolve(None).unwrap();
        let mut s = entry.app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        super::super::workflow::archive(room).unwrap();
        room["nativeRun"] = json!({"id":"later","batch":"later","classic":true,"mode":"discuss",
            "status":"done","steps":[{"role":"work","agent":"codex","status":"done"}]});
    }

    /// What the page gets.
    pub(super) fn view(&self) -> Value {
        let entry = self.projects.resolve(None).unwrap();
        let s = entry.app.lock().unwrap();
        super::super::rooms::view(&s, "r").unwrap()
    }

    /// The first step of the run writes these files. The tools of the agent
    /// name some of them.
    pub(super) async fn step(&self, files: &[(&str, &str)], named: &[&str]) {
        self.step_by(named, || self.write(files)).await;
    }

    pub(super) async fn step_by(&self, named: &[&str], work: impl FnOnce()) {
        let touched = undo::Touched::default();
        for path in named {
            let edit = json!({"type":"tool_use","name":"Edit","input":{"file_path":path}});
            let row = json!({"type":"assistant","message":{"content":[edit]}});
            touched.observe("claude", None, &row);
        }
        let run = json!({"type":"tool_use","name":"Bash","input":{"command":"make"}});
        let row = json!({"type":"assistant","message":{"content":[run]}});
        touched.observe("claude", None, &row);
        let (project, store) = (&self.project, self.store());
        let before = undo::snapshot(project).await;
        work();
        let ended = undo::finish(before, project, project, &store, &touched).await;
        let (record, _) = ended.unwrap();
        record.save(&store).unwrap();
        let mut row = record.row.clone();
        let entry = self.projects.resolve(None).unwrap();
        let mut s = entry.app.lock().unwrap();
        let room = &mut s.data["rooms"][0];
        for key in ["batch", "id"] {
            let name = if key == "id" { "runId" } else { key };
            row[name] = room["nativeRun"][key].clone();
        }
        row["index"] = json!(0);
        room["nativeCheckpoints"] = json!([row]);
    }

    pub(super) async fn get(&self, action: &str, query: &str) -> Result<Value> {
        self.call("GET", action, query, &Value::Null).await
    }

    pub(super) async fn post(&self, action: &str, body: Value) -> Result<Value> {
        self.call("POST", action, "", &body).await
    }

    async fn call(&self, method: &str, action: &str, query: &str, body: &Value) -> Result<Value> {
        let entry = self.projects.resolve(None).unwrap();
        let c = Call {
            owner: "test",
            method,
            path: "/api/rooms/r",
            query,
            room: "r",
            action,
            range: "",
            body,
            projects: &self.projects,
            entry: &entry,
            accounts: &self.accounts,
            root: self.root.path(),
        };
        route(&c).await.unwrap()
    }
}
