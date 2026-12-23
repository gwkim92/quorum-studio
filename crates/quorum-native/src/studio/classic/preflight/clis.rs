//! What the agent CLIs of this Mac bring along: the files that they can hide,
//! and the servers and project settings that Quorum does not start by itself.
use super::super::{
    accounts,
    integrations::claude_settings::{self, State},
    project_read,
};
use crate::agent::SHOWS_SECRETS;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const NAMED: usize = 3;

pub(super) struct Clis {
    pub(super) codex_hides: Option<bool>,
    /// MCP servers in Codex's own settings and in those of the project.
    pub(super) codex_servers: Vec<String>,
    pub(super) claude_settings: State,
}

impl Clis {
    pub(super) async fn look(
        project: PathBuf,
        records: Option<PathBuf>,
        accounts: &crate::accounts::Accounts,
    ) -> Self {
        let read = project_read(move || {
            let settings = claude_settings::state(&project, records.as_deref());
            Ok((settings, project_servers(&project)))
        });
        let (claude_settings, mut codex_servers) =
            read.await.unwrap_or((State::Unreadable, Vec::new()));
        let codex = accounts::codex_traits(accounts);
        let own = codex["ownServers"].as_array().into_iter().flatten();
        codex_servers.extend(own.filter_map(Value::as_str).map(str::to_owned));
        codex_servers.sort();
        codex_servers.dedup();
        Self {
            codex_hides: codex["hidesSecrets"].as_bool(),
            codex_servers,
            claude_settings,
        }
    }

    /// Complete the row of one agent in the run environment.
    pub(super) fn describe(&self, row: &mut Value, room: &Value, full_by_hand: bool) {
        let (Some(agent), Some(access)) = (row["id"].as_str(), row["access"].as_str()) else {
            return;
        };
        if access == "unavailable" {
            return;
        }
        let agent = agent.to_owned();
        let (state, sentence) = secret_files(&agent, access, self.codex_hides);
        let mut sentences = vec![row["detail"].as_str().unwrap_or_default().to_owned()];
        sentences.push(sentence.to_owned());
        if state == "hidden" {
            let by_hand = full_by_hand && access == "workspace";
            sentences.extend(exception(by_hand, row["testShell"] == true).map(str::to_owned));
        }
        row["secretFiles"] = json!(state);
        match agent.as_str() {
            "codex" => {
                let searches = room["webSearch"] != false;
                sentences.push(web_search(searches).to_owned());
                sentences.extend(self.servers_left_out());
                row["webSearch"] = json!(searches);
                row["ownServers"] = json!(self.codex_servers);
            }
            "claude" => {
                sentences.extend(project_settings(self.claude_settings).map(str::to_owned));
                row["projectSettings"] = json!(self.claude_settings.name());
            }
            _ => (),
        }
        row["detail"] = json!(sentences.join(" "));
    }

    fn servers_left_out(&self) -> Option<String> {
        let names = &self.codex_servers;
        let shown = names.iter().take(NAMED).map(String::as_str);
        let shown = shown.collect::<Vec<_>>().join(", ");
        let more = match names.len().saturating_sub(NAMED) {
            0 => String::new(),
            more => format!(" 외 {more}개"),
        };
        (!names.is_empty()).then(|| {
            format!(
                "Codex에 따로 등록한 MCP 서버({shown}{more})는 시작하지 않습니다. 필요하면 Quorum의 MCP 설정에 등록하세요."
            )
        })
    }

    /// What the user should look at before the next task.
    pub(super) fn checks(&self, enabled: &[String]) -> Vec<Value> {
        let uses = |agent: &str| enabled.iter().any(|id| id == agent);
        let row = |kind: &str, label: &str, detail: &str| json!({"kind":kind,"label":label,"detail":detail,"status":"warning","required":false});
        let mut rows = Vec::new();
        if uses("codex") && self.codex_hides == Some(false) {
            rows.push(row("codex", "Codex 버전", SHOWS_SECRETS));
        }
        let settings = match self.claude_settings {
            State::Pending => {
                "명령을 실행하거나 권한을 미리 허용하는 설정이 있습니다. 확인하고 고르기 전에는 사용하지 않습니다."
            }
            State::Unreadable => {
                ".claude/settings.json이나 settings.local.json을 읽을 수 없어 사용하지 않습니다. 파일 내용과 크기를 확인하세요."
            }
            _ => return rows,
        };
        if uses("claude") {
            rows.push(row("claudeSettings", "Claude 프로젝트 설정", settings));
        }
        rows
    }
}

