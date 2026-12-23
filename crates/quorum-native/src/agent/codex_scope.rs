//! Settle what a Codex turn may do before its thread starts: the files that it
//! cannot see, the servers that stay off and whether it may search the web.
use super::{Link, Options, Result, sandbox};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

pub(crate) const SHOWS_SECRETS: &str =
    "이 Codex 버전은 .env 같은 비밀 파일을 숨기지 못합니다. Codex를 업데이트하세요.";
const TOO_LARGE: &str = "파일이 너무 많아 깊은 폴더까지 확인하지 못했습니다. 그 안의 .env 같은 파일은 Codex가 열 수 있습니다. 더 작은 폴더를 프로젝트로 쓰면 모두 숨깁니다.";
const NO_CARDS: &str = "이 컴퓨터의 Codex 관리 설정에 따라 승인 요청을 Codex가 대신 처리합니다. 사용자 확인 없이 권한이 넓어지지 않도록 이번 실행에서는 추가 권한을 요청하지 않습니다.";
const FINER_REQUESTS: &str = "명령에 네트워크나 다른 폴더가 필요하면 sandbox_permissions를 with_additional_permissions로 정하고 additional_permissions에 필요한 항목만 적어 요청하세요. require_escalated로 허용받은 명령도 네트워크와 숨긴 파일은 사용할 수 없습니다.";

/// The settings of one thread.
pub(super) struct Scope {
    config: Map<String, Value>,
    roots: Vec<PathBuf>,
    /// The profile that hides files. Without it the thread names a sandbox.
    profile: Option<String>,
    sandbox: &'static str,
    /// A sandbox that the turn itself has to describe.
    policy: Option<Value>,
    own: Value,
    /// Somebody else would answer what the turn asks for.
    pub(super) must_not_ask: bool,
    pub(super) note: Option<&'static str>,
}

impl Scope {
    fn new(options: &Options, cwd: &Path, write: bool) -> Self {
        let mut roots = vec![cwd.to_owned()];
        roots.extend(options.related_workspaces.iter().cloned());
        let full = write && options.full_access;
        let shared = !options.related_workspaces.is_empty();
        let mut config = Map::new();
        if options.no_web_search || options.classify_only {
            config.insert("web_search".into(), json!("disabled"));
        }
        let mut scope = Self {
            config,
            roots,
            profile: None,
            sandbox: match (write, full) {
                (false, _) => "read-only",
                (true, false) => "workspace-write",
                (true, true) => "danger-full-access",
            },
            policy: None,
            own: Value::Null,
            must_not_ask: false,
            note: None,
        };
        if write && (options.workspace_only || !full && shared) {
            scope.policy = Some(scope.plain_policy());
        }
        scope
    }

    /// The sandbox without hidden files, in full. It leaves nothing to the
    /// settings of the project.
    fn plain_policy(&self) -> Value {
        if self.sandbox == "read-only" {
            return json!({"type":"readOnly"});
        }
        let mut policy = json!({"type":"workspaceWrite","writableRoots":self.writable(),
            "networkAccess":self.own["network_access"] == true});
        for (field, key) in [
            ("excludeTmpdirEnvVar", "exclude_tmpdir_env_var"),
            ("excludeSlashTmp", "exclude_slash_tmp"),
        ] {
            if self.own[key] == true {
                policy[field] = json!(true);
            }
        }
        policy
    }

    /// The folders of the turn and those that the user opened for Codex.
    fn writable(&self) -> Vec<PathBuf> {
        let own = self.own["writable_roots"].as_array().into_iter().flatten();
        let own = own.filter_map(Value::as_str).map(PathBuf::from);
        let own = own.filter(|path| path.is_absolute() && !self.roots.contains(path));
        self.roots.iter().cloned().chain(own).collect()
    }

    fn apply(&self, params: &Value) -> Value {
        let mut params = params.clone();
        match &self.profile {
            // A thread that names both ignores the profile.
            Some(name) => {
                params["permissions"] = json!(name);
                // A rule cannot open a folder whose name looks like a pattern.
                params["runtimeWorkspaceRoots"] = json!(self.writable());
            }
            None => params["sandbox"] = json!(self.sandbox),
        }
        if !self.config.is_empty() {
            params["config"] = json!(self.config);
        }
        params
    }

