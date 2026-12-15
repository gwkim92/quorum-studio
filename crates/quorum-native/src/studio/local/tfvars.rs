//! Inspect Terraform JSON structure on the host. Even object keys can be
//! customer identifiers, so emit only field names already supplied by the caller.
use super::*;
use devtools::CommandScope;
use tokio::sync::watch;

pub(super) const NAME: &str = "quorum_inspect_tfvars";
pub(super) const INSTRUCTIONS: &str = "\n*.tfvars.json 원문과 비밀 파일은 열지 마세요. 변수 구조는 quorum_inspect_tfvars로 확인하세요. path에는 저장소 기준 상대 경로를, 연결된 저장소라면 cwd에 그 루트의 절대 경로를 넣으세요. 기본 결과는 익명화된 구조와 자료형입니다. Terraform 선언에서 확인한 필드명만 fields 배열로 요청하면 해당 필드의 존재와 자료형을 확인할 수 있습니다. 실제 값은 검증할 수 없습니다.";
const DENIED: &str = "PERMISSION_REQUIRED";
const INVALID: &str = "INVALID_INPUT";
const LIMIT: &str = "OUTPUT_LIMIT";
const MAX_FILE: u64 = 256 * 1024;
const MAX_RESULT: usize = 16 * 1024;
const MAX_FIELDS: usize = 64;
const MAX_DEPTH: usize = 8;
const MAX_NODES: usize = 2048;

pub(super) fn tool() -> Value {
    json!({
        "name":NAME,
        "description":"Inspect *.tfvars.json structure and JSON types only. Names are anonymous unless supplied in fields from known Terraform declarations. Never returns file contents or values.",
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
        "inputSchema":{"type":"object","additionalProperties":false,"required":["path"],"properties":{
            "path":{"type":"string","description":"Checkout-relative *.tfvars.json file","minLength":1,"maxLength":512},
            "cwd":{"type":"string","description":"Absolute registered checkout root. Defaults to the active step checkout.","minLength":1,"maxLength":2500},
            "fields":{"type":"array","maxItems":MAX_FIELDS,"items":{"type":"string","pattern":"^[A-Za-z_][A-Za-z0-9_-]{0,63}$"}}
        }}
    })
}

#[derive(Clone)]
pub(super) struct Grant {
    room: String,
    scope: CommandScope,
    step: [Value; 3],
    live: watch::Receiver<bool>,
}

fn identity(step: &Value) -> [Value; 3] {
    ["stepId", "taskId", "agent"].map(|key| step[key].clone())
}

fn eligible(
    room: &Value,
    run: &Value,
    index: usize,
    registered: &Path,
    scope: CommandScope,
) -> bool {
    let step = &run["steps"][index];
    room["workspace"].as_str() == registered.to_str()
        && room["followup"]["status"] != "started"
        && room["demo"] != true
        && run["classic"] == true
        && [
            "demo",
            "remote",
            "transfer",
            "computerUse",
            "withoutWorkspace",
        ]
        .iter()
        .all(|k| run[*k] != true)
        && [
            "mailId",
            "mailCall",
            "automationId",
            "followupId",
            "selectedWorktree",
        ]
        .iter()
        .all(|k| run[*k].is_null())
        && match scope {
            CommandScope::ReadOnlyVerify => step["role"] == "review" && step["write"] == false,
            CommandScope::ChecksOnly => {
                step["role"] == "work" && step["write"] == true && run["write"] == true
            }
            _ => false,
        }
}

impl Grant {
    pub(super) fn open(
        room: &Value,
        run: &Value,
        index: usize,
        registered: &Path,
        scope: CommandScope,
        live: watch::Receiver<bool>,
    ) -> Option<Self> {
        let current = &room["nativeRun"];
        let step = identity(&run["steps"][index]);
        if current["id"] != run["id"]
            || step != identity(&current["steps"][index])
            || !eligible(room, run, index, registered, scope)
            || !eligible(room, current, index, registered, scope)
        {
            return None;
        }
        Some(Self {
            room: room["id"].as_str()?.into(),
            scope,
            step,
            live,
        })
    }