/// Whether an agent can open files such as .env, as a state and a sentence.
fn secret_files(
    agent: &str,
    access: &str,
    codex_hides: Option<bool>,
) -> (&'static str, &'static str) {
    match (agent, access, codex_hides) {
        ("anti", ..) => (
            "unsupported",
            "Antigravity에는 .env 같은 비밀 파일을 숨기는 설정을 적용하지 못합니다.",
        ),
        (_, "host", _) => ("visible", ".env 같은 비밀 파일도 읽을 수 있습니다."),
        ("claude", ..) => (
            "hidden",
            "읽기와 검색 도구로는 .env 같은 비밀 파일을 열지 못합니다.",
        ),
        (_, _, Some(true)) => (
            "hidden",
            "Codex의 명령으로는 .env, SSH 키, 클라우드 로그인 같은 비밀 파일을 열지 못합니다.",
        ),
        (_, _, Some(false)) => ("visible", SHOWS_SECRETS),
        _ => (
            "unknown",
            "설치된 Codex가 .env 같은 비밀 파일을 숨길 수 있는지 아직 확인하지 못했습니다.",
        ),
    }
}

/// The rules hold for the agent's own tools and commands. Code of the project
/// that a test or a build starts can open what the user can open.
fn exception(full_by_hand: bool, tests: bool) -> Option<&'static str> {
    match (full_by_hand, tests) {
        (true, _) => Some("전체 권한으로 맡긴 작업과 허용한 테스트·빌드는 예외입니다."),
        (_, true) => Some("허용한 테스트·빌드는 예외입니다."),
        _ => None,
    }
}

fn web_search(on: bool) -> &'static str {
    if on {
        "웹 검색을 할 수 있습니다."
    } else {
        "웹 검색은 꺼져 있습니다."
    }
}

fn project_settings(state: State) -> Option<&'static str> {
    Some(match state {
        State::Unused => return None,
        State::Approved => "이 프로젝트의 Claude 설정(.claude)을 사용합니다.",
        State::Pending => {
            "이 프로젝트의 Claude 설정(.claude)은 아직 확인하지 않아 사용하지 않습니다."
        }
        State::Rejected => "이 프로젝트의 Claude 설정(.claude)은 사용하지 않습니다.",
        State::Unreadable => "이 프로젝트의 Claude 설정(.claude)은 읽을 수 없어 사용하지 않습니다.",
    })
}

