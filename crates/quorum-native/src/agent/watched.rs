//! With full access an agent runs its commands itself. It has to bring each
//! one to the host first, which lets all pass but those that delete or move
//! files where nobody can tell the place.
use super::*;
use crate::{
    studio::classic::integrations::consent::{self, Permitted},
    terminal::mentions_removal,
    tools::Bundle,
};

/// Codex asks about every command. The other policies leave out the ones that
/// no sandbox limits.
pub(super) const POLICY: &str = "untrusted";
const LESS_ACCESS: &str = "이 컴퓨터의 Codex 관리 설정 때문에 파일을 지우거나 옮기는 명령을 미리 확인할 수 없습니다. 이번 실행에서는 전체 권한 대신 프로젝트 폴더 안에서만 파일을 바꿉니다.";

impl Link {
    /// Why such a command does not run.
    pub(super) async fn watched(&self, raw: &Value, command: &str) -> Result<Option<Refusal>> {
        match &self.options.gate {
            Some(gate) => gate.watched(raw, command).await,
            None => Ok(mentions_removal(command).then_some(Refusal::Unavailable)),
        }
    }

    /// The settings of an administrator can keep Codex from asking the host.
    /// Then its sandbox has to limit the commands.
    pub(super) fn codex_must_ask(&self, reply: &Value, scope: &mut codex_scope::Scope) {
        let policy = &reply["approvalPolicy"];
        if scope.must_not_ask || !policy.is_null() && policy != POLICY {
            scope.limit();
            self.tell("전체 권한을 줄임", LESS_ACCESS);
        }
    }
}

/// Make Claude ask about the commands that it would carry out by itself. It
/// gets its other servers and the one that answers.
pub(super) fn claude(
    options: &Options,
    cwd: &Path,
    others: Option<&Bundle>,
    cmd: &mut Command,
    flags: &mut Vec<String>,
) -> Result<(Bundle, consent::Scope)> {
    let permitted = if options.full_access {
        Permitted::All
    } else {
        Permitted::Tests
    };
    // Its next command would start where the last one has ended.
    cmd.env("CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR", "1");
    flags.extend(consent::flags(permitted));
    let (relay, scope) = consent::listen(options.gate.as_ref(), cwd, permitted)?;
    let mut servers = others.map_or_else(Vec::new, |bundle| bundle.0.clone());
    servers.push(relay);
    Ok((Bundle::new(servers)?, scope))
}

#[cfg(test)]
mod tests {
    use super::super::transport_tests::{codex_turn, scripted_link, sq};
    use super::*;
    use crate::studio::classic::integrations::Gate;

    const ASKS: &str = "item/commandExecution/requestApproval";

    struct Room {
        _dir: tempfile::TempDir,
        gate: Gate,
        project: PathBuf,
    }

    impl Room {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let gate = Gate::test_related_workspace(&root, &root.join("related"), true);
            Self {
                _dir: dir,
                gate,
                project: root.join("primary"),
            }
        }

        fn asks(&self, command: &str) -> Value {
            let command = format!("/bin/zsh -lc {}", sq(command));
            json!({"method":ASKS,"id":90,"params":{"threadId":"t1","turnId":"now","itemId":"one",
                "command":command,"cwd":self.project}})
        }

        fn options(&self) -> Options {
            Options {
                gate: Some(self.gate.clone()),
                full_access: true,
                ..Options::default()
            }
        }

        /// What a Codex with full access sends and hears in a turn.
        async fn turn(&self, script: &str, options: Options) -> Vec<Value> {
            let (result, heard, _) = scripted_link("codex", true, script, options, |link| {
                link.watches = true;
                link.registered = self.project.clone();
            })
            .await;
            assert_eq!(result.as_deref(), Ok("reported"));
            heard
        }