    fn target(&self, local: &Local, room: &str, cwd: Option<&str>) -> Result<PathBuf> {
        if room != self.room || local.reports.summary_only() {
            return Err(DENIED);
        }
        let s = local.app.lock().map_err(|_| "STATE")?;
        let current = s.data["rooms"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == room))
            .ok_or("STALE_RUN")?;
        let run = &current["nativeRun"];
        let (scope, live) = devtools::agent_grant(&s, room, local.index, &local.project)?;
        if run["id"] != local.run_id
            || self.step != identity(&run["steps"][local.index])
            || scope != self.scope
            || !self.live.same_channel(&live)
            || *self.live.borrow()
            || !eligible(current, run, local.index, &s.project, scope)
        {
            return Err("STALE_RUN");
        }
        // The current step checkout replaces the primary when isolated. The
        // host, never a provider-supplied absolute path, chooses the actual root.
        let (related, _) = devtools::verification_roots(&s, room)?;
        let requested = cwd.or_else(|| local.project.to_str()).ok_or(DENIED)?;
        let root = std::iter::once(&local.project)
            .chain(&related)
            .find(|p| p.to_str() == Some(requested))
            .ok_or(DENIED)?;
        if !root.is_absolute()
            || root.parent().is_none()
            || root.canonicalize().ok().as_ref() != Some(root)
        {
            return Err(DENIED);
        }
        Ok(root.clone())
    }

    pub(super) async fn inspect(&self, local: &Local, room: &str, args: &Value) -> Result<Value> {
        let input: Input = serde_json::from_value(args.clone()).map_err(|_| INVALID)?;
        if args.get("cwd").is_some_and(|v| !v.is_string()) || !input.valid() {
            return Err(INVALID);
        }
        let cwd = input.cwd.as_deref();
        let root = self.target(local, room, cwd)?;
        let original = root.clone();
        let result =
            tokio::task::spawn_blocking(move || inspect_file(&root, &input.path, &input.fields))
                .await
                .map_err(|_| DENIED)?;
        if self.target(local, room, cwd)? != original {
            return Err("STALE_RUN");
        }
        result
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    path: String,
    cwd: Option<String>,
    #[serde(default)]
    fields: Vec<String>,
}

impl Input {
    fn valid(&self) -> bool {
        self.path.len() <= 512
            && self.path.strip_suffix(".tfvars.json").is_some_and(|stem| {
                stem.split('/').count() <= 16 && stem.split('/').all(safe_component)
            })
            && self.cwd.as_ref().is_none_or(|c| {
                c.len() <= 2500 && Path::new(c).is_absolute() && !c.chars().any(char::is_control)
            })
            && self.fields.len() <= MAX_FIELDS
            && self.fields.iter().all(|name| {
                name.len() <= 64
                    && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
                    && !rooms::contains_credential(name)
            })
    }
}

fn safe_component(name: &str) -> bool {
    if !crate::source::allowed(name)
        || rooms::contains_credential(name)
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || name.split('.').any(str::is_empty)
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let compact = lower.replace(['.', '_', '-'], "");
    ![
        "secret",
        "credential",
        "private",
        "password",
        "passwd",
        "token",
        "auth",
        "key",
        "serviceaccount",
        "tfstate",
        "tfplan",
        "tfvars",
        "vault",
        "sops",
        "netrc",
        "idrsa",
        "iddsa",
        "idxmss",
        "ided25519",
        "idecdsa",
    ]
    .iter()
    .any(|word| compact.contains(word))
        && !lower.split(['.', '-', '_']).any(|word| {
            matches!(
                word,
                "enc" | "encrypted" | "pem" | "ssh" | "p12" | "pfx" | "kdbx"
            )
        })
}

fn inspect_file(root: &Path, path: &str, fields: &[String]) -> Result<Value> {
    // This reader opens each component with O_NOFOLLOW, requires a regular
    // single-link file and checks both declared and actual size.
    let raw = crate::undo::read_text(root, path, MAX_FILE).map_err(|_| DENIED)?;
    let input: Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
    if !input.is_object() {
        return Err(INVALID);
    }
    let mut left = MAX_NODES;
    let result = shape(&input, fields, 0, &mut left)?;
    if result.to_string().len() > MAX_RESULT {
        return Err(LIMIT);
    }
    Ok(result)
}