/// The names in the tables `[mcp_servers.NAME]` of the project's settings.
fn project_servers(project: &Path) -> Vec<String> {
    let path = project.join(".codex/config.toml");
    let text = quorum_files::read_bounded(&path, 256 * 1024).unwrap_or_default();
    let names = text.lines().filter_map(|line| {
        let table = line.trim().strip_prefix("[mcp_servers.")?;
        match table.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => table.split(['.', ']']).next(),
        }
    });
    names.map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clis() -> Clis {
        Clis {
            codex_hides: Some(true),
            codex_servers: Vec::new(),
            claude_settings: State::Unused,
        }
    }

    fn row(clis: &Clis, agent: &str, access: &str, room: Value, full_by_hand: bool) -> Value {
        let mut row = json!({"id":agent,"access":access,"detail":"처음.",
            "testShell":room["allowTestShell"] == true});
        clis.describe(&mut row, &room, full_by_hand);
        row
    }

    #[test]
    fn every_agent_says_whether_it_can_open_secret_files() {
        for (agent, access, codex_hides, state) in [
            ("codex", "workspace", Some(true), json!("hidden")),
            ("codex", "readOnly", Some(true), json!("hidden")),
            ("codex", "workspace", Some(false), json!("visible")),
            ("codex", "workspace", None, json!("unknown")),
            ("codex", "host", Some(true), json!("visible")),
            ("claude", "workspace", None, json!("hidden")),
            ("claude", "host", None, json!("visible")),
            ("anti", "workspace", Some(true), json!("unsupported")),
            ("codex", "unavailable", Some(true), Value::Null),
        ] {
            let clis = Clis {
                codex_hides,
                ..clis()
            };
            let shown = row(&clis, agent, access, json!({}), false);
            assert_eq!(shown["secretFiles"], state, "{agent} {access}");
            let searches = agent == "codex" && !state.is_null();
            assert_eq!(shown["webSearch"].is_boolean(), searches);
            let detail = shown["detail"].as_str().unwrap();
            assert_eq!(
                detail.contains("열지 못합니다"),
                state == "hidden",
                "{detail}"
            );
            assert!(!detail.contains("막습니다"), "{detail}");
        }
        // Neither rule reaches a program that a test or a build starts.
        let tests = json!({"allowTestShell":true});
        for (agent, access, room, by_hand, exception) in [
            ("codex", "workspace", json!({}), false, None),
            (
                "codex",
                "workspace",
                tests.clone(),
                false,
                Some("허용한 테스트·빌드는"),
            ),
            (
                "claude",
                "workspace",
                tests.clone(),
                false,
                Some("허용한 테스트·빌드는"),
            ),
            (
                "claude",
                "workspace",
                tests.clone(),
                true,
                Some("전체 권한으로 맡긴 작업과"),
            ),
            ("codex", "host", tests.clone(), false, None),
            ("anti", "workspace", tests, false, None),
        ] {
            let shown = row(&clis(), agent, access, room, by_hand);
            let detail = shown["detail"].as_str().unwrap();
            assert_eq!(detail.contains("예외"), exception.is_some(), "{detail}");
            assert!(
                exception.is_none_or(|text| detail.contains(text)),
                "{detail}"
            );
        }
        let off = json!({"webSearch":false});
        assert_eq!(
            row(&clis(), "codex", "workspace", off, false)["webSearch"],
            false
        );
    }

    #[test]
    fn servers_and_settings_that_do_not_start_are_named() {
        let mut clis = clis();
        let detail = |clis: &Clis, agent: &str| {
            let row = row(clis, agent, "workspace", json!({}), false);
            row["detail"].as_str().unwrap().to_owned()
        };
        assert!(!detail(&clis, "codex").contains("MCP"));
        clis.codex_servers = ["a", "b", "c", "d"].map(str::to_owned).to_vec();
        assert!(detail(&clis, "codex").contains("(a, b, c 외 1개)"));

        let both = ["codex", "claude"].map(str::to_owned);
        for (state, text, waits) in [
            (State::Unused, None, false),
            (State::Approved, Some("사용합니다"), false),
            (State::Rejected, Some("사용하지 않습니다"), false),
            (State::Pending, Some("아직 확인하지 않아"), true),
            (State::Unreadable, Some("읽을 수 없어"), true),
        ] {
            clis.claude_settings = state;
            let shown = detail(&clis, "claude");
            assert_eq!(
                text.is_some_and(|text| shown.contains(text)),
                text.is_some()
            );
            assert_eq!(shown.contains(".claude"), text.is_some());
            assert_eq!(clis.checks(&both).len(), usize::from(waits));
            assert!(clis.checks(&both[..1]).is_empty());
        }
    }

    #[test]
    fn servers_of_the_project_are_found_by_their_tables() {
        let dir = tempfile::tempdir().unwrap();
        assert!(project_servers(dir.path()).is_empty());
        std::fs::create_dir(dir.path().join(".codex")).unwrap();
        let text = "model=\"a\"\n[mcp_servers.files]\ncommand=\"x\"\n[mcp_servers.files.env]\nA=\"1\"\n  [mcp_servers.\"with.dot\"]\n[other.mcp_servers.no]\n";
        std::fs::write(dir.path().join(".codex/config.toml"), text).unwrap();
        let mut names = project_servers(dir.path());
        names.dedup();
        assert_eq!(names, ["files", "with.dot"]);
    }
}