        async fn hears(&self, row: &Value, options: Options) -> Value {
            let heard = self.turn(&codex_turn(&[row], "reported"), options).await;
            let reply = heard.iter().find(|r| r["id"] == 90).unwrap();
            reply["result"]["decision"].clone()
        }
    }

    #[tokio::test]
    async fn codex_waits_for_the_user_before_it_deletes_something_unclear() {
        let room = Room::new();
        // Everything that ran with full access before still does, without a
        // card and without a line for each command in the record.
        for command in [
            "git push origin main",
            "npm publish",
            "cat .env | head",
            "rm -rf dist && mkdir dist",
            "curl https://example.com",
        ] {
            let heard = room.hears(&room.asks(command), room.options()).await;
            assert_eq!(heard, "accept", "{command}");
        }
        assert!(room.gate.test_step()["trace"].is_null());
        for (command, allow, why) in [
            ("rm -rf \"$BUILD\"", true, "removal-unclear"),
            ("for f in *.js; do rm $f; done", false, "removal-unclear"),
            ("rm -rf /srv/x .env", true, "removal-outside"),
            ("rm -rf .", false, "removal-whole"),
        ] {
            let row = room.asks(command);
            let (heard, card) = tokio::join!(room.hears(&row, room.options()), async {
                let card = room.gate.test_card().await;
                room.gate.test_answer(&card, allow, false).unwrap();
                card
            });
            assert_eq!(heard, if allow { "accept" } else { "decline" });
            assert_eq!(card["tool"], command);
            assert_eq!(card["onceReason"], why);
            assert_eq!(card["rememberable"], false);
        }
        // The folder of the request decides, and one without a folder is none.
        let mut row = room.asks("rm -rf dist");
        row["params"]["cwd"] = Value::Null;
        let (heard, _) = tokio::join!(room.hears(&row, room.options()), async {
            let card = room.gate.test_card().await;
            room.gate.test_answer(&card, false, false).unwrap();
        });
        assert_eq!(heard, "decline");
    }

    #[tokio::test]
    async fn codex_deletes_nothing_if_nobody_can_be_asked() {
        let room = Room::new();
        let options = || Options {
            gate: None,
            ..room.options()
        };
        let heard = room.hears(&room.asks("npm install"), options()).await;
        assert_eq!(heard, "accept");
        let heard = room.hears(&room.asks("rm -rf \"$BUILD\""), options()).await;
        assert_eq!(heard, "decline");
    }

    #[tokio::test]
    async fn codex_edits_files_as_before() {
        let room = Room::new();
        let mut row = json!({"method":"item/fileChange/requestApproval","id":90,
            "params":{"threadId":"t1","turnId":"now","itemId":"one"}});
        assert_eq!(room.hears(&row, room.options()).await, "accept");
        row["params"]["threadId"] = json!("other");
        let script = codex_turn(&[&row], "reported");
        let (_, heard, _) = scripted_link("codex", true, &script, room.options(), |link| {
            link.watches = true;
        })
        .await;
        let allowed = heard
            .iter()
            .any(|row| row["result"]["decision"] == "accept");
        assert!(!allowed, "{heard:?}");
    }

    #[tokio::test]
    async fn codex_has_to_ask_or_loses_its_full_access() {
        let room = Room::new();
        for (answer, limited) in [
            (json!({}), false),
            (json!({"approvalPolicy":POLICY}), false),
            (json!({"approvalPolicy":"on-request"}), true),
            (json!({"approvalPolicy":"never"}), true),
            (
                json!({"approvalPolicy":POLICY,"approvalsReviewer":"auto_review"}),
                true,
            ),
        ] {
            let mut answer = answer;
            answer["thread"] = json!({"id":"t1"});
            let script = format!(
                r#"while IFS= read -r l; do printf '%s\n' "$l" >&2
case "$l" in
*'"initialize"'*) echo '{{"id":1,"result":{{}}}}';;
*thread/start*) printf '%s\n' {};;
*turn/start*) printf '%s\n' {} {};;
esac; done"#,
                sq(json!({"id":2,"result":answer})),
                sq(
                    json!({"method":"item/agentMessage/delta","params":{"threadId":"t1","delta":"reported"}})
                ),
                sq(
                    json!({"method":"turn/completed","params":{"threadId":"t1","turn":{"status":"completed"}}})
                ),
            );
            let heard = room.turn(&script, room.options()).await;
            let sent = |method| {
                let row = heard.iter().find(|row| row["method"] == method).unwrap();
                &row["params"]
            };
            let start = sent("thread/start");
            assert_eq!(start["approvalPolicy"], POLICY);
            assert_eq!(start["sandbox"], "danger-full-access");
            for name in ["features.unified_exec", "features.unified_exec_tty"] {
                assert_eq!(start["config"][name], false);
            }
            let turn = sent("turn/start");
            if limited {
                assert_eq!(turn["approvalPolicy"], "never", "{answer}");
                assert_eq!(turn["sandboxPolicy"]["type"], "workspaceWrite");
                assert_eq!(
                    turn["sandboxPolicy"]["writableRoots"],
                    json!([room.project])
                );
            } else {
                assert!(turn["approvalPolicy"].is_null(), "{answer}");
                assert!(turn["sandboxPolicy"].is_null());
            }
        }
        let trace = room.gate.test_step()["trace"].to_string();
        assert!(trace.contains(LESS_ACCESS), "{trace}");
    }

    #[test]
    fn claude_gets_the_server_that_decides_beside_its_others() {
        let room = Room::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _in_it = runtime.enter();
        for full_access in [true, false] {
            let options = Options {
                full_access,
                test_shell: true,
                ..room.options()
            };
            let mut cmd = Command::new("claude");
            let mut flags = Vec::new();
            let made = claude(&options, &room.project, None, &mut cmd, &mut flags);
            let (bundle, _scope) = made.unwrap();
            let names: Vec<_> = bundle.0.iter().map(|server| server.name.as_str()).collect();
            assert_eq!(names, ["quorum_consent"]);
            bundle.configure("claude", &mut flags, None);
            let settings = flags.iter().position(|flag| flag == "--settings").unwrap();
            let asks_about_all = flags[settings + 1].contains(r#""ask":["Bash"]"#);
            assert_eq!(asks_about_all, full_access);
            assert!(flags.contains(&"--permission-prompt-tool".to_owned()));
            // Claude calls the server by itself, and its model never may.
            assert!(!flags.iter().any(|flag| flag == "mcp__quorum_consent__*"));
            let fixed = cmd.as_std().get_envs().any(|(name, value)| {
                name == "CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR"
                    && value.is_some_and(|value| value == "1")
            });
            assert!(fixed);
        }
    }
}