    fn hide(&mut self, files: Value, finer_requests: bool) {
        // The settings of a project cannot add to a name that they do not know.
        let name = format!("quorum_{}", uuid::Uuid::new_v4().simple());
        let mut profile = json!({"filesystem":files});
        if self.own["network_access"] == true {
            profile["network"] = json!({"enabled":true});
        }
        self.config
            .insert("permissions".into(), json!({name.as_str():profile}));
        if finer_requests {
            let features = json!({"exec_permission_approvals":true});
            self.config.insert("features".into(), features);
            self.note = Some(FINER_REQUESTS);
        }
        self.profile = Some(name);
        self.policy = None;
    }

    fn give_up_hiding(&mut self) {
        self.profile = None;
        self.note = None;
        self.config.remove("permissions");
        self.config.remove("features");
        self.policy = Some(self.plain_policy());
    }

    fn hides_with(&self, reply: &Value) -> bool {
        self.profile
            .as_deref()
            .is_some_and(|name| reply["activePermissionProfile"]["id"] == name)
    }

    pub(super) fn turn_policy(&self) -> Option<&Value> {
        self.policy.as_ref()
    }
}

/// Codex starts the servers of the user and of the project in every thread.
/// Quorum offers the servers that the user has registered in Quorum.
fn foreign_servers(layers: &[Value]) -> Map<String, Value> {
    let named = |own: bool| {
        layers
            .iter()
            .filter(move |layer| (layer["name"]["type"] == "sessionFlags") == own)
            .filter_map(|layer| layer["config"]["mcp_servers"].as_object())
            .flat_map(Map::keys)
    };
    named(false)
        .filter(|name| !named(true).any(|own| own == *name))
        .map(|name| (name.clone(), json!({"enabled":false})))
        .collect()
}

/// What the user has opened for Codex on this computer. A project cannot open
/// anything. The list of layers starts with the strongest one.
fn own_sandbox(layers: &[Value]) -> Value {
    let mut own = Map::new();
    for layer in layers.iter().rev() {
        if !matches!(
            layer["name"]["type"].as_str(),
            Some("user" | "system" | "mdm" | "enterpriseManaged")
        ) {
            continue;
        }
        let table = layer["config"]["sandbox_workspace_write"].as_object();
        own.extend(table.cloned().unwrap_or_default());
    }
    Value::Object(own)
}

impl Link {
    pub(super) async fn codex_scope(
        &mut self,
        hello: &Value,
        cwd: &Path,
        write: bool,
    ) -> Result<Scope> {
        let mut scope = Scope::new(&self.options, cwd, write);
        if !hello["userAgent"].is_string() {
            return Ok(scope);
        }
        let ask = json!({"cwd":cwd,"includeLayers":true});
        let settings = self.codex_optional(10, "config/read", ask).await?;
        let layers = settings["layers"].as_array().map_or(&[][..], Vec::as_slice);
        let foreign = foreign_servers(layers);
        if !foreign.is_empty() {
            scope.config.insert("mcp_servers".into(), json!(foreign));
        }
        if scope.sandbox == "danger-full-access" {
            return Ok(scope);
        }
        if write && scope.policy.is_none() {
            scope.own = own_sandbox(layers);
        }
        let ask = json!({"cwd":cwd});
        let profiles = self
            .codex_optional(11, "permissionProfile/list", ask)
            .await?;
        if profiles["data"].is_array() {
            let (files, may_miss) = self.hidden_files(&scope, hello, write).await?;
            scope.hide(files, write && self.asks_the_user());
            if may_miss {
                self.tell("비밀 파일을 모두 숨기지 못함", TOO_LARGE);
            }
        } else {
            self.show_files(&mut scope);
        }
        Ok(scope)
    }

    async fn hidden_files(
        &self,
        scope: &Scope,
        hello: &Value,
        write: bool,
    ) -> Result<(Value, bool)> {
        let home = crate::tools::home()?;
        let codex_home = hello["codexHome"].as_str();
        let mut private = vec![crate::installed::settings_root()?];
        private.extend(self.options.records.clone());
        let turn = sandbox::Turn {
            write,
            roots: scope.roots.clone(),
            project: self.registered.clone(),
            codex_home: codex_home.map_or_else(|| home.join(".codex"), Into::into),
            home,
            private,
            own: scope.own.clone(),
        };
        tokio::task::spawn_blocking(move || turn.filesystem())
            .await
            .map_err(|_| "CLI_START")
    }