fn shape(input: &Value, fields: &[String], depth: usize, left: &mut usize) -> Result<Value> {
    if depth > MAX_DEPTH || *left == 0 {
        return Err(LIMIT);
    }
    *left -= 1;
    let mut distinct = Vec::new();
    match input {
        Value::Object(object) => {
            let mut properties = serde_json::Map::new();
            for (key, value) in object {
                let child = shape(value, fields, depth + 1, left)?;
                if let Some(field) = fields.iter().find(|name| *name == key) {
                    properties.insert(field.clone(), child);
                } else if !distinct.contains(&child) {
                    distinct.push(child);
                }
            }
            Ok(json!({"type":"object","properties":properties,"anonymous":distinct}))
        }
        Value::Array(items) => {
            for item in items {
                let child = shape(item, fields, depth + 1, left)?;
                if !distinct.contains(&child) {
                    distinct.push(child);
                }
            }
            Ok(json!({"type":"array","items":distinct}))
        }
        Value::Null => Ok(json!({"type":"null"})),
        Value::Bool(_) => Ok(json!({"type":"boolean"})),
        Value::Number(_) => Ok(json!({"type":"number"})),
        Value::String(_) => Ok(json!({"type":"string"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{projects::Projects, studio::Live};
    use std::{fs, os::unix::fs::symlink};

    const FILE: &str = "terraform/dev/release.auto.tfvars.json";

    fn fixture() -> (tempfile::TempDir, Local, PathBuf) {
        let tmp = tempfile::Builder::new()
            .prefix("quorum-shape-")
            .tempdir_in(crate::tools::home().unwrap())
            .unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("project");
        let linked = root.join("infra");
        for checkout in [&project, &linked] {
            fs::create_dir_all(checkout.join("terraform/dev")).unwrap();
        }
        let projects =
            Projects::from_args(&root.join("state"), vec![project.clone()], true, None).unwrap();
        let app = projects.resolve(None).unwrap().app.clone();
        let run = json!({"id":"test","classic":true,"status":"running","write":false,
            "steps":[{"stepId":"review","role":"review","agent":"anti","status":"running","write":false}]});
        {
            let mut s = app.lock().unwrap();
            s.data["rooms"] = json!([{"id":"one","workspace":project,"nativeRun":run,
                "nativeClassicAccess":{"workspace":project,"allowTestShell":true,"fullAccess":false},
                "nativeClassicRelated":{"roomId":"one","workspace":project,"paths":[linked],"allowSiblingRepos":false}}]);
            s.active.insert(
                "one".to_owned(),
                Live {
                    stop: watch::channel(false).0,
                    partial: String::new(),
                    streams: Default::default(),
                },
            );
        }
        let local = Local::open(&app, "one", 0, &project, &run, false)
            .unwrap()
            .unwrap();
        (tmp, local, linked)
    }

    async fn read(local: &Local, args: Value) -> Result<Value> {
        let result = local.call("one", NAME, &args).await?;
        Ok(serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap())
    }

    #[tokio::test]
    async fn antigravity_private_relay_lists_and_invokes_the_read_only_tool() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (_tmp, local, linked) = fixture();
        fs::write(linked.join(FILE), r#"{"image_tag":"sensitive-test-value"}"#).unwrap();
        let (_scope, bundle) = crate::browser::listen("one", "anti", Some(local)).unwrap();
        let servers = bundle.configure("anti", &mut Vec::new(), None);
        assert_eq!(servers[0]["name"], "quorum_local");
        let socket = servers[0]["args"][1].as_str().unwrap();
        let mut connection = BufReader::new(tokio::net::UnixStream::connect(socket).await.unwrap());
        for (method, params) in [
            ("initialize", json!({})),
            ("tools/list", json!({})),
            (
                "tools/call",
                json!({"name":NAME,"arguments":{"path":FILE,"cwd":linked,"fields":["image_tag"]}}),
            ),
        ] {
            let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
            connection
                .write_all(format!("{request}\n").as_bytes())
                .await
                .unwrap();
            let mut line = String::new();
            connection.read_line(&mut line).await.unwrap();
            let reply: Value = serde_json::from_str(&line).unwrap();
            let result = &reply["result"];
            match method {
                "tools/list" => assert!(result["tools"].as_array().unwrap().contains(&tool())),
                "tools/call" => {
                    let data: Value =
                        serde_json::from_str(result["content"][0]["text"].as_str().unwrap())
                            .unwrap();
                    assert_eq!(data["properties"]["image_tag"]["type"], "string");
                    assert!(!line.contains("sensitive-test-value"));
                }
                _ => assert_eq!(result["serverInfo"]["name"], "quorum-local"),
            }
        }
    }

    #[tokio::test]
    async fn review_catalog_and_results_only_expose_requested_identifiers_and_types() {
        let (_tmp, local, linked) = fixture();
        let tools = local.tools();
        let schema = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == NAME)
            .unwrap();
        assert_eq!(schema["annotations"]["readOnlyHint"], true);
        assert_eq!(schema["inputSchema"]["additionalProperties"], false);
        let mut prompt = String::new();
        local.instructions(&mut prompt);
        assert!(prompt.contains(NAME) && prompt.contains("fields"));

        fs::write(
            local.project.join(FILE),
            r#"{"unrequested":"a","customer":"b","also_private":"c"}"#,
        )
        .unwrap();
        let anonymous = read(&local, json!({"path":FILE})).await.unwrap();
        assert_eq!(
            anonymous,
            json!({"type":"object","properties":{},"anonymous":[{"type":"string"}]})
        );
        let payload = json!({"services":[{"acme":{"image_tag":"private-registry.invalid/auth","flag":true,
            "somebody@invalid.test":"a","ghp_123456789012":"b","count":837428,"empty":null}}]});
        fs::write(linked.join(FILE), payload.to_string()).unwrap();
        let args = json!({"path":FILE,"cwd":linked,"fields":["services","image_tag","flag","empty","count","missing"]});
        let result = read(&local, args.clone()).await.unwrap();
        let service = &result["properties"]["services"]["items"][0]["anonymous"][0];
        assert_eq!(
            service["properties"],
            json!({"image_tag":{"type":"string"},"flag":{"type":"boolean"},
            "count":{"type":"number"},"empty":{"type":"null"}})
        );
        assert_eq!(service["anonymous"], json!([{"type":"string"}]));
        for private in [
            "acme",
            "invalid",
            "ghp_",
            "837428",
            "true",
            "missing",
            "tfvars",
            "terraform",
        ] {
            assert!(!result.to_string().contains(private), "{private}");
        }
        assert_eq!(
            fs::read_to_string(linked.join(FILE)).unwrap(),
            payload.to_string()
        );
        assert!(
            !local
                .app
                .lock()
                .unwrap()
                .data
                .to_string()
                .contains("private-registry")
        );
        local.app.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] = json!([]);
        assert_eq!(read(&local, args).await, Err(DENIED));
    }

    #[tokio::test]
    async fn only_strict_paths_in_live_checkout_roots_are_accepted() {
        let (_tmp, local, linked) = fixture();
        for path in [
            ".git/dev.tfvars.json",
            "../dev.tfvars.json",
            "a/../dev.tfvars.json",
            "terraform/.hidden/dev.tfvars.json",
            "./dev.tfvars.json",
            "/dev.tfvars.json",
            "a//dev.tfvars.json",
            r"a\dev.tfvars.json",
            "dev.tfvars",
            "dev.tfstate.json",
            "terraform/dev/secrets.auto.tfvars.json",
            "Sensitive/Private-Key.tfvars.json",
            "Credentials/dev.tfvars.json",
            "terraform/sops/test.tfvars.json",
            "prod.token.tfvars.json",
            "service_account.tfvars.json",
            "dev.tfstate.tfvars.json",
            "dev.tfvars.json.bak",
        ] {
            assert_eq!(
                read(&local, json!({"path":path})).await,
                Err(INVALID),
                "{path}"
            );
        }
        for args in [
            json!({"path":FILE,"cwd":null}),
            json!({"path":FILE,"raw":true}),
            json!({"path":FILE,"fields":["foo.bar"]}),
            json!({"path":FILE,"fields":["*"]}),
            json!({"path":FILE,"fields":["ghp_1234567890123456"]}),
            json!({"path":FILE,"fields":["a".repeat(65)]}),
            json!({"path":FILE,"fields":vec!["a";65]}),
        ] {
            assert_eq!(read(&local, args).await, Err(INVALID));
        }
        let other = linked.parent().unwrap().join("outside");
        fs::create_dir_all(other.join("terraform/dev")).unwrap();
        fs::write(other.join(FILE), "{}").unwrap();
        symlink(&other, linked.join("alias")).unwrap();
        for root in [
            &other,
            &linked.join("alias"),
            &linked.join("../infra"),
            &linked.join("terraform"),
        ] {
            assert_eq!(
                read(&local, json!({"cwd":root,"path":FILE})).await,
                Err(DENIED)
            );
        }
        for name in [
            "linked.tfvars.json",
            "hard.tfvars.json",
            "alias/terraform/dev/release.auto.tfvars.json",
        ] {
            match name {
                "linked.tfvars.json" => symlink(other.join(FILE), linked.join(name)).unwrap(),
                "hard.tfvars.json" => fs::hard_link(other.join(FILE), linked.join(name)).unwrap(),
                _ => {}
            }
            assert_eq!(
                read(&local, json!({"cwd":linked,"path":name})).await,
                Err(DENIED)
            );
        }
        fs::write(local.project.join(FILE), "{}").unwrap();
        let args = json!({"path":FILE});
        local.app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"]["allowTestShell"] =
            json!(false);
        assert_eq!(read(&local, args.clone()).await, Err(DENIED));
        local.app.lock().unwrap().data["rooms"][0]["nativeClassicAccess"]["allowTestShell"] =
            json!(true);
        local
            .app
            .lock()
            .unwrap()
            .active
            .get_mut("one")
            .unwrap()
            .stop = watch::channel(false).0;
        assert_eq!(read(&local, args).await, Err("STALE_RUN"));
    }

    #[test]
    fn linked_grant_revoked_while_the_read_is_queued_discards_the_result() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (_tmp,local,linked) = fixture();
            fs::write(linked.join(FILE),"{}").unwrap();
            // Occupy the only worker until the host has checked the first grant.
            let (release, wait) = std::sync::mpsc::channel::<()>();
            let worker = tokio::task::spawn_blocking(move || { let _ = wait.recv(); });
            let (result, ()) = tokio::join!(biased;
                read(&local,json!({"path":FILE,"cwd":linked})),
                async {
                    local.app.lock().unwrap().data["rooms"][0]["nativeClassicRelated"]["paths"] = json!([]);
                    drop(release);
                }
            );
            worker.await.unwrap();
            assert_eq!(result,Err(DENIED));
        });
    }

    #[test]
    fn malformed_and_large_inputs_have_only_bounded_opaque_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let path = "staging.tfvars.json";
        let check = |raw: String, fields: &[String]| {
            fs::write(tmp.path().join(path), raw).unwrap();
            inspect_file(tmp.path(), path, fields)
        };
        assert_eq!(
            check(r#"{"customer":"private""#.to_string(), &[]),
            Err(INVALID)
        );
        assert_eq!(check("[]".to_string(), &[]), Err(INVALID));
        assert_eq!(check(" ".repeat(MAX_FILE as usize + 1), &[]), Err(DENIED));
        let deep = (0..MAX_DEPTH + 1).fold(Value::Null, |v, _| json!({"next":v}));
        assert_eq!(check(deep.to_string(), &[]), Err(LIMIT));
        assert_eq!(
            check(json!({"items":vec![1;MAX_NODES]}).to_string(), &[]),
            Err(LIMIT)
        );
        let names = (0..32)
            .map(|i| format!("field_{i}_{}", "x".repeat(48)))
            .collect::<Vec<_>>();
        let wide = names
            .iter()
            .map(|name| (name.clone(), json!(false)))
            .collect::<serde_json::Map<_, _>>();
        let repeated = names
            .iter()
            .map(|name| (name.clone(), Value::Object(wide.clone())))
            .collect::<serde_json::Map<_, _>>();
        assert_eq!(
            check(Value::Object(repeated).to_string(), &names),
            Err(LIMIT)
        );
    }
}
