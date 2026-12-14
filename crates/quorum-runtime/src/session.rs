//! Session setup for one worker. Only the private open request is translated.
//! Normal notifications, tool approvals and unrelated responses stay on the wire.
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Provider {
    Codex,
    Anti,
    Claude,
}

pub(crate) fn prepare_args(
    provider: Provider,
    args: &mut Vec<String>,
    session: Option<&str>,
) -> Result<(), &'static str> {
    let first = args.first().map(String::as_str);
    let has_pair = |key: &str, value: &str| args.windows(2).any(|a| a[0] == key && a[1] == value);
    let expected = match provider {
        Provider::Codex => first == Some("app-server") && has_pair("--listen", "stdio://"),
        Provider::Anti => first == Some("acp"),
        Provider::Claude => {
            matches!(first, Some("--print" | "-p"))
                && has_pair("--output-format", "stream-json")
                && !args.iter().any(|arg| {
                    matches!(arg.as_str(), "-r" | "--resume") || arg.starts_with("--resume=")
                })
        }
    };
    if !expected {
        return Err("unexpected provider invocation");
    }
    if provider == Provider::Claude {
        if let Some(id) = session.filter(|id| !id.is_empty()) {
            if id.starts_with('-') || id.trim().is_empty() || id.contains('\0') {
                return Err("invalid Claude resume identifier");
            }
            args.extend(["--resume".to_owned(), id.to_owned()]);
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    Agent(Value),
    Host(Value),
    Ignore,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    session: Option<String>,
    base: Map<String, Value>,
    #[serde(default)]
    resume_supported: bool,
    #[serde(default)]
    load_supported: bool,
}

enum Phase {
    Open,
    CodexResume(Value),
    Unarchive(Value),
    Retry,
}

struct Pending {
    host_id: u64,
    session: Option<String>,
    phase: Phase,
}

impl Pending {
    fn wire_id(&self) -> Value {
        // The host allocates monotonically increasing numeric IDs. Extra requests
        // use a distinct JSON-RPC string ID so a late reply cannot finish a retry.
        match self.phase {
            Phase::Unarchive(_) => json!(format!("quorum-unarchive-{}", self.host_id)),
            Phase::Retry => json!(format!("quorum-resume-{}", self.host_id)),
            _ => self.host_id.into(),
        }
    }
}

pub(crate) struct Sessions {
    provider: Provider,
    pending: Option<Pending>,
    active_id: Option<String>,
}

// "from" names the origin of each incoming frame.
#[allow(clippy::wrong_self_convention)]
impl Sessions {
    pub(crate) fn new(provider: Provider) -> Self {
        Self {
            provider,
            pending: None,
            active_id: None,
        }
    }

    pub(crate) fn from_host(&mut self, mut value: Value) -> Result<Route, &'static str> {
        if value["method"] != "quorum/openSession" {
            return Ok(Route::Agent(value));
        }
        if self.pending.is_some() {
            return Err("session setup is already pending");
        }
        self.active_id = None;
        let host_id = value["id"].as_u64().ok_or("missing session request ID")?;
        let Open {
            session,
            mut base,
            resume_supported,
            load_supported,
        } = serde_json::from_value(value["params"].take())
            .map_err(|_| "invalid session parameters")?;
        if base.contains_key("threadId") || base.contains_key("sessionId") {
            return Err("unexpected identifier in session base");
        }
        let session = session.filter(|s| !s.is_empty());
        let (method, phase) = match (self.provider, &session) {
            (Provider::Claude, _) => return Err("Claude opens sessions at launch"),
            (Provider::Codex, None) => ("thread/start", Phase::Open),
            (Provider::Codex, Some(id)) => {
                base.insert("threadId".into(), json!(id));
                base.insert("excludeTurns".into(), Value::Bool(true));
                (
                    "thread/resume",
                    Phase::CodexResume(Value::Object(base.clone())),
                )
            }
            (Provider::Anti, None) => ("session/new", Phase::Open),
            (Provider::Anti, Some(id)) => {
                let method = if resume_supported {
                    "session/resume"
                } else if load_supported {
                    "session/load"
                } else {
                    return Ok(Route::Host(json!({
                        "jsonrpc":"2.0", "id":host_id,
                        "error":{"code":-32601, "message":"Resume is unavailable"}
                    })));
                };
                base.insert("sessionId".into(), json!(id));
                (method, Phase::Open)
            }
        };
        self.pending = Some(Pending {
            host_id,
            session,
            phase,
        });
        let mut request = json!({"id": host_id, "method": method});
        request["params"] = Value::Object(base);
        if self.provider == Provider::Anti {
            request["jsonrpc"] = json!("2.0");
        }
        Ok(Route::Agent(request))
    }

    pub(crate) fn from_agent(&mut self, mut value: Value) -> Result<Route, &'static str> {
        // A pooled CLI can deliver a late event while a different session
        // owns the worker. Never pass its approval to the current turn.
        if let Some(method) = value["method"].as_str() {
            let params = &value["params"];
            let target = match self.provider {
                Provider::Anti => params.get("sessionId"),
                Provider::Codex => params.get("threadId"),
                Provider::Claude => None,
            };
            let stale = target.is_some_and(|id| {
                self.active_id.is_none() || id.as_str() != self.active_id.as_deref()
            });
            let unscoped_permission = self.provider == Provider::Anti
                && method == "session/request_permission"
                && target.is_none();
            if stale || unscoped_permission {
                let Some(id) = value.get("id") else {
                    return Ok(Route::Ignore);
                };
                let mut denial =
                    json!({"id":id, "error":{"code":-32600, "message":"Inactive session"}});
                if self.provider == Provider::Anti {
                    denial["jsonrpc"] = json!("2.0");
                }
                return Ok(Route::Agent(denial));
            }
        }
        let Some(pending) = &self.pending else {
            return Ok(Route::Host(value));
        };
        // Both peers can make requests with the same id at the same time.
        if value.get("method").is_some() {
            return Ok(Route::Host(value));
        }
        if value["id"] != pending.wire_id() {
            // The host is still waiting on its original request while we
            // unarchive. A duplicate reply must not resolve it prematurely.
            if value["id"] == pending.host_id {
                return Err("duplicate session response");
            }
            return Ok(Route::Host(value));
        }
        let mut pending = self.pending.take().expect("matched pending session");
        let failed = !value["error"].is_null();
        if !failed && value.get("result").is_none() {
            return Err("missing session response");
        }
        let next = match pending.phase {
            Phase::CodexResume(params)
                if value["error"]["message"]
                    .as_str()
                    .is_some_and(|s| s.to_ascii_lowercase().contains("archived")) =>
            {
                pending.phase = Phase::Unarchive(params);
                Some(("thread/unarchive", json!({"threadId":pending.session})))
            }
            Phase::Unarchive(params) if !failed => {
                pending.phase = Phase::Retry;
                Some(("thread/resume", params))
            }
            _ => None,
        };
        if let Some((method, params)) = next {
            let mut request = json!({"id":pending.wire_id(), "method":method});
            request["params"] = params;
            self.pending = Some(pending);
            return Ok(Route::Agent(request));
        }
        if !failed {
            let result = &value["result"];
            let id = match self.provider {
                Provider::Codex => result["thread"]["id"].as_str(),
                // ACP can omit the ID on load/resume, but an explicit ID must match.
                Provider::Anti if result.is_object() && result.get("sessionId").is_none() => {
                    pending.session.as_deref()
                }
                Provider::Anti => result["sessionId"].as_str(),
                Provider::Claude => None,
            };
            if id.is_none_or(|s| s.trim().is_empty())
                || (pending.session.is_some() && id != pending.session.as_deref())
            {
                return Err("unexpected provider response identifier");
            }
            self.active_id = id.map(str::to_owned);
        }
        value["id"] = pending.host_id.into();
        Ok(Route::Host(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(session: Option<&str>) -> Value {
        json!({
            "id":4, "method":"quorum/openSession",
            "params":{"base":{"cwd":"/project"}, "session":session}
        })
    }

    fn to_agent(route: Route) -> Value {
        let Route::Agent(request) = route else {
            panic!("expected provider request")
        };
        request
    }

    #[test]
    fn launch_preserves_policy_and_adds_claude_resume_once() {
        let mut args = [
            "--print",
            "--verbose",
            "--output-format",
            "stream-json",
            "--permission-mode",
            "dontAsk",
        ]
        .map(str::to_owned)
        .to_vec();
        let original = args.clone();
        prepare_args(Provider::Claude, &mut args, None).unwrap();
        assert_eq!(args, original);
        prepare_args(Provider::Claude, &mut args, Some("session-1")).unwrap();
        assert_eq!(args[..original.len()], original);
        assert_eq!(args[original.len()..], ["--resume", "session-1"]);
        assert!(prepare_args(Provider::Claude, &mut args, Some("another")).is_err());
        let mut clean = original;
        assert!(prepare_args(Provider::Claude, &mut clean, Some("--debug")).is_err());
        assert!(prepare_args(Provider::Codex, &mut clean, None).is_err());
        assert!(prepare_args(Provider::Anti, &mut clean, None).is_err());
    }

    #[test]
    fn pooled_sessions_drop_foreign_updates_and_reject_foreign_requests() {
        for (provider, key, method, result) in [
            (
                Provider::Anti,
                "sessionId",
                "session/request_permission",
                json!({"sessionId":"current"}),
            ),
            (
                Provider::Codex,
                "threadId",
                "execCommandApproval",
                json!({"thread":{"id":"current"}}),
            ),
        ] {
            let mut link = Sessions::new(provider);
            link.from_host(open(None)).unwrap();
            link.from_agent(json!({"id":4,"result":result})).unwrap();
            let mut frame = json!({"method":method,"params":{(key):"other"}});
            assert_eq!(link.from_agent(frame.clone()).unwrap(), Route::Ignore);
            frame["id"] = json!(9);
            let rejected = to_agent(link.from_agent(frame.clone()).unwrap());
            assert_eq!(rejected["id"], 9);
            assert!(rejected["error"].is_object());
            frame["params"][key] = json!("current");
            assert_eq!(
                link.from_agent(frame.clone()).unwrap(),
                Route::Host(frame.clone())
            );
            link.from_host(open(None)).unwrap();
            assert!(to_agent(link.from_agent(frame).unwrap())["error"].is_object());
        }
    }

    #[test]
    fn archived_codex_retries_once_and_ignores_unrelated_frames() {
        let mut link = Sessions::new(Provider::Codex);
        let mut request = open(Some("archived"));
        request["params"]["base"]["permissions"] = json!("hablyu_local");
        let first = to_agent(link.from_host(request).unwrap());
        assert_eq!(first["method"], "thread/resume");
        assert_eq!(first["params"]["excludeTurns"], true);
        assert!(link.from_host(open(None)).is_err());
        let archived = json!({"id":4,"error":{"message":"Archived thread"}});
        let unarchive = to_agent(link.from_agent(archived.clone()).unwrap());
        assert_eq!(unarchive["method"], "thread/unarchive");
        assert_eq!(unarchive["params"], json!({"threadId":"archived"}));
        assert_ne!(unarchive["id"], 4);
        assert!(link.from_agent(archived.clone()).is_err());
        for incoming in [
            json!({"method":"item/permissions/requestApproval","id":unarchive["id"]}),
            json!({"id":42,"result":{}}),
            json!({"method":"notice"}),
        ] {
            assert_eq!(
                link.from_agent(incoming.clone()).unwrap(),
                Route::Host(incoming)
            );
        }
        let reply = json!({"id":unarchive["id"], "result":{"decision":"decline"}});
        assert_eq!(link.from_host(reply.clone()).unwrap(), Route::Agent(reply));
        let retry = to_agent(
            link.from_agent(json!({"id":unarchive["id"], "result":{}}))
                .unwrap(),
        );
        assert_ne!(retry["id"], unarchive["id"]);
        assert_eq!(retry["params"], first["params"]);
        assert_eq!(retry["method"], "thread/resume");
        let mut second_error = archived.clone();
        second_error["id"] = retry["id"].clone();
        assert_eq!(
            link.from_agent(second_error).unwrap(),
            Route::Host(archived)
        );
        let next = to_agent(link.from_host(open(None)).unwrap());
        assert_eq!(next["method"], "thread/start");
        assert_eq!(next["params"], json!({"cwd":"/project"}));
    }

    #[test]
    fn archived_retry_restores_the_host_request_id_and_result() {
        let mut link = Sessions::new(Provider::Codex);
        link.from_host(open(Some("original"))).unwrap();
        let unarchive = to_agent(
            link.from_agent(json!({"id":4, "error":{"message":"archived"}}))
                .unwrap(),
        );
        let retry = to_agent(
            link.from_agent(json!({"id":unarchive["id"], "result":{}}))
                .unwrap(),
        );
        let result = json!({"thread":{"id":"original"},"model":"new-model"});
        let response = json!({"id":retry["id"], "result":result});
        assert_eq!(
            link.from_agent(response).unwrap(),
            Route::Host(json!({"id":4,"result":result}))
        );
    }

    #[test]
    fn anti_capability_controls_resume_and_load() {
        let mut link = Sessions::new(Provider::Anti);
        let mut request = open(Some("s1"));
        let Route::Host(error) = link.from_host(request.clone()).unwrap() else {
            panic!()
        };
        assert_eq!(error["error"]["message"], "Resume is unavailable");
        assert_eq!(error["jsonrpc"], "2.0");
        request["params"]["loadSupported"] = json!(true);
        for (resume, method) in [(false, "session/load"), (true, "session/resume")] {
            request["params"]["resumeSupported"] = json!(resume);
            let sent = to_agent(link.from_host(request.clone()).unwrap());
            assert_eq!(sent["method"], method);
            assert_eq!(sent["params"]["sessionId"], "s1");
            assert_eq!(sent["jsonrpc"], "2.0");
            let reply = json!({"jsonrpc":"2.0", "id":4, "result":{}});
            assert_eq!(link.from_agent(reply.clone()).unwrap(), Route::Host(reply));
        }
        assert_eq!(
            to_agent(link.from_host(open(None)).unwrap())["method"],
            "session/new"
        );
    }

    #[test]
    fn missing_or_swapped_identifiers_never_reach_the_host() {
        for (provider, result) in [
            (Provider::Codex, json!({"thread":{"id":"other"}})),
            (Provider::Anti, json!({"sessionId":"other"})),
        ] {
            let mut link = Sessions::new(provider);
            link.from_host(open(None)).unwrap();
            assert!(link.from_agent(json!({"id":4,"result":{}})).is_err());
            let mut request = open(Some("original"));
            request["params"]["resumeSupported"] = json!(true);
            link.from_host(request).unwrap();
            assert!(link.from_agent(json!({"id":4,"result":result})).is_err());
        }
    }
}