    fn show_files(&self, scope: &mut Scope) {
        scope.give_up_hiding();
        self.tell("비밀 파일을 숨기지 못함", SHOWS_SECRETS);
    }

    fn tell(&self, label: &str, detail: &str) {
        if let Some(gate) = &self.options.gate {
            gate.trace("failed", label, detail);
        }
    }

    /// Start or resume the thread. An administrator can have named another
    /// reviewer than the user, and nobody else may allow more than a turn has.
    pub(super) async fn codex_start(
        &mut self,
        params: &Value,
        scope: &mut Scope,
    ) -> Result<(String, Value)> {
        let (id, reply) = self.codex_hiding(params, scope).await?;
        let reviewer = reply["approvalsReviewer"].as_str();
        if reviewer.is_some_and(|who| who != "user") {
            scope.must_not_ask = true;
            scope.note = None;
            if params["approvalPolicy"] != "never" {
                self.tell("승인 카드를 표시할 수 없음", NO_CARDS);
            }
        }
        Ok((id, reply))
    }

    /// The reply names the profile that applies.
    async fn codex_hiding(&mut self, params: &Value, scope: &mut Scope) -> Result<(String, Value)> {
        let started = self.codex_thread(scope.apply(params)).await;
        if scope.profile.is_none() {
            return started;
        }
        match started {
            Ok((id, reply)) => {
                if !scope.hides_with(&reply) {
                    self.show_files(scope);
                }
                Ok((id, reply))
            }
            // No turn has started, so the same thread may be asked for again.
            Err("PROVIDER_ERROR") => {
                self.options.failure.clear();
                self.show_files(scope);
                self.codex_thread(scope.apply(params)).await
            }
            Err(code) => Err(code),
        }
    }

    pub(super) fn asks_the_user(&self) -> bool {
        !self.options.full_access
            && !self.options.workspace_only
            && self.options.gate.as_ref().is_some_and(|g| g.interactive())
    }

    /// A question that an older version cannot answer.
    async fn codex_optional(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        timeout(Duration::from_secs(60), async {
            loop {
                let row = self.read_message().await?;
                if row["id"] == id && row["method"].is_null() {
                    return Ok(row["result"].clone());
                }
            }
        })
        .await
        .map_err(|_| "TIMEOUT")?
    }
}

#[cfg(test)]
mod tests {
    use super::super::transport_tests::{scripted_link, sq};
    use super::*;
    use crate::studio::classic::integrations::Gate;

    /// A Codex that knows profiles, unless one of its answers is replaced.
    struct Codex {
        layers: Value,
        profiles: Value,
        start: &'static str,
        // A turn looks through its whole folder.
        project: tempfile::TempDir,
    }

    impl Default for Codex {
        fn default() -> Self {
            Self {
                layers: json!([]),
                profiles: json!({"result":{"data":[{"id":":workspace"}]}}),
                start: r#"{"id":2,"result":{"thread":{"id":"t1"},"activePermissionProfile":{"id":"NAME"}}}"#,
                project: tempfile::tempdir().unwrap(),
            }
        }
    }

    impl Codex {
        async fn turn(&self, write: bool, options: Options) -> Vec<Value> {
            let mut profiles = self.profiles.clone();
            profiles["id"] = json!(11);
            let hello = json!({"id":1,"result":{"userAgent":"codex/1","codexHome":"/tmp/none"}});
            let settings = json!({"id":10,"result":{"config":{},"layers":self.layers}});
            let plain = json!({"id":2,"result":{"thread":{"id":"t1"}}});
            let answer =
                json!({"method":"item/agentMessage/delta","params":{"threadId":"t1","delta":"ok"}});
            let done = json!({"method":"turn/completed","params":{"threadId":"t1","turn":{"status":"completed"}}});
            let script = format!(
                r#"while IFS= read -r l; do printf '%s\n' "$l" >&2
name=$(printf '%s' "$l" | sed -n 's/.*"permissions":"\([^"]*\)".*/\1/p')
case "$l" in
*'"initialize"'*) printf '%s\n' {};;
*config/read*) printf '%s\n' {};;
*permissionProfile/list*) printf '%s\n' {};;
*thread/start*) if [ -n "$name" ]; then printf '%s\n' {} | sed "s/NAME/$name/"; else printf '%s\n' {}; fi;;
*turn/start*) printf '%s\n' {} {};;
esac; done"#,
                sq(hello),
                sq(settings),
                sq(profiles),
                sq(self.start),
                sq(plain),
                sq(answer),
                sq(done)
            );
            let (result, requests, _) = scripted_link("codex", write, &script, options, |link| {
                link.registered = self.project.path().into();
            })
            .await;
            assert_eq!(result.as_deref(), Ok("ok"));
            requests
        }
    }

    fn sent<'a>(requests: &'a [Value], method: &str) -> Vec<&'a Value> {
        let named = requests.iter().filter(|row| row["method"] == method);
        named.map(|row| &row["params"]).collect()
    }

    #[tokio::test]
    async fn a_thread_names_a_profile_that_hides_files_and_no_sandbox() {
        let codex = Codex::default();
        for write in [false, true] {
            let requests = codex.turn(write, Options::default()).await;
            let start = sent(&requests, "thread/start")[0];
            let name = start["permissions"].as_str().unwrap();
            let files = &start["config"]["permissions"][name]["filesystem"];
            assert_eq!(
                files[":workspace_roots"]["."],
                if write { "write" } else { "read" }
            );
            let roots = json!([codex.project.path()]);
            assert_eq!(start["runtimeWorkspaceRoots"], roots);
            assert!(start["sandbox"].is_null());
            assert!(start["config"]["permissions"][name]["network"].is_null());
            assert!(sent(&requests, "turn/start")[0]["sandboxPolicy"].is_null());
        }
    }

    #[tokio::test]
    async fn an_older_codex_keeps_the_plain_sandbox_and_says_so() {
        let refused = json!({"error":{"code":-32600,"message":"unknown variant"}});
        let unsupported = Codex {
            profiles: refused.clone(),
            ..Codex::default()
        };
        let ignored = Codex {
            start: r#"{"id":2,"result":{"thread":{"id":"t1"}}}"#,
            ..Codex::default()
        };
        let rejected = Codex {
            start: r#"{"id":2,"error":{"code":-32600,"message":"unknown field"}}"#,
            ..Codex::default()
        };
        for (codex, starts) in [(unsupported, 1), (ignored, 1), (rejected, 2)] {
            let roots = json!([codex.project.path()]);
            for (write, policy) in [
                (false, json!({"type":"readOnly"})),
                (
                    true,
                    json!({"type":"workspaceWrite","writableRoots":roots,"networkAccess":false}),
                ),
            ] {
                let dir = tempfile::tempdir().unwrap();
                let gate = Gate::test_asking(&dir.path().canonicalize().unwrap());
                let options = Options {
                    gate: Some(gate.clone()),
                    workspace_only: write,
                    ..Options::default()
                };
                let requests = codex.turn(write, options).await;
                assert_eq!(sent(&requests, "thread/start").len(), starts);
                assert_eq!(sent(&requests, "turn/start")[0]["sandboxPolicy"], policy);
                let trace = gate.test_step()["trace"].to_string();
                assert!(trace.contains("Codex를 업데이트하세요."), "{trace}");
            }
        }
    }

    #[tokio::test]
    async fn a_project_that_is_too_large_to_look_through_is_told() {
        let codex = Codex::default();
        for i in 0..=1_000 {
            std::fs::write(codex.project.path().join(i.to_string()), "").unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let gate = Gate::test_asking(&dir.path().canonicalize().unwrap());
        let options = Options {
            gate: Some(gate.clone()),
            ..Options::default()
        };
        codex.turn(true, options).await;
        let trace = gate.test_step()["trace"].to_string();
        assert!(trace.contains("비밀 파일을 모두 숨기지 못함"), "{trace}");
    }

    #[tokio::test]
    async fn servers_of_the_user_and_the_project_stay_off_in_every_turn() {
        let servers = |name: &str| json!({"mcp_servers":{name:{"command":"x"}}});
        let codex = Codex {
            layers: json!([
                {"name":{"type":"sessionFlags"},"config":servers("quorum_local")},
                {"name":{"type":"project"},"config":servers("from.project")},
                {"name":{"type":"user"},"config":servers("mine")},
                {"name":{"type":"system"},"config":servers("quorum_local")},
            ]),
            ..Codex::default()
        };
        for full_access in [false, true] {
            let options = Options {
                full_access,
                ..Options::default()
            };
            let requests = codex.turn(true, options).await;
            let start = sent(&requests, "thread/start")[0];
            assert_eq!(
                start["config"]["mcp_servers"],
                json!({"from.project":{"enabled":false},"mine":{"enabled":false}})
            );
            assert_eq!(start["sandbox"] == "danger-full-access", full_access);
            assert_eq!(start["permissions"].is_null(), full_access);
        }
    }

    #[tokio::test]
    async fn only_the_user_decides_about_a_request() {
        for (reviewer, asks) in [("user", true), ("auto_review", false)] {
            let start = format!(
                r#"{{"id":2,"result":{{"thread":{{"id":"t1"}},"approvalsReviewer":"{reviewer}","activePermissionProfile":{{"id":"NAME"}}}}}}"#
            );
            let codex = Codex {
                start: start.leak(),
                ..Codex::default()
            };
            let dir = tempfile::tempdir().unwrap();
            let gate = Gate::test_asking(&dir.path().canonicalize().unwrap());
            let options = Options {
                gate: Some(gate.clone()),
                ..Options::default()
            };
            let requests = codex.turn(true, options).await;
            let start = sent(&requests, "thread/start")[0];
            assert_eq!(start["approvalPolicy"], "on-request");
            assert_eq!(start["approvalsReviewer"], "user");
            let turn = sent(&requests, "turn/start")[0];
            let text = turn["input"][0]["text"].as_str().unwrap();
            assert_eq!(text.contains("with_additional_permissions"), asks);
            let policy = if asks { Value::Null } else { json!("never") };
            assert_eq!(turn["approvalPolicy"], policy);
            let trace = gate.test_step()["trace"].to_string();
            assert_eq!(trace.contains("승인 카드"), !asks, "{trace}");
        }
    }

    #[tokio::test]
    async fn only_the_user_opens_the_network_and_other_folders() {
        let table = |network: bool, root: &str| json!({"sandbox_workspace_write":{"network_access":network,"writable_roots":[root]}});
        let codex = |user: bool| Codex {
            layers: json!([
                {"name":{"type":"project"},"config":table(true, "/project")},
                {"name":{"type":"user"},"config":table(user, "/mine")},
            ]),
            ..Codex::default()
        };
        for user in [false, true] {
            let codex = codex(user);
            let requests = codex.turn(true, Options::default()).await;
            let start = sent(&requests, "thread/start")[0];
            let profile = &start["config"]["permissions"][start["permissions"].as_str().unwrap()];
            assert_eq!(profile["network"]["enabled"] == true, user);
            let roots = json!([codex.project.path(), "/mine"]);
            assert_eq!(start["runtimeWorkspaceRoots"], roots);
        }
        let codex = codex(true);
        let requests = codex.turn(false, Options::default()).await;
        let start = sent(&requests, "thread/start")[0];
        let roots = json!([codex.project.path()]);
        assert_eq!(start["runtimeWorkspaceRoots"], roots);
        assert!(!start.to_string().contains("network"));
        let restricted = Options {
            workspace_only: true,
            ..Options::default()
        };
        let requests = codex.turn(true, restricted).await;
        assert!(
            !sent(&requests, "thread/start")[0]
                .to_string()
                .contains("network")
        );
    }

    #[tokio::test]
    async fn a_turn_with_cards_can_ask_for_the_network_of_one_command() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            gate: Some(Gate::test_asking(&dir.path().canonicalize().unwrap())),
            ..Options::default()
        };
        let requests = Codex::default().turn(true, options).await;
        let start = sent(&requests, "thread/start")[0];
        assert_eq!(start["approvalPolicy"], "on-request");
        assert_eq!(
            start["config"]["features"]["exec_permission_approvals"],
            true
        );
        let text = &sent(&requests, "turn/start")[0]["input"][0]["text"];
        assert!(
            text.as_str()
                .unwrap()
                .contains("with_additional_permissions")
        );

        let requests = Codex::default().turn(true, Options::default()).await;
        assert!(sent(&requests, "thread/start")[0]["config"]["features"].is_null());
        assert_eq!(sent(&requests, "turn/start")[0]["input"][0]["text"], "질문");
    }

    #[tokio::test]
    async fn web_search_is_only_switched_off() {
        for (off, expected) in [(false, Value::Null), (true, json!("disabled"))] {
            let options = Options {
                no_web_search: off,
                ..Options::default()
            };
            let requests = Codex::default().turn(false, options).await;
            let start = sent(&requests, "thread/start")[0];
            assert_eq!(start["config"]["web_search"], expected);
        }
    }
}
